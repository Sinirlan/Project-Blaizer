//! `motorhead-discord` (#784, our design): follows the weekly challenge's feed file that `motorhead-server` appends to
//! and posts what it says to a Discord webhook. It runs beside the server, which neither waits for Discord nor holds the
//! webhook's secret.
//!
//! - **Once:** `StateFile` is saved after every post (the offset in the feed and the posted keys). Only a poster killed
//!   between Discord's answer and that save posts one message again.
//! - **Nothing old at the first start:** lines older than a day are passed over when there is no state yet, and when the
//!   feed was cut short or replaced.
//! - **Nothing lost while Discord is away:** a line is left in place until it is posted or refused for good.

pub mod card;
pub mod config;
pub mod post;
pub mod state;
pub mod webhook;

use std::time::Duration;

use config::Config;
use post::Event;
use state::State;
use webhook::{Outcome, Sender};

/// How often the feed is looked at.
pub const POLL: Duration = Duration::from_secs(2);
/// Older lines are history at a first start.
const HISTORY_MS: u64 = 24 * 3600 * 1000;
/// The longest pause between two tries.
const BACKOFF_MAX_S: u64 = 300;
/// Tries of one message under `--once` before the program gives up (it stays in line for the next run).
pub const ONCE_TRIES: u32 = 6;

/// What one look at the feed did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub posted: u32,
    pub refused: u32,
}

pub struct Poster<S: Sender> {
    cfg: Config,
    sender: S,
    state: State,
    /// the next lines read may be history: older than a day is passed over
    fresh: bool,
    /// the state is written to `StateFile` (not on a dry run)
    keep: bool,
    /// give up on a message after this many failed tries (`--once`); `None` = never
    tries: Option<u32>,
}

impl<S: Sender> Poster<S> {
    pub fn new(cfg: Config, sender: S, keep: bool, tries: Option<u32>) -> Result<Poster<S>, String> {
        let loaded = State::load(&cfg.state_file)?;
        if keep {
            State::check_writable(&cfg.state_file).map_err(|e| format!("{}: {e}", cfg.state_file.display()))?;
        }
        let fresh = loaded.is_none();
        Ok(Poster { cfg, sender, state: loaded.unwrap_or_default(), fresh, keep, tries })
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    fn save(&self) -> Result<(), String> {
        if !self.keep {
            return Ok(());
        }
        self.state.save(&self.cfg.state_file).map_err(|e| format!("{}: {e}", self.cfg.state_file.display()))
    }

    /// Post what is new in the feed. `Ok(None)`: there is no feed file (yet). An error ends the program: going on would
    /// lose messages or post them twice. `now_ms` is the time, ms since 1970; `sleep` waits between tries.
    pub fn poll(&mut self, now_ms: u64, sleep: &mut dyn FnMut(Duration), log: &mut dyn FnMut(&str)) -> Result<Option<Poll>, String> {
        let feed = &self.cfg.feed_file;
        let tail = match state::tail(feed, self.state.offset) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", feed.display())),
        };
        let mut done = Poll::default();
        if tail.rewound {
            log("the feed was cut short or replaced: reading it from its start");
            self.fresh = true;
            self.state.offset = 0;
        }
        let history = std::mem::take(&mut self.fresh);
        let (mut skipped_old, mut dirty) = (0u32, tail.rewound || history);
        for (end, line) in tail.lines {
            let before = self.state.offset;
            let mut notes = Vec::new();
            let found = match Event::parse(&line) {
                Ok(e) if history && e.at_ms.saturating_add(HISTORY_MS) < now_ms => {
                    skipped_old += 1;
                    None
                }
                Ok(e) if self.state.knows(&e.key) => None,
                Ok(e) => match e.select(&self.cfg).and_then(|k| k.map(|k| e.post(k, &self.cfg, &mut notes).map(|m| (k, m))).transpose()) {
                    Ok(m) => m.map(|(k, m)| (e.key.clone(), k, m)),
                    Err(why) => {
                        log(&format!("line {} skipped: {why}", e.key));
                        None
                    }
                },
                Err(why) => {
                    log(&format!("a line at byte {before} skipped: {why}"));
                    None
                }
            };
            for n in notes {
                log(&format!("card: {n}"));
            }
            let Some((key, kind, mut message)) = found else {
                self.state.offset = end;
                dirty = true;
                continue;
            };
            let mut failed = 0u32;
            loop {
                match self.sender.send(&message) {
                    Outcome::Sent => {
                        log(&format!("posted {} ({key})", kind.word()));
                        done.posted += 1;
                    }
                    Outcome::Rejected(why) => {
                        // a card Discord will not take is posted as text: a week roll is never lost for its picture
                        if let Some(text) = message.without_card() {
                            log(&format!("Discord refused the card of {} ({key}): {why}; posting it as text", kind.word()));
                            message = text;
                            continue;
                        }
                        log(&format!("Discord refused {} ({key}), skipped: {why}", kind.word()));
                        done.refused += 1;
                    }
                    Outcome::Gone(why) => {
                        self.save()?;
                        return Err(format!("the webhook does not take messages ({why}); check WebhookUrl. Nothing is lost: it is posted after the next start"));
                    }
                    again => {
                        failed += 1;
                        let (wait, why) = match again {
                            Outcome::Wait(d) => (d, "Discord says slow down".to_owned()),
                            Outcome::Later(why) => (Duration::from_secs(BACKOFF_MAX_S.min(1 << failed.min(16))), why),
                            _ => unreachable!("handled above"),
                        };
                        if self.tries.is_some_and(|t| failed >= t) {
                            self.save()?;
                            return Err(format!("gave up on {key} after {failed} tries: {why}"));
                        }
                        log(&format!("{why}; next try in {:.1} s", wait.as_secs_f32()));
                        sleep(wait);
                        continue;
                    }
                }
                break;
            }
            self.state.remember(&key);
            self.state.offset = end;
            self.save()?;
            dirty = false;
        }
        if skipped_old > 0 {
            log(&format!("{skipped_old} lines older than a day passed over"));
        }
        if dirty {
            self.save()?;
        }
        Ok(Some(done))
    }
}

/// A fresh folder for a test.
#[cfg(test)]
pub(crate) fn testdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("motor-discord-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests;
