//! `motorhead-upload` (#835, our design): sends the race reports that `motorhead-server` writes into its `UploadDir`
//! (the outbox) to the leaderboard site, with the API key added. It runs beside the server, which does no HTTPS and
//! holds no key.
//!
//! - **Oldest first, one at a time:** a file stays in the outbox until the site has answered for good.
//! - **Sent:** `success:true`, and the file moves to `sent/` (the newest `SentKeep` stay).
//! - **Refused:** the site will not take this one (a 4xx, `success:false`): it moves to `rejected/`, the site's message
//!   is logged, it is not tried again. Move it back by hand to try once more.
//! - **Away:** a 5xx, 429 or no connection: wait (1, 2, 4 ... 300 s) and try the same file again. Nothing is lost.
//! - **Wrong key or address** (401, 403, 404, a redirect): the program ends with an error and moves nothing.
//! - **Once:** a program killed between the site's answer and the file's move sends that file again; the site keeps the
//!   first by `raceId` and answers 409 "already uploaded", which counts as sent (`docs/upload-api.md`).

pub mod config;
pub mod outbox;
pub mod send;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use config::Config;
use motor_https::{Outcome, Secret};
use send::{Job, Sender};

/// How often the outbox is looked at.
pub const POLL: Duration = Duration::from_secs(5);
/// The longest pause between two tries.
const BACKOFF_MAX_S: u64 = 300;
/// Tries of one report under `--once` before the program gives up (it stays in line for the next run).
pub const ONCE_TRIES: u32 = 6;

/// What one look at the outbox did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub sent: u32,
    pub refused: u32,
}

pub struct Uploader<S: Sender> {
    cfg: Config,
    /// the key that goes into each document (a dry run has none: a placeholder)
    key: Secret,
    sender: S,
    /// files are moved (not on a dry run)
    keep: bool,
    /// a dry run shows each file once
    shown: HashSet<PathBuf>,
    /// give up on a file after this many failed tries (`--once`); `None` = never
    tries: Option<u32>,
}

impl<S: Sender> Uploader<S> {
    pub fn new(cfg: Config, key: Secret, sender: S, keep: bool, tries: Option<u32>) -> Uploader<S> {
        Uploader { cfg, key, sender, keep, shown: HashSet::new(), tries }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Send what is in the outbox. `Ok(None)`: there is no outbox folder (yet). An error ends the program: going on
    /// would only be refused again. `sleep` waits between tries.
    pub fn poll(&mut self, sleep: &mut dyn FnMut(Duration), log: &mut dyn FnMut(&str)) -> Result<Option<Poll>, String> {
        let files = match outbox::pending(&self.cfg.outbox) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", self.cfg.outbox.display())),
        };
        let mut done = Poll::default();
        for file in files {
            if !self.keep && !self.shown.insert(file.clone()) {
                continue;
            }
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let job = match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Job::new(file.clone(), &t, &self.key)) {
                Ok(j) => j,
                Err(why) => {
                    log(&format!("{name} is no report, moved to {}/: {why}", outbox::REJECTED));
                    self.settle(&file, outbox::REJECTED)?;
                    done.refused += 1;
                    continue;
                }
            };
            let mut failed = 0u32;
            loop {
                match self.sender.send(&job) {
                    Outcome::Sent => {
                        log(&format!("sent {name} ({})", job.summary));
                        done.sent += 1;
                        if self.keep {
                            outbox::sent(&file, self.cfg.sent_keep).map_err(|e| format!("{name}: {e}"))?;
                        }
                    }
                    Outcome::Rejected(why) => {
                        log(&format!("the site refused {name}, moved to {}/: {why}", outbox::REJECTED));
                        self.settle(&file, outbox::REJECTED)?;
                        done.refused += 1;
                    }
                    Outcome::Gone(why) => return Err(format!("the site does not take reports ({why}); check UploadUrl and ApiKey. Nothing is lost: {name} and the rest are sent after the next start")),
                    again => {
                        failed += 1;
                        let (wait, why) = match again {
                            Outcome::Wait(d) => (d, "the site says slow down".to_owned()),
                            Outcome::Later(why) => (Duration::from_secs(BACKOFF_MAX_S.min(1 << failed.min(16))), why),
                            _ => unreachable!("handled above"),
                        };
                        if self.tries.is_some_and(|t| failed >= t) {
                            return Err(format!("gave up on {name} after {failed} tries: {why}"));
                        }
                        log(&format!("{name}: {why}; next try in {:.1} s", wait.as_secs_f32()));
                        sleep(wait);
                        continue;
                    }
                }
                break;
            }
        }
        Ok(Some(done))
    }

    fn settle(&self, file: &std::path::Path, to: &str) -> Result<(), String> {
        if !self.keep {
            return Ok(());
        }
        outbox::settle(file, to).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// A fresh folder for a test.
#[cfg(test)]
pub(crate) fn testdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("motor-upload-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests;
