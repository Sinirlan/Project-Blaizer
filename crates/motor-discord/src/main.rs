//! motorhead-discord (#784): posts the weekly challenge of a Motorhead server to a Discord channel.
//!
//! ```text
//! motorhead-discord [--config FILE] [--once] [--dry-run] [--version] [--help]
//! motorhead-discord --card weekly|leader|places OUT.png [--art DIR]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use motor_discord::card;
use motor_discord::config::{Config, Kind, FILE_NAME};
use motor_discord::webhook::{Print, Sender, Webhook};
use motor_discord::{Poster, ONCE_TRIES, POLL};

const USAGE: &str = "motorhead-discord: post a Motorhead server's weekly challenge to a Discord webhook

  motorhead-discord [options]

  --config FILE   the settings (default: motorhead-discord.cfg in the working folder, else next to the program)
  --once          post what is new in the feed, then end
  --dry-run       print the messages instead of sending them; StateFile is not written, WebhookUrl is not needed
  --card KIND OUT.png
                  draw a sample card (weekly, leader or places) into OUT.png and end; needs no settings
  --art DIR       the art pack for --card (motorhead GAME --card-art DIR); else the card has no car and map
  --version
  --help

Settings (Key value per line, # for comments; a path that is not absolute is meant from the file's folder):
  WebhookUrl   the Discord channel's webhook address. A secret: whoever has it can post to the channel
  FeedFile     the server's FeedFile
  StateFile    how far the feed was read and what was posted (default: motorhead-discord.state)
  Posts        what to post, from: weekly leader places blind final season (default: all)
  PlacesTop    a climb is posted when it ends in this many places, 1 to 10 (default: 5)
  ArtDir       the art pack for the cards (made with motorhead GAME --card-art DIR); without it they have no car and map
  LeaderStyle  a new leader as a picture card or as text: card | text (default: card)
  PlacesStyle  a climb as a picture card or as text: card | text (default: text)
The week roll is always a card. A card Discord refuses is posted as text.";

struct Args {
    config: Option<PathBuf>,
    once: bool,
    dry_run: bool,
    /// `--card KIND OUT.png`
    card: Option<(Kind, PathBuf)>,
    art: Option<PathBuf>,
}

/// `Ok(None)`: the question was answered (`--help`, `--version`).
fn args(list: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args { config: None, once: false, dry_run: false, card: None, art: None };
    let mut list = list.into_iter();
    while let Some(arg) = list.next() {
        match arg.as_str() {
            "--config" => a.config = Some(list.next().ok_or("--config needs a file")?.into()),
            "--once" => a.once = true,
            "--dry-run" => a.dry_run = true,
            "--card" => {
                let word = list.next().ok_or("--card needs a kind and a file")?;
                let kind = Kind::ALL.into_iter().filter(|k| card::can_draw(*k)).find(|k| k.word() == word).ok_or_else(|| format!("--card {word}: not weekly, leader or places"))?;
                a.card = Some((kind, list.next().ok_or("--card needs a file")?.into()));
            }
            "--art" => a.art = Some(list.next().ok_or("--art needs a folder")?.into()),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("motorhead-discord {}", motor_version::DISPLAY);
                return Ok(None);
            }
            other => return Err(format!("unknown argument {other} (--help)")),
        }
    }
    Ok(Some(a))
}

/// The settings file: the one named, else in the working folder, else next to the program.
fn find_config(named: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return Ok(p);
    }
    let here = PathBuf::from(FILE_NAME);
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(FILE_NAME)));
    [Some(here), beside].into_iter().flatten().find(|p| p.is_file()).ok_or_else(|| format!("no {FILE_NAME} here or next to the program (--config FILE)"))
}

fn log(text: &str) {
    eprintln!("motorhead-discord: {text}");
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn follow<S: Sender>(mut poster: Poster<S>, once: bool) -> Result<(), String> {
    let mut sleep = |d: Duration| std::thread::sleep(d);
    let feed = poster.config().feed_file.display().to_string();
    let mut missing = false;
    loop {
        match poster.poll(now_ms(), &mut sleep, &mut log)? {
            Some(done) => {
                missing = false;
                if once {
                    log(&format!("{} posted, {} refused", done.posted, done.refused));
                    return Ok(());
                }
            }
            None if once => return Err(format!("{feed}: no such file")),
            None => {
                if !std::mem::replace(&mut missing, true) {
                    log(&format!("waiting for {feed}"));
                }
            }
        }
        sleep(POLL);
    }
}

/// `--card`: the sample line of `kind` drawn into `out`.
fn sample_card(kind: Kind, out: &std::path::Path, art: Option<&std::path::Path>) -> Result<(), String> {
    let e = card::sample(kind).ok_or("no sample")?;
    let c = card::render(&e, kind, art)?;
    for n in &c.notes {
        log(n);
    }
    std::fs::write(out, &c.png).map_err(|e| format!("{}: {e}", out.display()))?;
    log(&format!("wrote {} ({} KB)", out.display(), c.png.len() / 1024));
    Ok(())
}

fn run(a: Args) -> Result<(), String> {
    if let Some((kind, out)) = &a.card {
        return sample_card(*kind, out, a.art.as_deref());
    }
    let path = find_config(a.config)?;
    let cfg = Config::load(&path)?;
    let tries = a.once.then_some(ONCE_TRIES);
    let kinds: Vec<&str> = cfg.posts.iter().map(|k| k.word()).collect();
    log(&format!("{}: following {}, posting {} (places: top {}){}", motor_version::DISPLAY, cfg.feed_file.display(), kinds.join(" "), cfg.places_top, if a.dry_run { ", dry run" } else { "" }));
    let cards: Vec<&str> = cfg.posts.iter().filter(|k| cfg.card(**k)).map(|k| k.word()).collect();
    match &cfg.art_dir {
        _ if cards.is_empty() => {}
        Some(dir) => log(&format!("cards for {}, art from {}", cards.join(" "), dir.display())),
        None => log(&format!("cards for {} without car and map: ArtDir is not set", cards.join(" "))),
    }
    if a.dry_run {
        follow(Poster::new(cfg, Print, false, tries)?, a.once)
    } else {
        let url = cfg.webhook.clone().ok_or_else(|| format!("{}: WebhookUrl is not set", path.display()))?;
        follow(Poster::new(cfg, Webhook::new(url), true, tries)?, a.once)
    }
}

fn main() -> ExitCode {
    match args(std::env::args().skip(1)).and_then(|a| a.map_or(Ok(()), run)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log(&e);
            ExitCode::FAILURE
        }
    }
}
