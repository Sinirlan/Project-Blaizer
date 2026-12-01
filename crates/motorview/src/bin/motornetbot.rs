//! motornetbot — headless bots that race through a multiplayer server (#7 phase 3): each bot is a player of its own
//! (`netplay::NetPlayer`) with a real race (`Race::load_net`), driven by the game AI (`Race::autopilot`). No window.
//! A test bench for the server, the netcode and the game; not shipped.
//!
//!   motornetbot [installed_game] (--net-server HOST[:PORT] | --net-host PORT)
//!               (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join NAME | --net-daily)
//!               [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--count N] [--car N] [--say TEXT] [--echo] [--load-delay MS]
//!               [--horn SECS] [--horn-name NAME] [--record [NAME]] [--save-demo FILE] [--quit-at SECS] [--net-seat-file F] [--verbose]
//!   motornetbot [installed_game] --net-rejoin F [--net-seat-file F] [--verbose]
//!
//! `--count N` bots ("Bot 1".."Bot N") in one process; with `--net-create` the first opens the session and the others
//! join it. `--car N` gives every bot that car, else they take cars 1, 2, 3, ... `--net-host` runs the server in this
//! process, so one command is a whole race. `--say TEXT`: the first bot says it once its race runs, and every 8 s after
//! (the in-race chat of #7 phase 7a); `--echo`: the first bot answers a human's chat line with "echo: TEXT" (lines of
//! bots and echoes are left alone). `--load-delay MS` (#552): bot N says `loaded` N x MS after its race is loaded, so the
//! loading screen of a human's game can be watched (the ticks come one by one; MS above the server's load timeout
//! makes a bot that is left out). `--horn SECS` (#560): the first bot sounds its horn for 0.3 s every SECS s of its race;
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

use std::time::{Duration, Instant};

use motor_net::proto::{Outcome, Reason, ResultRow, NO_KEY};
use motor_sim::race::fmt_ms;
use motor_sim::{Input, Race};
use motorview::netplay::{NetFlags, NetNote, NetPlayer, NetStage, StuckRescue};

const USAGE: &str = "usage: motornetbot [installed_game] (--net-server HOST[:PORT] | --net-host PORT) (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join NAME | --net-daily) [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--count N] [--car N] [--say TEXT] [--echo] [--load-delay MS] [--horn SECS] [--horn-name NAME] [--record [NAME]] [--save-demo FILE] [--quit-at SECS] [--net-seat-file F] [--verbose] | motornetbot [installed_game] --net-rejoin F [--net-seat-file F] [--verbose]";

/// How long after the results a bot waits for its recording (`--save-demo`): the offer, then the download.
const TAPE_WAIT_MS: u64 = 30_000;

/// The bots' frame rate.
const HZ: f32 = 60.0;

struct Bot {
    name: String,
    net: NetPlayer,
    race: Option<Race>,
    rescue: StuckRescue,
    results: Option<Vec<ResultRow>>,
    /// chat lines to send (`--say`, `--echo`)
    outbox: Vec<String>,
    /// `--say`: when the next one goes (ms)
    say_at: u64,
    /// `--load-delay`: how long after its load this bot says `loaded` (ms), and when it does
    load_delay: u64,
    loaded_at: Option<u64>,
    /// `--save-demo`: where the recording goes once it is in
    save_demo: Option<std::path::PathBuf>,
    /// when the results came (ms), for the wait for the recording
    results_at: Option<u64>,
}

