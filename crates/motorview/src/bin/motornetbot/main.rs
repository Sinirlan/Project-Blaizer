//! motornetbot — headless bots that race through a multiplayer server (#7 phase 3): each bot is a player of its own
//! (`netplay::NetPlayer`) with a real race (`Race::load_net`), driven by the game AI (`Race::autopilot`). No window unless #820's opens (below).
//! A test bench for the server, the netcode and the game; not shipped.
//!
//!   motornetbot [installed_game] (--net-server HOST[:PORT] | --net-host PORT)
//!               (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join [NAME] | --net-daily)
//!               [--difficulty beginner|easy|medium|hard] [--ai-style classic|rivals] [--names A,B,..] [--stay]
//!               [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--count N] [--car N] [--say TEXT] [--echo] [--load-delay MS]
//!               [--freeze-load SECS] [--horn SECS] [--horn-name NAME] [--record [NAME]] [--save-demo FILE] [--quit-at SECS] [--net-seat-file F] [--verbose]
//!   motornetbot [installed_game] --net-rejoin F [--net-seat-file F] [--verbose]
//!
//! #820: without any `--net-*` flag (or with `--gui`) a Glass window opens instead (`gui.rs`): the form, Start / Stop, the bots'
//! table and the log; `--gui` takes the flags as the form's first values, `--shot out.png [--size WxH] [--shot-after SECS]`
//! is its headless picture (after SECS the bots from the flags have run for that long; `--shot-do SECS:add`,
//! `SECS:remove:ROW`, `SECS:say:TEXT`, each as often as wanted, do in that time what the window's buttons and chat line
//! do). In the window a bot is added to the others' room or removed while they race, and the first one in a room says what
//! is typed. The bot loop is `fleet.rs`, the same for both, so a command line prints what it printed before the window.
//!
//! `--count N` bots in one process; with `--net-create` the first opens the session and the others join it. #818: each
//! bot is a League driver (League/Profiles, in file order): its name (the Rivals first name under `--ai-style rivals`,
//! else the nick), colour and character; `--names A,B,..` renames them (the characters stay), and the weekly room
//! (`--net-daily`) keeps "Bot 1".."Bot N" (its players are known by name). No profiles: "Bot N". The bots drive the
//! game AI in `--ai-style` (default rivals, as the game) at `--difficulty` (default medium). `--net-join` without a NAME
//! (or `--net-join-any`) joins the first open session (in its lobby, not full, not locked unless `--net-password` is
//! given), waiting while there is none: start the bots, then open a room in the game. `--stay` (on by default with that):
//! the bots stay in the room and ready again for every next race, until they are dropped or the process is stopped. `--car N` gives every bot that car, else they take cars 1, 2, 3, ... `--net-host` runs the server in this
//! process, so one command is a whole race. `--say TEXT`: the first bot says it once its race runs, and every 8 s after
//! (the in-race chat of #7 phase 7a); `--echo`: the first bot answers a human's chat line with "echo: TEXT" (lines of
//! bots and echoes are left alone). `--load-delay MS` (#552): bot N says `loaded` N x MS after its race is loaded, so the
//! loading screen of a human's game can be watched (the ticks come one by one; MS above the server's load timeout
//! makes a bot that is left out). `--freeze-load SECS` (#788): every bot says it builds its shaders (`Compiling`) once its
//! race is loaded, then the whole process stops for SECS, sending nothing (as a game whose frame compiles shaders), and
//! then they say `loaded` (after `--load-delay`, if given): over the seat timeout (30 s) and under the load timeout, the
//! server keeps them and the race starts. `--horn SECS` (#560): the first bot sounds its horn for 0.3 s every SECS s of its race;
//! `--horn-name NAME` is the horn the bots say they picked (a `Name` of Sounds/CarHorns/*.chf; without it a game plays its
//! own). `--record [NAME]` (#412): the first bot, which creates the session, switches race recording on before the bots
//! ready (a NAME is optional); `--save-demo FILE`: the first bot fetches the recording after the results and writes
//! it as an `.MDE` of the install's names and colours (Ghost mode plays it). Rejoin after a restart (#554): `--net-seat-file F`
//! keeps the first bot's seat in F while its race runs; `--quit-at SECS` makes the bots fall silent at race time SECS,
//! without a goodbye, as a game that crashed (the process exits); `--net-rejoin F` is one bot that takes the seat in F
//! back and races on from where the car was. `--net-daily` (#578): each bot enters the weekly room and drives one run
//! (its out lap and every attempt it has), with a player key of its own made from its name, so "Bot 1" is the same player
//! in the weekly tables every time. Exits when every bot has its results or its run is over (or is out); 1 if one
//! ended badly.

mod fleet;
mod gui;

use std::sync::Arc;
use std::time::{Duration, Instant};

use fleet::{Config, Fleet, Sink, HZ, USAGE};

fn main() {
    motorview::log_to_terminal();
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    // the window's own flags come out first; the rest are the bots' (`fleet::Config`)
    let mut win = gui::Args::default();
    let mut rest = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
        match x.as_str() {
            "--gui" => win.wanted = true,
            "--shot" => (win.wanted, win.shot) = (true, Some(val("--shot")?.into())),
            "--size" => {
                let v = val("--size")?;
                win.size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).ok_or("--size wants WxH")?;
            }
            "--shot-after" => win.shot_after = val("--shot-after")?.parse::<f64>().ok().filter(|s| *s >= 0.0).ok_or("--shot-after wants seconds")?,
            "--shot-do" => win.shot_do.push(gui::Act::parse(&val("--shot-do")?)?),
            _ => rest.push(x),
        }
    }
    let cfg = Config::parse(rest.clone())?;
    if win.wanted || !cfg.wants_net() {
        return gui::run(rest, cfg, win);
    }
    if cfg.root.is_none() && motor_data::fs::default_install_root().is_none() {
        return Err(format!("{}\n{USAGE}", motor_data::fs::NOT_FOUND));
    }
    let log: Sink = Arc::new(|l| println!("{l}"));
    let mut fleet = Fleet::start(cfg, log)?;
    let frame = Duration::from_secs_f32(1.0 / HZ);
    let mut next = Instant::now();
    while !fleet.step() {
        next += frame;
        match next.checked_duration_since(Instant::now()) {
            Some(d) => std::thread::sleep(d),
            // a slow frame (a race loading): no catching up
            None => next = Instant::now(),
        }
    }
    if fleet.finish() {
        std::process::exit(1);
    }
    Ok(())
}
