//! The bots of motornetbot as a value (#820): `Config` = what the flags say, `Fleet` = the bots and their frame loop. The
//! headless run (`main.rs`) and the window's worker thread (`gui.rs`) drive the same `Fleet::step`; every line the bots
//! print goes to a `Sink`, so the headless output is the same text as before the split (#818).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use motor_net::proto::{Fingerprint, Outcome, Phase, Reason, ResultRow, MAX_PLAYERS, NO_KEY};
use motor_sim::race::fmt_ms;
use motor_sim::{AiRow, AiStyle, Difficulty, Driver, Input, Race};
use motorview::netplay::{NetFlags, NetNote, NetPlan, NetPlayer, NetStage, StuckRescue};

pub const USAGE: &str = "usage: motornetbot [installed_game] (--net-server HOST[:PORT] | --net-host PORT) (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join [NAME] | --net-daily) [--difficulty beginner|easy|medium|hard] [--ai-style classic|rivals] [--names A,B,..] [--stay] [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--count N] [--car N] [--say TEXT] [--echo] [--load-delay MS] [--freeze-load SECS] [--horn SECS] [--horn-name NAME] [--record [NAME]] [--save-demo FILE] [--quit-at SECS] [--net-seat-file F] [--verbose] | motornetbot [installed_game] --net-rejoin F [--net-seat-file F] [--verbose]\n       motornetbot [installed_game] [--gui] [any of the above] [--shot out.png [--size WxH] [--shot-after SECS [--shot-do SECS:add|remove:ROW|say:TEXT]...]]   (no --net flag: the window)";

/// Where the bots' lines go (the terminal, or the window's log).
pub type Sink = Arc<dyn Fn(String) + Send + Sync>;

/// One line to a sink, `format!` style.
macro_rules! out {
    ($log:expr, $($arg:tt)*) => { ($log)(format!($($arg)*)) };
}

/// How long after the results a bot waits for its recording (`--save-demo`): the offer, then the download.
const TAPE_WAIT_MS: u64 = 30_000;

/// The bots' frame rate.
pub const HZ: f32 = 60.0;

/// How long a removed bot's connection is still polled, on top of `--net-lag`, so its goodbye gets out.
const LEAVE_MS: u64 = 500;

/// What the flags say.
pub struct Config {
    pub root: Option<PathBuf>,
    pub flags: NetFlags,
    pub count: usize,
    pub car: Option<u8>,
    pub verbose: bool,
    pub say: Option<String>,
    pub echo: bool,
    pub load_delay: u64,
    pub horn_every: Option<f32>,
    pub horn_name: String,
    pub record: Option<String>,
    pub save_demo: Option<PathBuf>,
    pub quit_at: Option<f64>,
    pub freeze: Option<Duration>,
    pub difficulty: Difficulty,
    pub style: AiStyle,
    pub names: Vec<String>,
    pub stay: bool,
}