fn main() {
    motorview::log_to_terminal();
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut flags = NetFlags::default();
    let (mut root, mut count, mut car, mut verbose) = (None, 1usize, None, false);
    let (mut say, mut echo, mut load_delay) = (None::<String>, false, 0u64);
    let (mut horn_every, mut horn_name) = (None::<f32>, String::new());
    let (mut record, mut save_demo) = (None::<String>, None::<std::path::PathBuf>);
    let mut quit_at = None::<f64>;
    let mut it = std::env::args().skip(1).peekable();
    while let Some(x) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
        match x.as_str() {
            "--count" => count = val("--count")?.parse().map_err(|_| "bad --count")?,
            "--car" => car = Some(val("--car")?.parse::<u8>().map_err(|_| "bad --car")?),
            "--say" => say = Some(val("--say")?),
            "--echo" => echo = true,
            "--horn" => horn_every = Some(val("--horn")?.parse::<f32>().ok().filter(|s| *s > 0.3).ok_or("bad --horn (seconds above 0.3)")?),
            "--horn-name" => horn_name = val("--horn-name")?,
            "--load-delay" => load_delay = val("--load-delay")?.parse().map_err(|_| "bad --load-delay")?,
            // the NAME is optional: the next word, unless it is a flag
            "--record" => record = Some(it.next_if(|n| !n.starts_with("--")).unwrap_or_default()),
            "--save-demo" => save_demo = Some(val("--save-demo")?.into()),
            "--quit-at" => quit_at = Some(val("--quit-at")?.parse::<f64>().ok().filter(|s| *s >= 0.0).ok_or("bad --quit-at (seconds)")?),
            "--verbose" => verbose = true,
            "-h" | "--help" => return Err(USAGE.into()),
            f if f.starts_with("--") => {
                if !flags.take(f, &mut val)? {
                    return Err(format!("unexpected argument {x}\n{USAGE}"));
                }
            }
            _ if root.is_none() => root = Some(std::path::PathBuf::from(x)),
            _ => return Err(format!("unexpected argument {x}\n{USAGE}")),
        }
    }
    let root = root.or_else(motor_data::fs::default_install_root).ok_or_else(|| format!("{}\n{USAGE}", motor_data::fs::NOT_FOUND))?;
    if !(1..=motor_net::proto::MAX_PLAYERS).contains(&count) {
        return Err(format!("--count 1..{}", motor_net::proto::MAX_PLAYERS));
    }
    let (plan, _host) = flags.start(car.unwrap_or(1), 2, 3, move |l| {
        if verbose || !l.verbose {
            println!("[server {:>8}] {}", fmt_ms(l.ms as u32), l.text);
        }
    })?;
    if plan.rejoin.is_some() && count > 1 {
        return Err("--net-rejoin is one bot: no --count".into());
    }
    let how = match plan.rejoin {
        Some(s) => format!("rejoin as player {}", s.player),
        None if plan.create => "create".into(),
        None => "join".into(),
    };
    println!("server {}, session {:?} ({how}), {count} bot(s)", plan.server, plan.session);
    // what the game races with: the install's files and this process's tuning (no tune.cfg is loaded here)
    let fp = motorview::netplay::fingerprint(&root);
    let mut bots = Vec::new();
    for i in 0..count {
        let mut p = plan.clone();
        p.create &= i == 0;
        // one seat file: the first bot's
        if i > 0 {
            p.seat_file = None;
        }
        p.car = car.unwrap_or((i % 10) as u8 + 1);
        let name = format!("Bot {}", i + 1);
        let colour = [255, (40 * i) as u8, 0];
        // #578: the weekly room knows a player by its key
        let key = if p.daily { bot_key(&name) } else { NO_KEY };
        let mut net = NetPlayer::connect(p, &name, colour, &horn_name, fp, key).map_err(|e| format!("{name}: {e}"))?;
        if let (0, Some(r)) = (i, &record) {
            net.record_on_open(r);
        }
        bots.push(Bot { name, net, race: None, rescue: StuckRescue::default(), results: None, outbox: Vec::new(), say_at: 0, load_delay: load_delay * (i as u64 + 1), loaded_at: None, save_demo: save_demo.clone().filter(|_| i == 0), results_at: None });
    }
    let epoch = Instant::now();
    let frame = Duration::from_secs_f32(1.0 / HZ);
    let mut next = epoch;
    let mut bad = false;
    loop {
        let now_ms = epoch.elapsed().as_millis() as u64;
        // done: every bot has its results (or is out), and a recording that was asked for has come or is given up on
        let waiting = |b: &Bot| b.save_demo.is_some() && !matches!(b.net.stage(), NetStage::Gone(_)) && b.results_at.is_some_and(|t| now_ms < t + TAPE_WAIT_MS);
        if bots.iter().all(|b| matches!(b.net.stage(), NetStage::Done | NetStage::Gone(_))) && !bots.iter().any(waiting) {
            break;
        }
        for (i, b) in bots.iter_mut().enumerate() {
            for note in b.net.poll(now_ms) {
                bad |= on_note(&root, b, note, verbose, echo && i == 0, now_ms);
            }
            if b.loaded_at.is_some_and(|t| now_ms >= t) {
                b.loaded_at = None;
                b.net.loaded();
            }
            // --say: the first bot, once its race runs (the loading barrier is past), then every 8 s
            if let (0, Some(text), NetStage::Racing) = (i, &say, b.net.stage()) {
                if now_ms >= b.say_at {
                    b.say_at = now_ms + 8_000;
                    b.outbox.push(text.clone());
                }
            }
            for t in std::mem::take(&mut b.outbox) {
                b.net.say(&t);
            }
            if let (Some(race), Some(me)) = (b.race.as_mut(), b.net.me()) {
                // --quit-at: silent from here on, no goodbye: the server holds the seat as for a crashed game
                if quit_at.is_some_and(|q| race.started() && race.clock_ms >= q * 1000.0) {
                    let p = &race.racers[me].progress;
                    println!("{:>9}  {}: quits without a goodbye on lap {} ({} keys)", fmt_ms(race.clock_ms as u32), b.name, p.lap, p.keys());
                    std::process::exit(0);
                }
                let dt = b.net.race_frame(race, now_ms, 1.0 / HZ);
                let lap = race.racers[me].progress.lap;
                // --horn: the first bot honks for 0.3 s every SECS s of the race
                if let (0, Some(every)) = (i, horn_every) {
                    race.racers[me].car.horn = race.started() && (race.clock_ms / 1000.0) as f32 % every < 0.3;
                }
                race.step(dt, Input::default());
                if b.rescue.step(race, me, dt) {
                    println!("{:>9}  {}: stuck, respawned", fmt_ms(race.clock_ms as u32), b.name);
                }
                let p = &race.racers[me].progress;
                if p.lap != lap && p.finished_ms.is_none() {
                    println!("{:>9}  {}: lap {}", fmt_ms(race.clock_ms as u32), b.name, p.lap);
                }
            }
        }
        next += frame;
        match next.checked_duration_since(Instant::now()) {
            Some(d) => std::thread::sleep(d),
            // a slow frame (a race loading): no catching up
            None => next = Instant::now(),
        }
    }
    for b in bots.iter().filter(|b| b.save_demo.is_some() && !matches!(b.net.stage(), NetStage::Gone(_))) {
        println!("{}: no recording came (the server does not record this race?)", b.name);
        bad = true;
    }
    let first = bots.iter().find_map(|b| b.results.as_ref());
    if let Some(rows) = first {
        println!("results:");
        for (i, r) in rows.iter().enumerate() {
            let what = match r.outcome {
                Outcome::Finished => fmt_ms(r.ms),
                Outcome::Running => format!("not finished, {} lap(s)", r.laps),
                Outcome::Left => "left".into(),
            };
            let best = if r.best_lap_ms > 0 { fmt_ms(r.best_lap_ms) } else { "-".into() };
            println!("  {}. {:<16} car{:02} slot {}  {what}  best lap {best}", i + 1, r.name, r.car, r.slot);
        }
        let agree = bots.iter().filter_map(|b| b.results.as_ref()).all(|r| r == rows);
        println!("every bot got the same results: {}", if agree { "yes" } else { "NO" });
        bad |= !agree;
    }
    if bad {
        std::process::exit(1);
    }
    Ok(())
}

