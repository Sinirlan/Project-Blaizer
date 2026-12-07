//! motorhead-upload (#835): sends a Motorhead server's race reports to the leaderboard site.
//!
//! ```text
//! motorhead-upload [--config FILE] [--once] [--dry-run] [--version] [--help]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use motor_https::Secret;
use motor_upload::config::{Config, FILE_NAME};
use motor_upload::send::{Print, Sender, Site};
use motor_upload::{Uploader, ONCE_TRIES, POLL};

const USAGE: &str = "motorhead-upload: send a Motorhead server's race reports to the leaderboard site

  motorhead-upload [options]

  --config FILE   the settings (default: motorhead-upload.cfg in the working folder, else next to the program)
  --once          send what is in the outbox, then end
  --dry-run       describe the reports instead of sending them; nothing is moved, UploadUrl and ApiKey are not needed
  --version
  --help

Settings (Key value per line, # for comments; a path that is not absolute is meant from the file's folder):
  UploadUrl    the site's address for race reports (https://...)
  ApiKey       the server's key at the site. A secret: keep the settings file to the program's user (chmod 640)
  OutboxDir    the server's UploadDir: the reports wait there
  SentKeep     how many sent reports stay in OutboxDir/sent (default: 100; 0 = delete them)
A report the site refuses moves to OutboxDir/rejected. While the site is away the reports wait and are tried again.";

struct Args {
    config: Option<PathBuf>,
    once: bool,
    dry_run: bool,
}

/// `Ok(None)`: the question was answered (`--help`, `--version`).
fn args(list: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args { config: None, once: false, dry_run: false };
    let mut list = list.into_iter();
    while let Some(arg) = list.next() {
        match arg.as_str() {
            "--config" => a.config = Some(list.next().ok_or("--config needs a file")?.into()),
            "--once" => a.once = true,
            "--dry-run" => a.dry_run = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("motorhead-upload {}", motor_version::DISPLAY);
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
    eprintln!("motorhead-upload: {text}");
}

fn follow<S: Sender>(mut up: Uploader<S>, once: bool) -> Result<(), String> {
    let mut sleep = |d: Duration| std::thread::sleep(d);
    let outbox = up.config().outbox.display().to_string();
    let mut missing = false;
    loop {
        match up.poll(&mut sleep, &mut log)? {
            Some(done) => {
                missing = false;
                if once {
                    log(&format!("{} sent, {} refused", done.sent, done.refused));
                    return Ok(());
                }
            }
            None if once => return Err(format!("{outbox}: no such folder")),
            None => {
                if !std::mem::replace(&mut missing, true) {
                    log(&format!("waiting for {outbox}"));
                }
            }
        }
        sleep(POLL);
    }
}

fn run(a: Args) -> Result<(), String> {
    let path = find_config(a.config)?;
    let cfg = Config::load(&path, &mut log)?;
    let tries = a.once.then_some(ONCE_TRIES);
    log(&format!("{}: sending {}{}", motor_version::DISPLAY, cfg.outbox.display(), if a.dry_run { ", dry run" } else { "" }));
    if a.dry_run {
        let key = Secret::key("dry-run").expect("a plain word");
        return follow(Uploader::new(cfg, key, Print, false, tries), a.once);
    }
    let url = cfg.url.clone().ok_or_else(|| format!("{}: UploadUrl is not set", path.display()))?;
    let key = cfg.key.clone().ok_or_else(|| format!("{}: ApiKey is not set", path.display()))?;
    log(&format!("to {url}, keeping the newest {} sent", cfg.sent_keep));
    follow(Uploader::new(cfg, key.clone(), Site::new(url, key), true, tries), a.once)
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