impl Config {
    /// The flags of `USAGE` (no `--gui` and no `--shot`: `main` takes those out first).
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Config, String> {
        let mut c = Config {
            root: None,
            flags: NetFlags::default(),
            count: 1,
            car: None,
            verbose: false,
            say: None,
            echo: false,
            load_delay: 0,
            horn_every: None,
            horn_name: String::new(),
            record: None,
            save_demo: None,
            quit_at: None,
            freeze: None,
            difficulty: Difficulty::Medium,
            style: AiStyle::Rivals,
            names: Vec::new(),
            stay: false,
        };
        let mut it = args.into_iter().peekable();
        while let Some(x) = it.next() {
            // #818: `--net-join` without a NAME (the next word is a flag, or none) joins the first open session
            let x = if x == "--net-join" && it.peek().is_none_or(|n| n.starts_with("--")) { "--net-join-any".to_string() } else { x };
            let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
            match x.as_str() {
                "--difficulty" => c.difficulty = Difficulty::parse(&val("--difficulty")?).ok_or("--difficulty beginner|easy|medium|hard")?,
                "--ai-style" => c.style = AiStyle::parse(&val("--ai-style")?).ok_or("--ai-style classic|rivals")?,
                "--names" => c.names = val("--names")?.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect(),
                "--stay" => c.stay = true,
                "--count" => c.count = val("--count")?.parse().map_err(|_| "bad --count")?,
                "--car" => c.car = Some(val("--car")?.parse::<u8>().map_err(|_| "bad --car")?),
                "--say" => c.say = Some(val("--say")?),
                "--echo" => c.echo = true,
                "--horn" => c.horn_every = Some(val("--horn")?.parse::<f32>().ok().filter(|s| *s > 0.3).ok_or("bad --horn (seconds above 0.3)")?),
                "--horn-name" => c.horn_name = val("--horn-name")?,
                "--load-delay" => c.load_delay = val("--load-delay")?.parse().map_err(|_| "bad --load-delay")?,
                "--freeze-load" => c.freeze = Some(val("--freeze-load")?.parse::<f64>().ok().filter(|s| *s >= 0.0).map(Duration::from_secs_f64).ok_or("bad --freeze-load (seconds)")?),
                // the NAME is optional: the next word, unless it is a flag
                "--record" => c.record = Some(it.next_if(|n| !n.starts_with("--")).unwrap_or_default()),
                "--save-demo" => c.save_demo = Some(val("--save-demo")?.into()),
                "--quit-at" => c.quit_at = Some(val("--quit-at")?.parse::<f64>().ok().filter(|s| *s >= 0.0).ok_or("bad --quit-at (seconds)")?),
                "--verbose" => c.verbose = true,
                "-h" | "--help" => return Err(USAGE.into()),
                f if f.starts_with("--") => {
                    if !c.flags.take(f, &mut val)? {
                        return Err(format!("unexpected argument {x}\n{USAGE}"));
                    }
                }
                _ if c.root.is_none() => c.root = Some(PathBuf::from(x)),
                _ => return Err(format!("unexpected argument {x}\n{USAGE}")),
            }
        }
        Ok(c)
    }

    /// Any `--net-*` flag given (the window opens when none is).
    pub fn wants_net(&self) -> bool {
        self.flags.wanted()
    }
}

/// A bot's state for the window.
#[derive(Clone, Debug)]
pub struct BotView {
    /// what `Fleet::remove_bot` takes; never used twice in a run
    pub id: u32,
    pub name: String,
    pub colour: [u8; 3],
    pub car: u8,
    pub stage: NetStage,
    /// it sits in a room whose race runs without it (it joined late, or was dropped): the next race is its
    pub waiting: bool,
    /// the session it is in
    pub room: Option<(u16, String)>,
    pub lap: u8,
    /// the race clock, while a race runs
    pub clock_ms: Option<f64>,
    /// the kind of the last note it got (`NetNote::kind`)
    pub last: &'static str,
}

struct Bot {
    id: u32,
    /// which of the fleet's identities it is (name, colour, car, driver): 0 = the first
    seat: usize,
    name: String,
    colour: [u8; 3],
    car: u8,
    /// #818: the League driver it is (its character drives the car), if the install has profiles
    driver: Option<Driver>,
    /// #818: the session it was last seen in, to say when it enters one
    room: Option<u16>,
    room_name: String,
    /// #820: the kind of the last note
    last: &'static str,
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
    /// `--freeze-load` (#788): the bot freezes after its load; 1 = `Compiling` queued, 2 = sent by this frame's poll (the
    /// freeze is due), 3 = over
    freeze_load: bool,
    freezing: u8,
    /// `--save-demo`: where the recording goes once it is in
    save_demo: Option<PathBuf>,
    /// when the results came (ms), for the wait for the recording
    results_at: Option<u64>,
}

/// How the bots' races are set up (#818): the AI row (`--difficulty`) and the AI's style.
#[derive(Clone, Copy)]
struct RaceAi {
    row: AiRow,
    style: AiStyle,
}