/// #578: a bot's player key, the same for the same name every time (so its weekly results add up) and never all zeros
/// (`NO_KEY`).
fn bot_key(name: &str) -> motor_net::proto::PlayerKey {
    use std::hash::{Hash, Hasher};
    let half = |n: u8| {
        let mut h = std::hash::DefaultHasher::new();
        ("motornetbot", name, n).hash(&mut h);
        h.finish().to_le_bytes()
    };
    let mut key = [0u8; 16];
    key[..8].copy_from_slice(&half(0));
    key[8..].copy_from_slice(&half(1));
    key[0] |= 1;
    key
}

/// One note for one bot; true when it ends badly.
fn on_note(root: &std::path::Path, b: &mut Bot, note: NetNote, verbose: bool, echo: bool, now_ms: u64) -> bool {
    match note {
        NetNote::Connected { server_name } => println!("{}: connected to {server_name:?}", b.name),
        NetNote::Load { track, laps, cars, me, names, weather } => {
            println!("{}: loading track {track}, {laps} lap(s), {}, slot {me} of {}: {}", b.name, weather.name(), cars.len(), names.iter().zip(&cars).map(|((n, _), c)| format!("{n} (car{c:02})")).collect::<Vec<_>>().join(", "));
            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
            match Race::load_net(root, u32::from(track), &ids, me, Some(u32::from(laps)), None) {
                Ok(mut r) => {
                    // #638: the server's weather, as the game's load does (first, before the other setters)
                    r.set_weather(weather);
                    r.autopilot = true;
                    r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                    b.race = Some(r);
                    if b.load_delay == 0 {
                        b.net.loaded();
                    } else {
                        b.loaded_at = Some(now_ms + b.load_delay);
                    }
                }
                Err(e) => {
                    // the loading barrier gives up on this bot after its timeout
                    println!("{}: cannot load the race: {e}", b.name);
                    b.net.close(0);
                    return true;
                }
            }
        }
        NetNote::Start { .. } => println!("{}: start time set", b.name),
        NetNote::Rejoin { laps_done } => println!("{}: back in the running race, {laps_done} lap(s) done", b.name),
        NetNote::LapDone { slot, lap, ms } if verbose => println!("{}: the server has slot {slot} lap {lap} at {}", b.name, fmt_ms(ms)),
        NetNote::CarFinished { slot, ms } => println!("{}: the server has slot {slot} finished at {}", b.name, fmt_ms(ms)),
        NetNote::Out { slot } => println!("{}: slot {slot} is out", b.name),
        NetNote::Stalled(on) => println!("{}: {}", b.name, if on { "the server is not heard from" } else { "the server is heard again" }),
        NetNote::OutSelf => {
            println!("{}: dropped from the race by the server", b.name);
            return true;
        }
        NetNote::Results(rows) => {
            println!("{}: results in", b.name);
            b.results = Some(rows);
            b.results_at = Some(now_ms);
            b.race = None;
        }
        NetNote::TapeReady { id, bytes } => {
            println!("{}: the server kept recording {id} ({bytes} bytes)", b.name);
            if b.save_demo.is_some() {
                b.net.fetch_tape();
            }
        }
        NetNote::TapeProgress { id, got, total } if verbose => println!("{}: recording {id}: {got} of {total} bytes", b.name),
        NetNote::TapeProgress { .. } => {}
        NetNote::Tape { id, tape, own } => {
            let Some(path) = b.save_demo.take() else { return false };
            println!("{}: recording {id} is in: {} car(s), {} bytes", b.name, tape.cars.len(), tape.bytes());
            let custom = None;
            match motorview::nettape::mde_from_tape(root, &tape, own, custom).and_then(|m| m.save(&path).map(|_| m).map_err(|e| format!("{}: {e}", path.display()))) {
                Ok(m) => println!("{}: wrote {} ({} cars, {} records, {})", b.name, path.display(), m.header.count, m.records.len(), fmt_ms((m.seconds() * 1000.0) as u32)),
                Err(e) => {
                    println!("{}: cannot write the recording: {e}", b.name);
                    return true;
                }
            }
        }
        NetNote::TapeFailed(id) => {
            println!("{}: recording {id} did not come", b.name);
            return b.save_demo.is_some();
        }
        NetNote::Chat { from, text } => {
            println!("{}: chat {}: {text}", b.name, from.as_ref().map_or("server", |f| f.0.as_str()));
            // --echo: a human's line (not the server's, a bot's or an echo) comes back
            if echo && from.as_ref().is_some_and(|f| !f.0.starts_with("Bot ")) && !text.starts_with("echo: ") {
                b.outbox.push(format!("echo: {text}"));
            }
        }
        NetNote::Refused(why) => println!("{}: refused: {why}", b.name),
        // #578: one run per bot, as one race: it says goodbye after it
        NetNote::RunOver(run) => {
            let times: Vec<String> = run.attempts.iter().map(|a| a.void.map_or_else(|| fmt_ms(a.ms), |v| format!("void ({v:?})"))).collect();
            println!("{}: weekly run over ({:?}): {} of {} lap(s); attempts: {}", b.name, run.why, run.laps_done, run.laps, times.join(", "));
            b.race = None;
            b.net.close(now_ms);
        }
        NetNote::Gone(why) => {
            println!("{}: gone: {why}", b.name);
            return why != Reason::Left;
        }
        NetNote::LapDone { .. } | NetNote::Sessions(_) | NetNote::LeftRoom(_) => {}
    }
    false
}