/// The bots, the server they may host, and the clock of their frames.
pub struct Fleet {
    root: PathBuf,
    ai: RaceAi,
    bots: Vec<Bot>,
    /// the bots' names, for `--echo`
    own: Vec<String>,
    cfg: Config,
    stay: bool,
    /// what every bot connects with (the first creates the session, if the flags say so)
    plan: NetPlan,
    drivers: Vec<Driver>,
    fp: Fingerprint,
    next_id: u32,
    /// removed bots' connections, polled until the time (ms) so their goodbye gets out
    leaving: Vec<(NetPlayer, u64)>,
    /// `close_all`: the run is not over before this time (ms)
    closing: u64,
    epoch: Instant,
    bad: bool,
    log: Sink,
    /// `--net-host`: the server runs until the fleet is dropped
    _host: Option<motor_net::server::ServerHandle>,
}

impl Fleet {
    /// Connect the bots (`--net-host` starts the server first).
    pub fn start(cfg: Config, log: Sink) -> Result<Fleet, String> {
        let root = cfg.root.clone().or_else(motor_data::fs::default_install_root).ok_or_else(|| motor_data::fs::NOT_FOUND.to_string())?;
        if !(1..=motor_net::proto::MAX_PLAYERS).contains(&cfg.count) {
            return Err(format!("--count 1..{}", motor_net::proto::MAX_PLAYERS));
        }
        let (verbose, server_log) = (cfg.verbose, log.clone());
        let (plan, host) = cfg.flags.start(cfg.car.unwrap_or(1), 2, 3, move |l| {
            if verbose || !l.verbose {
                server_log(format!("[server {:>8}] {}", fmt_ms(l.ms as u32), l.text));
            }
        })?;
        if plan.rejoin.is_some() && cfg.count > 1 {
            return Err("--net-rejoin is one bot: no --count".into());
        }
        // #818: a bot that finds its room by itself is there for a while; one weekly run is one run
        let stay = (cfg.stay || plan.joins_any()) && !plan.daily;
        let how = match plan.rejoin {
            Some(s) => format!("rejoin as player {}", s.player),
            None if plan.create => "create".into(),
            None if plan.joins_any() => "join the first open one".into(),
            None => "join".into(),
        };
        let stays = if stay { ", staying for every race" } else { "" };
        out!(log, "server {}, session {:?} ({how}), {} bot(s), {} AI on {:?}{stays}", plan.server, plan.session, cfg.count, cfg.style.label(), cfg.difficulty);
        let ai = RaceAi { row: AiRow::Difficulty(cfg.difficulty), style: cfg.style };
        let drivers = motor_sim::session::load_drivers(&root);
        // what the game races with: the install's files and this process's tuning (no tune.cfg is loaded here)
        let fp = motorview::netplay::fingerprint(&root);
        let own = Vec::new();
        let mut fleet = Fleet { root, ai, bots: Vec::new(), own, cfg, stay, plan: plan.clone(), drivers, fp, next_id: 0, leaving: Vec::new(), closing: 0, epoch: Instant::now(), bad: false, log, _host: host };
        for i in 0..fleet.cfg.count {
            let mut p = plan.clone();
            p.create &= i == 0;
            // one seat file: the first bot's
            if i > 0 {
                p.seat_file = None;
            }
            let mut bot = fleet.new_bot(i, p)?;
            if let (0, Some(r)) = (i, &fleet.cfg.record) {
                bot.net.record_on_open(r);
            }
            bot.save_demo = fleet.cfg.save_demo.clone().filter(|_| i == 0);
            fleet.bots.push(bot);
        }
        Ok(fleet)
    }

    /// Connect the bot of identity `seat` with plan `p` (its car is set here).
    fn new_bot(&mut self, seat: usize, mut p: NetPlan) -> Result<Bot, String> {
        let cfg = &self.cfg;
        p.car = cfg.car.unwrap_or((seat % 10) as u8 + 1);
        let car = p.car;
        let driver = self.drivers.get(seat % self.drivers.len().max(1)).cloned();
        let name = match (cfg.names.get(seat), &driver) {
            (Some(n), _) => n.clone(),
            (None, Some(d)) if !p.daily => motor_sim::racecraft::shown_nick(&d.nick, cfg.style).to_string(),
            _ => format!("Bot {}", seat + 1),
        };
        // the server keeps this much of a name; the echo below knows the bots by it
        let name: String = name.chars().take(motor_net::proto::NAME_CHARS).collect();
        let colour = driver.as_ref().map_or([255, (40 * seat) as u8, 0], |d| d.colour);
        // #578: the weekly room knows a player by its key
        let key = if p.daily { bot_key(&name) } else { NO_KEY };
        let mut net = NetPlayer::connect(p, &name, colour, &cfg.horn_name, self.fp, key).map_err(|e| format!("{name}: {e}"))?;
        if self.stay {
            net.stay_on();
        }
        self.own.push(name.clone());
        self.next_id += 1;
        Ok(Bot {
            id: self.next_id,
            seat,
            name,
            colour,
            car,
            driver,
            room: None,
            room_name: String::new(),
            last: "",
            net,
            race: None,
            rescue: StuckRescue::default(),
            results: None,
            outbox: Vec::new(),
            say_at: 0,
            load_delay: cfg.load_delay * (seat as u64 + 1),
            loaded_at: None,
            freeze_load: cfg.freeze.is_some(),
            freezing: 0,
            save_demo: None,
            results_at: None,
        })
    }

    /// Why `add_bot` cannot add one now.
    pub fn full(&self) -> Option<&'static str> {
        if self.plan.rejoin.is_some() {
            Some("--net-rejoin is one bot")
        } else if self.bots.iter().filter(|b| !matches!(b.net.stage(), NetStage::Gone(_))).count() >= MAX_PLAYERS {
            Some("a room holds no more bots")
        } else {
            None
        }
    }

    /// #820: one more bot while the others run. It joins the room the others are in (by its name; while none is in
    /// one yet, as the flags say, never creating a second one). A room that is racing takes it in for its next race.
    pub fn add_bot(&mut self) -> Result<(), String> {
        if let Some(why) = self.full() {
            return Err(why.into());
        }
        let seat = (0..).find(|s| self.bots.iter().all(|b| b.seat != *s)).unwrap_or(0);
        let mut p = self.plan.clone();
        (p.create, p.seat_file) = (false, None);
        if let Some(b) = self.bots.iter().find(|b| b.room.is_some() && !p.daily) {
            p.session = b.room_name.clone();
        }
        let bot = self.new_bot(seat, p)?;
        out!(self.log, "{}: added", bot.name);
        self.bots.push(bot);
        Ok(())
    }

    /// #820: bot `id` says goodbye and is gone from the fleet; the next one is the first from here on (`--say`,
    /// `--echo`, `--horn`, the printed results).
    pub fn remove_bot(&mut self, id: u32) {
        let Some(i) = self.bots.iter().position(|b| b.id == id) else { return };
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let mut b = self.bots.remove(i);
        b.net.close(now_ms);
        out!(self.log, "{}: removed", b.name);
        let until = now_ms + LEAVE_MS + u64::from(b.net.plan().link.lag_ms);
        self.leaving.push((b.net, until));
    }

    /// The name of the bot `say` speaks as: the first one that is in a room.
    pub fn speaker(&self) -> Option<&str> {
        self.bots.iter().find(|b| in_room(b.net.stage())).map(|b| b.name.as_str())
    }

    /// #820: a chat line of the window's, said by `speaker`. False when no bot is in a room.
    pub fn say(&mut self, text: &str) -> bool {
        let Some(b) = self.bots.iter_mut().find(|b| in_room(b.net.stage())) else { return false };
        b.outbox.push(text.to_string());
        true
    }

    /// One frame of every bot (the caller paces them at `HZ`). True when the run is over: every bot has its results (or
    /// is out), and a recording that was asked for has come or is given up on.
    pub fn step(&mut self) -> bool {
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        // a removed bot's connection: only polled until its goodbye is out
        self.leaving.retain_mut(|(net, until)| {
            let _ = net.poll(now_ms);
            now_ms < *until
        });
        let (stay, log) = (self.stay, &*self.log);
        let waiting = |b: &Bot| b.save_demo.is_some() && !matches!(b.net.stage(), NetStage::Gone(_)) && b.results_at.is_some_and(|t| now_ms < t + TAPE_WAIT_MS);
        // #818 `--stay`: only when every bot is gone (dropped, the room closed) or the process is stopped
        let over = |b: &Bot| matches!(b.net.stage(), NetStage::Gone(_)) || (!stay && b.net.stage() == NetStage::Done);
        if self.bots.iter().all(over) && !self.bots.iter().any(waiting) && self.leaving.is_empty() && now_ms >= self.closing {
            return true;
        }
        let cfg = &self.cfg;
        let mut freeze_now = false;
        for (i, b) in self.bots.iter_mut().enumerate() {
            // --freeze-load: the `Compiling` queued last frame goes out with this poll
            if b.freezing == 1 {
                (b.freezing, freeze_now) = (2, true);
            }
            for note in b.net.poll(now_ms) {
                // #818 `--stay`: the first bot prints each race's results as they come
                self.bad |= on_note(&self.root, self.ai, b, note, cfg.verbose, (cfg.echo && i == 0).then_some(&self.own[..]), stay && i == 0, now_ms, log);
            }
            // #818: say which session a bot is in (the first open one is found by itself)
            let room = b.net.client().room().map(|r| (r.id, r.name.clone()));
            if room.as_ref().map(|r| r.0) != b.room {
                b.room = room.as_ref().map(|r| r.0);
                b.room_name = room.as_ref().map(|r| r.1.clone()).unwrap_or_default();
                if let Some((id, name)) = room {
                    out!(log, "{}: in session {id} {name:?}", b.name);
                }
            }
            if b.loaded_at.is_some_and(|t| now_ms >= t) {
                b.loaded_at = None;
                b.net.loaded();
            }
            // --say: the first bot, once its race runs (the loading barrier is past), then every 8 s
            if let (0, Some(text), NetStage::Racing) = (i, &cfg.say, b.net.stage()) {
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
                if cfg.quit_at.is_some_and(|q| race.started() && race.clock_ms >= q * 1000.0) {
                    let p = &race.racers[me].progress;
                    out!(log, "{:>9}  {}: quits without a goodbye on lap {} ({} keys)", fmt_ms(race.clock_ms as u32), b.name, p.lap, p.keys());
                    std::process::exit(0);
                }
                let dt = b.net.race_frame(race, now_ms, 1.0 / HZ);
                let lap = race.racers[me].progress.lap;
                // --horn: the first bot honks for 0.3 s every SECS s of the race
                if let (0, Some(every)) = (i, cfg.horn_every) {
                    race.racers[me].car.horn = race.started() && (race.clock_ms / 1000.0) as f32 % every < 0.3;
                }
                race.step(dt, Input::default());
                if b.rescue.step(race, me, dt) {
                    out!(log, "{:>9}  {}: stuck, respawned", fmt_ms(race.clock_ms as u32), b.name);
                }
                let p = &race.racers[me].progress;
                if p.lap != lap && p.finished_ms.is_none() {
                    out!(log, "{:>9}  {}: lap {}", fmt_ms(race.clock_ms as u32), b.name, p.lap);
                }
            }
        }
        // --freeze-load: the frame that builds the shaders holds every bot; then they say loaded
        if let (true, Some(d)) = (freeze_now, cfg.freeze) {
            out!(log, "{} bot(s) build their shaders: silent for {:.1} s", self.bots.iter().filter(|b| b.freezing == 2).count(), d.as_secs_f64());
            std::thread::sleep(d);
            let now_ms = self.epoch.elapsed().as_millis() as u64;
            for b in self.bots.iter_mut().filter(|b| b.freezing == 2) {
                b.freezing = 3;
                if b.load_delay == 0 {
                    b.net.loaded();
                } else {
                    b.loaded_at = Some(now_ms + b.load_delay);
                }
            }
        }
        false
    }

    /// What the run came to: the missing recordings and the results of a run without `--stay`. True when it ended badly.
    pub fn finish(&mut self) -> bool {
        let log = &*self.log;
        for b in self.bots.iter().filter(|b| b.save_demo.is_some() && !matches!(b.net.stage(), NetStage::Gone(_))) {
            out!(log, "{}: no recording came (the server does not record this race?)", b.name);
            self.bad = true;
        }
        let first = self.bots.iter().find_map(|b| b.results.as_ref());
        if let (Some(rows), false) = (first, self.stay) {
            print_results(rows, log);
            let agree = self.bots.iter().filter_map(|b| b.results.as_ref()).all(|r| r == rows);
            out!(log, "every bot got the same results: {}", if agree { "yes" } else { "NO" });
            self.bad |= !agree;
        }
        self.bad
    }

    /// Every bot says goodbye (the window's Stop); `step` goes on until they are gone.
    pub fn close_all(&mut self) {
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        for b in &mut self.bots {
            b.net.close(now_ms);
            self.closing = self.closing.max(now_ms + LEAVE_MS + u64::from(b.net.plan().link.lag_ms));
        }
    }

    /// The bots as the window shows them.
    pub fn view(&self) -> Vec<BotView> {
        self.bots
            .iter()
            .map(|b| {
                let me = b.net.me();
                let race = b.race.as_ref().zip(me);
                let stage = b.net.stage();
                let waiting = stage == NetStage::InRoom && b.net.client().room().is_some_and(|r| r.phase != Phase::Lobby);
                BotView {
                    id: b.id,
                    name: b.name.clone(),
                    colour: b.colour,
                    car: b.car,
                    stage,
                    waiting,
                    room: b.room.map(|id| (id, b.room_name.clone())),
                    lap: race.map_or(0, |(r, me)| r.racers[me].progress.lap as u8),
                    clock_ms: race.filter(|(r, _)| r.started()).map(|(r, _)| r.clock_ms),
                    last: b.last,
                }
            })
            .collect()
    }
}

/// A bot at this stage can chat.
fn in_room(s: NetStage) -> bool {
    matches!(s, NetStage::InRoom | NetStage::Loading | NetStage::Racing | NetStage::Done)
}

fn print_results(rows: &[ResultRow], log: &dyn Fn(String)) {
    out!(log, "results:");
    for (i, r) in rows.iter().enumerate() {
        let what = match r.outcome {
            Outcome::Finished => fmt_ms(r.ms),
            Outcome::Running => format!("not finished, {} lap(s)", r.laps),
            Outcome::Left => "left".into(),
        };
        let best = if r.best_lap_ms > 0 { fmt_ms(r.best_lap_ms) } else { "-".into() };
        out!(log, "  {}. {:<16} car{:02} slot {}  {what}  best lap {best}", i + 1, r.name, r.car, r.slot);
    }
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

/// One note for one bot; true when it ends badly. `echo`: the names of this process's bots, when this bot answers the
/// others' chat (`--echo`).
#[allow(clippy::too_many_arguments)]
fn on_note(root: &Path, ai: RaceAi, b: &mut Bot, note: NetNote, verbose: bool, echo: Option<&[String]>, show_results: bool, now_ms: u64, log: &dyn Fn(String)) -> bool {
    b.last = note.kind();
    match note {
        NetNote::Connected { server_name } => out!(log, "{}: connected to {server_name:?}", b.name),
        NetNote::Load { track, laps, cars, me, names, weather } => {
            out!(log, "{}: loading track {track}, {laps} lap(s), {}, slot {me} of {}: {}", b.name, weather.name(), cars.len(), names.iter().zip(&cars).map(|((n, _), c)| format!("{n} (car{c:02})")).collect::<Vec<_>>().join(", "));
            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
            match Race::load_net_row(root, u32::from(track), &ids, me, Some(u32::from(laps)), ai.row, None) {
                Ok(mut r) => {
                    // #638: the server's weather, as the game's load does (first, before the other setters)
                    r.set_weather(weather);
                    // #818: the bot's League driver in its own seat (the race gives the local slot the player's), so
                    // the style below hands the car that driver's character
                    if let Some(d) = &b.driver {
                        r.racers[me].ai.set_temper(d.temper);
                        r.racers[me].driver = d.clone();
                    }
                    r.set_ai_style(ai.style);
                    r.autopilot = true;
                    r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                    b.race = Some(r);
                    // --stay: a fresh race, a fresh stuck timer
                    b.rescue = StuckRescue::default();
                    if b.freeze_load && b.freezing == 0 {
                        // --freeze-load: loaded once the freeze is over
                        b.net.compiling();
                        b.freezing = 1;
                    } else if b.load_delay == 0 {
                        b.net.loaded();
                    } else {
                        b.loaded_at = Some(now_ms + b.load_delay);
                    }
                }
                Err(e) => {
                    // the loading barrier gives up on this bot after its timeout
                    out!(log, "{}: cannot load the race: {e}", b.name);
                    b.net.close(0);
                    return true;
                }
            }
        }
        NetNote::Start { .. } => out!(log, "{}: start time set", b.name),
        NetNote::Rejoin { laps_done } => out!(log, "{}: back in the running race, {laps_done} lap(s) done", b.name),
        NetNote::LapDone { slot, lap, ms } if verbose => out!(log, "{}: the server has slot {slot} lap {lap} at {}", b.name, fmt_ms(ms)),
        NetNote::CarFinished { slot, ms } => out!(log, "{}: the server has slot {slot} finished at {}", b.name, fmt_ms(ms)),
        NetNote::Out { slot } => out!(log, "{}: slot {slot} is out", b.name),
        NetNote::Stalled(on) => out!(log, "{}: {}", b.name, if on { "the server is not heard from" } else { "the server is heard again" }),
        NetNote::OutSelf => {
            out!(log, "{}: dropped from the race by the server", b.name);
            return true;
        }
        NetNote::Results(rows) => {
            out!(log, "{}: results in", b.name);
            if show_results {
                print_results(&rows, log);
            }
            b.results = Some(rows);
            b.results_at = Some(now_ms);
            b.race = None;
        }
        NetNote::TapeReady { id, bytes } => {
            out!(log, "{}: the server kept recording {id} ({bytes} bytes)", b.name);
            if b.save_demo.is_some() {
                b.net.fetch_tape();
            }
        }
        NetNote::TapeProgress { id, got, total } if verbose => out!(log, "{}: recording {id}: {got} of {total} bytes", b.name),
        NetNote::TapeProgress { .. } => {}
        NetNote::Tape { id, tape, own } => {
            let Some(path) = b.save_demo.take() else { return false };
            out!(log, "{}: recording {id} is in: {} car(s), {} bytes", b.name, tape.cars.len(), tape.bytes());
            let custom = None;
            match motorview::nettape::mde_from_tape(root, &tape, own, custom).and_then(|m| m.save(&path).map(|_| m).map_err(|e| format!("{}: {e}", path.display()))) {
                Ok(m) => out!(log, "{}: wrote {} ({} cars, {} records, {})", b.name, path.display(), m.header.count, m.records.len(), fmt_ms((m.seconds() * 1000.0) as u32)),
                Err(e) => {
                    out!(log, "{}: cannot write the recording: {e}", b.name);
                    return true;
                }
            }
        }
        NetNote::TapeFailed(id) => {
            out!(log, "{}: recording {id} did not come", b.name);
            return b.save_demo.is_some();
        }
        NetNote::Chat { from, text } => {
            out!(log, "{}: chat {}: {text}", b.name, from.as_ref().map_or("server", |f| f.0.as_str()));
            // --echo: a human's line (not the server's, a bot's or an echo) comes back
            if echo.is_some_and(|own| from.as_ref().is_some_and(|f| !own.contains(&f.0))) && !text.starts_with("echo: ") {
                b.outbox.push(format!("echo: {text}"));
            }
        }
        NetNote::Refused(why) => out!(log, "{}: refused: {why}", b.name),
        // #578: one run per bot, as one race: it says goodbye after it
        NetNote::RunOver(run) => {
            let times: Vec<String> = run.attempts.iter().map(|a| a.void.map_or_else(|| fmt_ms(a.ms), |v| format!("void ({v:?})"))).collect();
            out!(log, "{}: weekly run over ({:?}): {} of {} lap(s); attempts: {}", b.name, run.why, run.laps_done, run.laps, times.join(", "));
            b.race = None;
            b.net.close(now_ms);
        }
        NetNote::Gone(why) => {
            out!(log, "{}: gone: {why}", b.name);
            return why != Reason::Left;
        }
        NetNote::LapDone { .. } | NetNote::Sessions(_) | NetNote::LeftRoom(_) => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Step the fleet until `done` (10 s at most).
    fn until(f: &mut Fleet, what: &str, done: impl Fn(&Fleet) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(f) {
            assert!(Instant::now() < end, "timed out: {what}");
            assert!(!f.step(), "the run ended: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn lobby(f: &Fleet) -> usize {
        f.view().iter().filter(|b| b.stage == NetStage::InRoom && b.room.as_ref().is_some_and(|r| r.1 == "Test")).count()
    }

    /// #820: on a server of its own (no game data: the room waits for 8, so no race loads), a bot is added to the
    /// others' room, one chats, the first is removed and the next one speaks; the last removal ends the run.
    #[test]
    fn bots_are_added_and_removed_while_running() {
        // stand-ins for the car files: the server wants the creator to have the car it creates with
        let root = std::env::temp_dir().join(format!("motornetbot-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Game")).unwrap();
        for n in 1..=motor_net::proto::CAR_MAX {
            std::fs::write(root.join(format!("Game/car{n:02}.car")), "CarName Test\n").unwrap();
        }
        let args = ["--net-host", "0", "--net-create", "Test", "--net-min-players", "8", "--count", "2"];
        let mut cfg = Config::parse(args.iter().map(|a| a.to_string())).unwrap();
        cfg.root = Some(root.clone());
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let into = lines.clone();
        let mut f = Fleet::start(cfg, Arc::new(move |l| into.lock().unwrap().push(l))).unwrap();
        until(&mut f, "two in the room", |f| lobby(f) == 2);
        f.add_bot().unwrap();
        until(&mut f, "the third joins", |f| lobby(f) == 3);
        let ids: Vec<u32> = f.view().iter().map(|b| b.id).collect();
        let first = f.view()[0].name.clone();
        assert_eq!(f.speaker(), Some(first.as_str()));
        assert!(f.say("hello"));
        until(&mut f, "the chat comes back", |_| lines.lock().unwrap().iter().filter(|l| l.ends_with(&format!("chat {first}: hello"))).count() == 3);
        f.remove_bot(ids[0]);
        let second = f.view()[0].name.clone();
        assert_eq!((f.view().len(), f.speaker()), (2, Some(second.as_str())));
        // its seat is free again: the same bot comes back, under a new id
        f.add_bot().unwrap();
        assert!(f.view().iter().any(|b| b.name == first && !ids.contains(&b.id)));
        until(&mut f, "it is back", |f| lobby(f) == 3);
        for _ in 0..5 {
            f.add_bot().unwrap();
        }
        assert!(f.full().is_some() && f.add_bot().is_err());
        for id in f.view().iter().map(|b| b.id).collect::<Vec<_>>() {
            f.remove_bot(id);
        }
        assert!(!f.say("nobody"));
        let end = Instant::now() + Duration::from_secs(5);
        while !f.step() {
            assert!(Instant::now() < end, "the run does not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
