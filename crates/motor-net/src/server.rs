//! The relay and referee server (#7, our design): connections, the session browser, the rooms (`session`), the
//! car-state relay. One UDP port, no game data. `motorhead-server` runs it headless; the game runs the same code
//! on a thread for "Host on this PC" (`spawn`).
//!
//! `Server` does no timekeeping of its own: `wait` blocks on the socket, `step(now_ms)` handles what came and runs
//! the timers. Besides its log it gives a read-only `snapshot` of everything it knows and takes `Admin` commands;
//! the program's console, the tests and a later web page (#414) all use those two.
//!
//! Limits here: `max_clients`, `max_sessions`, the sizes `transport` and `proto` enforce, the cookie handshake (no
//! state and no large answer for an address that has not proved itself), and the rates of `limit`: every datagram
//! passes its connection's bucket, or its address's when it has no connection, before anything in it is read.
//!
//! A player in a session who goes quiet keeps the seat (#7 phase 6): away after `away_ms` (the room says so, the
//! start waits, nothing is sent into the silence), dropped only after `seat_ms`. Heard again, also from a new
//! address after a Rebind (`transport`), the connection carries on where it was, with everything it missed still
//! queued. The session owner can kick (`ClientMsg::Kick`); the address stays out of that session.
//!
//! A recorded race (#412, `session`, `tape`) is sent to a player who asks (`GetTape`) in `TapePart`s, pushed by the
//! server: at most `TAPE_WINDOW` unacknowledged reliable messages on the connection and `ServerConfig::tape_rate`
//! bytes a second, so a download never fills the reliable queue (1024 unacked is a dead peer) and never crowds a race.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::bans;
use crate::daily::calendar::Day;
use crate::daily::standings::See;
use crate::daily::store::{self as daily_store, Job as DailyJob, KeyHash, Loaded as DailyFiles, Register, Write as DailyWrite};
use crate::records::{self, Board, Job as RecordJob, Record, Src};
use crate::upload::{self, Job as UploadJob};
use crate::daily::{room, Daily, DailyCfg, WeeklyUpload};
use crate::limit::{addr_key, AddrLimits, Bucket, Limits};
use crate::proto::*;
use crate::session::{Member, Out, RaceReport, RaceResult, RecordCfg, Session, Timing};
use crate::transport::{self, Cookies, Datagram, Endpoint, Link, UdpLink, BYE_REPEAT, RECV_BUF, REJOIN_MS, SEAT_MS, TIMEOUT_MS};
use crate::wire::{clean, Rng};

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// shown to players in `Welcome`
    pub name: String,
    /// the game version a player must have: `motor_version::DISPLAY`
    pub version: String,
    pub max_sessions: usize,
    /// connections
    pub max_clients: usize,
    pub timing: Timing,
    /// car states go out this often
    pub relay_hz: u32,
    /// silence after which a connection outside a session is dropped
    pub timeout_ms: u64,
    /// silence after which a player in a session is shown as away (`RoomPlayer::AWAY`)
    pub away_ms: u64,
    /// silence after which a player in a session loses the seat
    pub seat_ms: u64,
    /// #554: a racer's seat in a running race is held this long after the player was last heard, for a `Rejoin`
    /// from the restarted game (`RejoinTimeout`)
    pub rejoin_ms: u64,
    pub limits: Limits,
    /// said to a player who enters a room, as a line from the server in the room's chat; empty = nothing
    pub motd: String,
    /// addresses banned from the start (what `bans::load` read)
    pub bans: Vec<IpAddr>,
    /// where the bans are kept: rewritten whenever one is added or removed; `None` = in memory only
    pub ban_file: Option<PathBuf>,
    /// for the grid draws; `None` = from the operating system
    pub seed: Option<u64>,
    /// race recording (#412): allowed at all, and the size a recording stops at
    pub record: RecordCfg,
    /// a recording goes to a player at most this fast, bytes per second (`TapeRate`)
    pub tape_rate: u32,
    /// the race archive (#563): every finished recording is also kept here as a file; `None` = in memory only
    pub record_dir: Option<PathBuf>,
    /// the archive keeps this many recordings, the newest
    pub record_keep: usize,
    /// the weekly challenge (#578): its settings (`Daily*`), and what `daily::store::open` read of its folder at the
    /// program's start (like `bans`)
    pub daily: DailyCfg,
    pub daily_files: DailyFiles,
    /// #672: `spawn` logs one `stats` line this often (`LogStats`); 0 = never
    pub stats_ms: u64,
    /// #715: the races and weekly runs are watched for suspicious car states (`Telemetry`, `telemetry::RaceWatch`); a
    /// room takes it when it is made, a weekly run when it starts
    pub telemetry: bool,
    /// #816: official race times and weekly laps are kept for `/api/records` (`Records`), in `records_dir`
    /// (`RecordsDir`), starting from what `records::open` read there at the program's start (like `bans`)
    pub records: bool,
    pub records_dir: Option<PathBuf>,
    /// #865: a name belongs to the first player key that uses it, in every room (`ReserveNames`); the keys and claims
    /// are kept in `daily.dir` (`DailyDir`), opened into `daily_files` like the weekly challenge's
    pub reserve_names: bool,
    pub records_board: Board,
    /// the places a table of `/api/records` gives (`RecordsTop`)
    pub records_top: usize,
    /// #835: each official race becomes a report file in `upload_dir` (`Upload`, `UploadDir`, `upload`); a room takes
    /// `upload` when it is made, and the writer runs whenever the folder is set
    pub upload: bool,
    pub upload_dir: Option<PathBuf>,
}

impl Default for ServerConfig {
    fn default() -> ServerConfig {
        ServerConfig { name: "Motorhead server".into(), version: motor_version::DISPLAY.into(), max_sessions: 32, max_clients: 128, timing: Timing::default(), relay_hz: 60, timeout_ms: TIMEOUT_MS, away_ms: 3000, seat_ms: SEAT_MS, rejoin_ms: REJOIN_MS, limits: Limits::default(), motd: String::new(), bans: Vec::new(), ban_file: None, seed: None, record: RecordCfg::default(), tape_rate: 256 * 1024, record_dir: None, record_keep: 20, daily: DailyCfg::default(), daily_files: DailyFiles::default(), stats_ms: STATS_MS, telemetry: true, records: false, records_dir: None, reserve_names: false, records_board: Board::default(), records_top: records::TOP_DEFAULT, upload: false, upload_dir: None }
    }
}

/// The settings a running server takes at once from the web page's Server Settings (#634): the `Edit::Live` keys of
/// `config`. The rest wait for the next start (`config::Edit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveConfig {
    pub name: String,
    pub motd: String,
    pub max_sessions: usize,
    pub max_clients: usize,
    pub max_per_addr: usize,
    pub seat_ms: u64,
    pub rejoin_ms: u64,
    /// `ReadyDelay`, `LoadTimeout`, `StartLead`, `FinishTimeout`, `MinLap`: a room copies them when it is made
    pub ready_delay_ms: u64,
    pub load_timeout_ms: u64,
    pub start_lead_ms: u64,
    pub finish_timeout_ms: u64,
    pub min_lap_ms: u64,
    /// `Record`, `RecordMaxMb`: likewise a room's own from when it is made
    pub record: RecordCfg,
    pub tape_rate: u32,
    /// `Telemetry` (#715): likewise; the weekly room's runs from their start
    pub telemetry: bool,
    /// `RecordsTop` (#816)
    pub records_top: usize,
    /// `Upload` (#835): likewise a room's own from when it is made
    pub upload: bool,
}

impl LiveConfig {
    pub fn of(c: &ServerConfig) -> LiveConfig {
        let t = &c.timing;
        LiveConfig {
            name: c.name.clone(),
            motd: c.motd.clone(),
            max_sessions: c.max_sessions,
            max_clients: c.max_clients,
            max_per_addr: c.limits.max_per_addr,
            seat_ms: c.seat_ms,
            rejoin_ms: c.rejoin_ms,
            ready_delay_ms: t.ready_delay_ms,
            load_timeout_ms: t.load_timeout_ms,
            start_lead_ms: t.start_lead_ms,
            finish_timeout_ms: t.finish_timeout_ms,
            min_lap_ms: t.min_lap_ms,
            record: c.record,
            tape_rate: c.tape_rate,
            telemetry: c.telemetry,
            records_top: c.records_top,
            upload: c.upload,
        }
    }

    /// Put these into `c`; nothing else of it changes.
    pub fn apply(&self, c: &mut ServerConfig) {
        c.name.clone_from(&self.name);
        c.motd.clone_from(&self.motd);
        c.max_sessions = self.max_sessions;
        c.max_clients = self.max_clients;
        c.limits.max_per_addr = self.max_per_addr;
        c.seat_ms = self.seat_ms;
        c.rejoin_ms = self.rejoin_ms;
        let t = &mut c.timing;
        t.ready_delay_ms = self.ready_delay_ms;
        t.load_timeout_ms = self.load_timeout_ms;
        t.start_lead_ms = self.start_lead_ms;
        t.finish_timeout_ms = self.finish_timeout_ms;
        t.min_lap_ms = self.min_lap_ms;
        c.record = self.record;
        c.tape_rate = self.tape_rate;
        c.telemetry = self.telemetry;
        c.records_top = self.records_top;
        c.upload = self.upload;
    }
}

/// A reported finish may be this much older than the seat hold explains (`Timing::late_ms`).
const LATE_SLACK_MS: u64 = 5000;

/// A connection has this long to say `Hello`.
const HELLO_MS: u64 = 5000;
/// Datagrams handled in one `step` before the timers get their turn.
const STEP_DATAGRAMS: usize = 4096;
const LOG_LINES: usize = 1000;
/// #672: the default of `LogStats`, ms
pub const STATS_MS: u64 = 60_000;
/// #672: a pass of the server loop (datagrams in, timers, the log written) that takes this long is a warning
const SLOW_PASS_MS: u64 = 50;
/// #672: the slow-pass warning comes at most this often
const SLOW_WARN_MS: u64 = 10_000;
/// Log lines a running server keeps for the web interface (`ServerHandle::recent_log`).
const RECENT_LOG: usize = 500;
/// A recording's parts in flight on one connection at most (unacknowledged reliable messages of any kind, #412).
pub const TAPE_WINDOW: usize = 32;
/// #578: the weekly card (`DailySummary`) of a player outside a race is looked at this often and sent when it changed.
const CARD_MS: u64 = 5000;
/// #578: a table the weekly room's members look at goes again at most this often while results come in.
const TABLE_MS: u64 = 1000;

/// A finished recording for the race archive (#563).
#[derive(Debug, Clone)]
pub struct Finished {
    pub room: SessionId,
    /// the room's race number (`tape::Tape::race`)
    pub race: u32,
    /// what the owner called it (`/record NAME`), may be empty
    pub name: String,
    /// the encoded `tape::Tape`
    pub tape: Arc<[u8]>,
}

/// A recording on its way to a player.
struct Download {
    id: u32,
    data: Arc<[u8]>,
    /// what has been queued
    offset: usize,
    /// bytes it may send now (`ServerConfig::tape_rate`), and when that was worked out
    credit: f64,
    at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub ms: u64,
    /// detail only a verbose log shows
    pub verbose: bool,
    /// something the operator should see even in a quiet log: a flood, a ban file that cannot be written, a command
    pub warn: bool,
    /// a viewer of the web page may read it: the text holds no address (#567). Set only where the text cannot carry
    /// one; off by default, so a forgotten flag hides a line instead of leaking an address.
    pub viewer: bool,
    pub text: String,
}

/// What an operator can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admin {
    Kick(PlayerId),
    CloseSession(SessionId),
    /// also drops every connection from that address
    Ban(IpAddr),
    Unban(IpAddr),
    /// a chat line from the server to everybody
    Say(String),
    /// the message of the day from now on (empty = none); not written to the config file
    SetMotd(String),
    /// #578: the weekly challenge as it stands (`daily`)
    Daily,
    /// the times this week of the player holding this name no longer count (`daily strike NAME`)
    DailyStrike(String),
    /// that player's lap of this week, the one its ghost drives, into the race archive (`daily replay NAME`)
    DailyReplay(String),
    /// this week gets another track and car, before anybody drove it (`daily reroll`)
    DailyReroll,
    /// the track and car files of this player's game are the reference an official time needs (`daily pin ID`)
    DailyPin(PlayerId),
    /// #838: no files are pinned any more (`daily unpin`)
    DailyUnpin,
    /// the name is free again (`name release NAME`, also `daily release NAME`)
    DailyRelease(String),
    /// #865: the codes of the keys refused a name or that took over a lapsed one (`name codes`)
    NameCodes,
    /// #865: the name goes to the key of the code, with its history; the old key is revoked (`name move NAME CODE`)
    NameMove(String, String),
    /// #634: the web page's Server Settings, the keys a running server takes at once; not a typed command
    Configure(Box<LiveConfig>),
    /// #816: every record of the player holding this name is gone (`records strike NAME`)
    RecordsStrike(String),
}

/// The operator's commands as they are typed, for `Admin::parse`.
pub const ADMIN_COMMANDS: &str = "kick ID | close ID | ban IP | unban IP | say TEXT | motd [TEXT] | daily [strike NAME | replay NAME | reroll | pin ID | unpin | release NAME] | name codes | name move NAME CODE | name release NAME | records strike NAME";

impl Admin {
    /// One command line as the console and the web interface (#414) take it: `kick ID`, `close ID`, `ban IP`,
    /// `unban IP`, `say TEXT`, `motd [TEXT]` (no text = no message of the day).
    pub fn parse(line: &str) -> Result<Admin, String> {
        let line = line.trim();
        let (cmd, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match cmd {
            "kick" => rest.parse().map(Admin::Kick).map_err(|_| "kick needs a player id".into()),
            "close" => rest.parse().map(Admin::CloseSession).map_err(|_| "close needs a session id".into()),
            "ban" => rest.parse().map(Admin::Ban).map_err(|_| "ban needs an IP address".into()),
            "unban" => rest.parse().map(Admin::Unban).map_err(|_| "unban needs an IP address".into()),
            "say" => Ok(Admin::Say(rest.to_owned())),
            "motd" => Ok(Admin::SetMotd(rest.to_owned())),
            "daily" => {
                let (sub, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let name = || Some(clean(arg, NAME_CHARS)).filter(|n| !n.is_empty());
                match sub {
                    "" => Ok(Admin::Daily),
                    "strike" => name().map(Admin::DailyStrike).ok_or_else(|| "daily strike needs a player name".into()),
                    "replay" => name().map(Admin::DailyReplay).ok_or_else(|| "daily replay needs a player name".into()),
                    "reroll" if arg.trim().is_empty() => Ok(Admin::DailyReroll),
                    "pin" => arg.trim().parse().map(Admin::DailyPin).map_err(|_| "daily pin needs a player id".into()),
                    "unpin" if arg.trim().is_empty() => Ok(Admin::DailyUnpin),
                    "release" => name().map(Admin::DailyRelease).ok_or_else(|| "daily release needs a player name".into()),
                    _ => Err("daily takes nothing, strike NAME, replay NAME, reroll, pin ID, unpin or release NAME".into()),
                }
            }
            "name" => {
                let (sub, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                match sub {
                    "codes" if arg.trim().is_empty() => Ok(Admin::NameCodes),
                    "release" => Some(clean(arg, NAME_CHARS)).filter(|n| !n.is_empty()).map(Admin::DailyRelease).ok_or_else(|| "name release needs a player name".into()),
                    "move" => {
                        let (name, code) = arg.trim().rsplit_once(char::is_whitespace).ok_or("name move needs a player name and a code")?;
                        let name = clean(name, NAME_CHARS);
                        let code = daily_store::parse_code(code).ok_or_else(|| format!("\"{}\" is not a code (8 hex digits, as 3F9A-C21B)", clean(code, NAME_CHARS)))?;
                        if name.is_empty() {
                            return Err("name move needs a player name and a code".into());
                        }
                        Ok(Admin::NameMove(name, code))
                    }
                    _ => Err("name takes codes, move NAME CODE or release NAME".into()),
                }
            }
            "records" => match rest.split_once(char::is_whitespace) {
                Some(("strike", arg)) => Some(clean(arg, NAME_CHARS)).filter(|n| !n.is_empty()).map(Admin::RecordsStrike).ok_or_else(|| "records strike needs a player name".into()),
                _ => Err("records takes strike NAME".into()),
            },
            "" => Err("no command".into()),
            _ => Err(format!("unknown command \"{cmd}\"; commands: {ADMIN_COMMANDS}")),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub datagrams_in: u64,
    pub datagrams_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// datagrams that were not ours, malformed, or carried a wrong cookie
    pub bad_datagrams: u64,
    /// connection attempts turned away (protocol, full, banned, version, name)
    pub refused: u64,
    pub connects: u64,
    pub disconnects: u64,
    pub timeouts: u64,
    pub resends: u64,
    pub sessions_created: u64,
    pub races_started: u64,
    pub races_finished: u64,
    pub states_relayed: u64,
    /// datagrams and messages dropped by a rate limit
    pub limited: u64,
    /// connections closed for staying above their rate
    pub flooders: u64,
    /// connections that went on under a new cookie, mostly from a new address
    pub rebinds: u64,
    /// restarted games that took their held seat back (#554)
    pub rejoins: u64,
    /// status queries answered (#621)
    pub queries: u64,
}

/// One second of traffic: bytes and datagrams, in and out.
#[derive(Debug, Default, Clone, Copy)]
struct Second {
    sec: u64,
    bytes: [u64; 2],
    datagrams: [u64; 2],
}

/// #554: the seat of a racer whose connection is gone, held for a `Rejoin` (`Server::lose_conn`). The member stays in
/// its session, away; its car stays in the race.
#[derive(Debug)]
struct Parked {
    session: SessionId,
    name: String,
    /// where the game was: an owner's kick keeps that address out, as for a connected player
    addr: SocketAddr,
    since_ms: u64,
    heard_ms: u64,
    until_ms: u64,
}

/// Bytes and datagrams in and out per second, kept for the last few seconds.
#[derive(Debug, Default)]
struct Traffic {
    secs: [Second; 12],
}

/// What `Traffic::rates` gives: per second over the last ten, `[in, out]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Rates {
    bytes: [u32; 2],
    datagrams: [u32; 2],
}

impl Traffic {
    /// One datagram of `bytes`, coming in (`out` false) or going out.
    fn add(&mut self, now_ms: u64, out: bool, bytes: u64) {
        let sec = now_ms / 1000;
        let s = &mut self.secs[(sec % 12) as usize];
        if s.sec != sec {
            *s = Second { sec, ..Second::default() };
        }
        let i = usize::from(out);
        s.bytes[i] += bytes;
        s.datagrams[i] += 1;
    }

    /// Per second in and out, over the ten whole seconds before this one.
    fn rates(&self, now_ms: u64) -> Rates {
        let sec = now_ms / 1000;
        let mut sum = Second::default();
        for s in self.secs.iter().filter(|s| s.sec < sec && s.sec + 10 >= sec) {
            for i in 0..2 {
                sum.bytes[i] += s.bytes[i];
                sum.datagrams[i] += s.datagrams[i];
            }
        }
        Rates { bytes: sum.bytes.map(|b| (b / 10) as u32), datagrams: sum.datagrams.map(|d| (d / 10) as u32) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    pub id: PlayerId,
    pub name: String,
    pub addr: SocketAddr,
    pub ping_ms: u16,
    pub session: Option<SessionId>,
    /// since the last datagram
    pub idle_ms: u64,
    /// in a session and not heard from: the seat is held
    pub away: bool,
    pub connected_ms: u64,
    pub resends: u64,
    /// #838: this game's track and car files against the allowed installs and the weekly challenge's pin
    pub files: PlayerFiles,
}

/// #838: what a player's game has of the allowed (#864) or pinned files, for the web page's Files column and its Pin button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayerFiles {
    /// the server has no weekly challenge, or the seat is held and the game is away: nothing to say
    #[default]
    Unknown,
    /// the game reported no files (an old game): it cannot be pinned
    NoReport,
    /// every file is an allowed install's or the pinned one
    Same,
    /// this many tracks and cars are neither an allowed install's nor pinned (under a pin: different or missing)
    Differs { tracks: u8, cars: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    pub id: PlayerId,
    pub name: String,
    pub car: u8,
    pub ready: bool,
    pub ping_ms: u16,
    /// on the grid of the running race
    pub slot: Option<u8>,
    pub loaded: bool,
    /// lap and keys of the car's newest state
    pub lap: u8,
    pub keys: u16,
    pub laps_done: u8,
    pub best_lap_ms: u32,
    pub finished_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub name: String,
    pub locked: bool,
    pub track: u8,
    pub laps: u8,
    pub min_players: u8,
    pub owner: PlayerId,
    pub phase: Phase,
    pub start_at: Option<u64>,
    /// server time of GO, in a race
    pub go_ms: Option<u64>,
    pub races: u32,
    pub members: Vec<MemberInfo>,
    /// the next races are recorded (#412)
    pub record: bool,
}

/// Everything the server knows, at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub now_ms: u64,
    pub name: String,
    pub version: String,
    pub players: Vec<PlayerInfo>,
    pub sessions: Vec<SessionInfo>,
    pub banned: Vec<IpAddr>,
    pub counters: Counters,
    /// bytes per second over the last ten seconds
    pub rate_in: u32,
    pub rate_out: u32,
    /// datagrams per second over the last ten seconds
    pub pkts_in: u32,
    pub pkts_out: u32,
    /// the message of the day as it is now (`Admin::SetMotd` changes it)
    pub motd: String,
    pub max_clients: usize,
    pub max_sessions: usize,
    /// the weekly challenge (#578), once this week is rolled
    pub daily: Option<DailyInfo>,
    /// `RecordsTop` (#816) as it is now
    pub records_top: usize,
}

/// A run on the weekly room's track, for the status page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyDriver {
    pub seat: u8,
    pub name: String,
    /// laps driven, of the run's laps (the out lap and its attempts)
    pub laps_done: u8,
    pub laps: u8,
    pub best_ms: Option<u32>,
}

/// The weekly challenge as the public status shows it (#578): blind Sunday hides what it hides from anybody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyInfo {
    /// `2026-W47`
    pub week: String,
    pub track: u8,
    pub car: u8,
    /// #638, #733: every run's weather this week
    pub weather: crate::weather::Weather,
    pub per_day: u32,
    pub ends_in_ms: u64,
    pub blind: bool,
    pub members: usize,
    pub max_members: usize,
    pub queued: usize,
    pub on_track: Vec<DailyDriver>,
    /// page 0 of THIS WEEK and TODAY, and how many drivers each has
    pub week_top: Vec<TableRow>,
    pub week_drivers: u32,
    pub today_top: Vec<TableRow>,
    pub today_drivers: u32,
    /// players the server knows
    pub players: usize,
    /// #838: whose game the pinned files came from and when (ms since 1970), `None` while nothing is pinned
    pub pinned: Option<(String, u64)>,
}

impl Snapshot {
    pub fn session(&self, id: SessionId) -> Option<&SessionInfo> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn player_named(&self, name: &str) -> Option<&PlayerInfo> {
        self.players.iter().find(|p| p.name == name)
    }
}

impl fmt::Display for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = &self.counters;
        writeln!(f, "{} ({}), up {} s: {} players, {} sessions", self.name, self.version, self.now_ms / 1000, self.players.len(), self.sessions.len())?;
        for s in &self.sessions {
            writeln!(f, "  session {} \"{}\"{}: track {}, {} laps, {:?}, {} races", s.id, s.name, if s.locked { " (password)" } else { "" }, s.track, s.laps, s.phase, s.races)?;
            for m in &s.members {
                let place = match (m.slot, m.finished_ms) {
                    (Some(slot), Some(ms)) => format!("slot {slot}, finished in {ms} ms"),
                    (Some(slot), None) => format!("slot {slot}, lap {} key {}", m.lap, m.keys),
                    (None, _) if s.phase.in_race() => "waiting".into(),
                    (None, _) => (if m.ready { "ready" } else { "not ready" }).into(),
                };
                let addr = self.players.iter().find(|p| p.id == m.id).map(|p| p.addr.to_string()).unwrap_or_default();
                let away = if self.players.iter().any(|p| p.id == m.id && p.away) { " (away)" } else { "" };
                writeln!(f, "    {:>5} {:<15} car {:>2} {:>4} ms  {place}{}{away}  {addr}", m.id, m.name, m.car, m.ping_ms, if m.id == s.owner { " (owner)" } else { "" })?;
            }
        }
        for p in self.players.iter().filter(|p| p.session.is_none()) {
            writeln!(f, "  {:>5} {:<15} {} {} ms, in no session", p.id, p.name, p.addr, p.ping_ms)?;
        }
        // #817: the weekly room is no entry of `sessions`, so its players are in neither list above
        for p in self.players.iter().filter(|p| p.session.is_some_and(|id| self.session(id).is_none())) {
            let room = if p.session == Some(DAILY_ID) { "the weekly room".to_owned() } else { format!("room {}", p.session.unwrap_or_default()) };
            writeln!(f, "  {:>5} {:<15} {} {} ms, in {room}{}", p.id, p.name, p.addr, p.ping_ms, if p.away { " (away)" } else { "" })?;
        }
        if !self.banned.is_empty() {
            writeln!(f, "  banned: {}", self.banned.iter().map(IpAddr::to_string).collect::<Vec<_>>().join(", "))?;
        }
        writeln!(f, "  in {} datagrams / {} KB, out {} / {} KB, {} bad, {} resends", c.datagrams_in, c.bytes_in / 1024, c.datagrams_out, c.bytes_out / 1024, c.bad_datagrams, c.resends)?;
        writeln!(f, "  now in {:.1} KB/s, out {:.1} KB/s; {} over a rate limit, {} closed for it, {} re-binds, {} rejoins, {} status queries", f64::from(self.rate_in) / 1024.0, f64::from(self.rate_out) / 1024.0, c.limited, c.flooders, c.rebinds, c.rejoins, c.queries)?;
        write!(f, "  {} connects, {} refused, {} timeouts, {} races started, {} finished, {} states relayed", c.connects, c.refused, c.timeouts, c.races_started, c.races_finished, c.states_relayed)
    }
}

/// #865: a time span for the operator, `45 s`, `12 min`, `3 h`, `2 d`.
fn ago(ms: u64) -> String {
    match ms / 1000 {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

/// #672: how a link was doing when its player left, for the log: the last ping, the datagrams it had to send again, and
/// how long it was connected.
fn link_summary(c: &Conn, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(c.since_ms) / 1000;
    let time = if s < 120 { format!("{s} s") } else { format!("{} min", s / 60) };
    format!("ping {} ms, {} resends, {time}", c.ping, c.ep.stats.resends)
}

/// #672: how long the passes of the server loop took in one `LogStats` interval: the loop's own health.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    pub passes: u64,
    pub total_us: u64,
    pub max_us: u64,
    /// steps that took `STEP_DATAGRAMS` datagrams (`Server::take_capped`)
    pub capped: u64,
}

impl Load {
    pub fn add(&mut self, took: Duration) {
        let us = took.as_micros() as u64;
        self.passes += 1;
        self.total_us += us;
        self.max_us = self.max_us.max(us);
    }
}

/// #672: the counters the `stats` line reports as changes since the line before.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub connects: u64,
    pub timeouts: u64,
    pub resends: u64,
    pub limited: u64,
    pub flooders: u64,
    pub bad: u64,
    pub refused: u64,
}

impl Totals {
    pub fn of(s: &Snapshot) -> Totals {
        let c = &s.counters;
        // a snapshot's `Counters::resends` has the live connections' too (`Server::snapshot`)
        Totals { connects: c.connects, timeouts: c.timeouts, resends: c.resends, limited: c.limited, flooders: c.flooders, bad: c.bad_datagrams, refused: c.refused }
    }
}

/// #672: the `stats` log line of a stress test or a live server: who is on, the traffic now, what changed since the
/// last line (`since`), and the loop's health. `None` when nobody is on and nothing changed (an idle server stays
/// quiet). The second value is the new `since`.
pub fn stats_text(s: &Snapshot, since: &Totals, load: &Load) -> Option<(String, Totals)> {
    let now = Totals::of(s);
    if s.players.is_empty() && now == *since {
        return None;
    }
    let d = |a: u64, b: u64| a.saturating_sub(b);
    let racing = s.sessions.iter().filter(|x| x.phase.in_race()).count();
    let kb = |b: u32| f64::from(b) / 1024.0;
    let ms = |us: u64| us as f64 / 1000.0;
    let avg = load.total_us.checked_div(load.passes).unwrap_or(0);
    let text = format!(
        "stats players {}/{} sessions {} racing {} | in {:.1} KB/s {} pkt/s out {:.1} KB/s {} pkt/s | +{} connects +{} timeouts +{} resends +{} limited +{} flooders +{} bad +{} refused | loop max {:.1} ms avg {:.2} ms capped {}",
        s.players.len(),
        s.max_clients,
        s.sessions.len(),
        racing,
        kb(s.rate_in),
        s.pkts_in,
        kb(s.rate_out),
        s.pkts_out,
        d(now.connects, since.connects),
        d(now.timeouts, since.timeouts),
        d(now.resends, since.resends),
        d(now.limited, since.limited),
        d(now.flooders, since.flooders),
        d(now.bad, since.bad),
        d(now.refused, since.refused),
        ms(load.max_us),
        ms(avg),
        load.capped,
    );
    Some((text, now))
}

struct Conn {
    ep: Endpoint,
    since_ms: u64,
    /// set by `Hello`
    player: Option<PlayerId>,
    name: String,
    colour: [u8; 3],
    horn: String,
    /// #835: the player's team, gearbox, controller and paint (`ClientMsg::Profile`), none until the game says
    profile: Option<Profile>,
    session: Option<SessionId>,
    ping: u16,
    fp: Fingerprint,
    /// in a session and silent for `away_ms`
    away: bool,
    /// the cookie before the last Rebind: the game may not have seen the new one yet
    prev_cookie: Option<u64>,
    /// its datagrams, and since when (and last when) they came faster than allowed
    bucket: Bucket,
    over_since: Option<u64>,
    over_last_ms: u64,
    msgs: Bucket,
    chat: Bucket,
    joins: Bucket,
    lists: Bucket,
    /// the recording it asked for (#412)
    tape: Option<Download>,
    /// #578: who the player is in the weekly challenge (its `Hello` key, hashed while the server has one)
    key: Option<KeyHash>,
    /// the weekly table it looked at last (sent again while results come in, in the room)
    view: (TableKind, u16),
    /// the weekly card it was sent last, its countdown left out (`CARD_MS`)
    card: Option<DailyCard>,
}

impl Conn {
    fn new(salt: u64, cookie: u64, now_ms: u64, lim: &Limits) -> Conn {
        Conn {
            ep: Endpoint::new(salt, cookie, now_ms),
            since_ms: now_ms,
            player: None,
            name: String::new(),
            colour: [0; 3],
            horn: String::new(),
            profile: None,
            session: None,
            ping: 0,
            fp: Fingerprint::default(),
            away: false,
            prev_cookie: None,
            bucket: Bucket::full(lim.conn, now_ms),
            over_since: None,
            over_last_ms: 0,
            msgs: Bucket::full(lim.msgs, now_ms),
            chat: Bucket::full(lim.chat, now_ms),
            joins: Bucket::full(lim.joins, now_ms),
            lists: Bucket::full(lim.lists, now_ms),
            tape: None,
            key: None,
            view: (TableKind::Week, 0),
            card: None,
        }
    }

    /// Held, not served: in a session and not heard from.
    fn held(&self) -> bool {
        self.away && self.session.is_some()
    }
}

pub struct Server {
    link: Box<dyn Link>,
    cfg: ServerConfig,
    cookies: Cookies,
    rng: Rng,
    conns: HashMap<SocketAddr, Conn>,
    by_player: HashMap<PlayerId, SocketAddr>,
    sessions: BTreeMap<SessionId, Session>,
    next_player: PlayerId,
    next_session: SessionId,
    banned: HashSet<IpAddr>,
    /// the addresses a session's owner kicked: they stay out of it
    kicked: HashMap<SessionId, HashSet<IpAddr>>,
    addr_limits: AddrLimits,
    /// #621: the status queries answered, by address and in all
    query_limits: AddrLimits,
    query_all: Option<Bucket>,
    traffic: Traffic,
    counters: Counters,
    log: VecDeque<LogLine>,
    /// recordings for the race archive, until `drain_tapes`
    finished: Vec<Finished>,
    next_relay_ms: u64,
    /// races started and ended, summed over the sessions that exist (what `counters` has seen of them)
    session_races: (u64, u64),
    /// a datagram `wait` took off the socket for the next `step`
    held: Option<(SocketAddr, Vec<u8>)>,
    /// #672: steps that took `STEP_DATAGRAMS` datagrams and may have left more on the socket, until `take_capped`
    capped: u64,
    /// connections whose send queue overflowed: dropped at the end of the step
    dead: Vec<SocketAddr>,
    /// seats held without a connection (#554), by player
    parked: HashMap<PlayerId, Parked>,
    /// seat tokens issued (`Cookies::token`)
    tokens: u64,
    /// the weekly challenge (#578), when the server has one (`Daily On`)
    daily: Option<Daily>,
    /// #865: the keys and name claims with `ReserveNames On` and `Daily Off` (the weekly holds them while it is on),
    /// and `players.txt` when it changed, until `drain_daily`
    names: Option<Register>,
    names_writes: Vec<DailyWrite>,
    /// UTC, ms since 1970, as `set_unix_ms` last said (0 = not yet): the weekly challenge's clock
    unix_ms: u64,
    /// #816: the best official times, shared with the web interface (`Records On`), and the file's changes until
    /// `drain_records`
    records: Option<Arc<RwLock<Board>>>,
    record_jobs: Vec<RecordJob>,
    /// #835: `drain_uploads`
    upload_jobs: Vec<UploadJob>,
    /// the weekly cards are looked at again at this server time (`CARD_MS`)
    card_at_ms: u64,
    /// the weekly room's tables have changed and go again at `table_at_ms` (`TABLE_MS`)
    tables_due: bool,
    table_at_ms: u64,
    /// the UTC day the weekly room last saw: a new one changes TODAY and everybody's attempts
    daily_day: Option<Day>,
}

impl Server {
    pub fn new(link: Box<dyn Link>, mut cfg: ServerConfig) -> Server {
        let rng = cfg.seed.map_or_else(Rng::from_os, Rng::new);
        // a held player may report a finish that much later
        cfg.timing.late_ms = cfg.timing.late_ms.max(cfg.seat_ms + LATE_SLACK_MS);
        let banned = std::mem::take(&mut cfg.bans).into_iter().map(addr_key).collect();
        let names = (cfg.reserve_names && !cfg.daily.on).then(|| Register::take(&mut cfg.daily_files));
        let mut daily = cfg.daily.on.then(|| Daily::new(cfg.daily.clone(), std::mem::take(&mut cfg.daily_files), cfg.timing));
        if let Some(d) = daily.as_mut() {
            d.set_telemetry(cfg.telemetry);
        }
        let records = cfg.records.then(|| Arc::new(RwLock::new(std::mem::take(&mut cfg.records_board))));
        Server {
            link,
            cfg,
            cookies: Cookies::default(),
            rng,
            conns: HashMap::new(),
            by_player: HashMap::new(),
            sessions: BTreeMap::new(),
            next_player: 1,
            next_session: 1,
            banned,
            kicked: HashMap::new(),
            addr_limits: AddrLimits::default(),
            query_limits: AddrLimits::default(),
            query_all: None,
            traffic: Traffic::default(),
            counters: Counters::default(),
            log: VecDeque::new(),
            finished: Vec::new(),
            next_relay_ms: 0,
            session_races: (0, 0),
            held: None,
            capped: 0,
            dead: Vec::new(),
            parked: HashMap::new(),
            tokens: 0,
            daily,
            names,
            names_writes: Vec::new(),
            unix_ms: 0,
            card_at_ms: 0,
            tables_due: false,
            table_at_ms: 0,
            daily_day: None,
            records,
            record_jobs: Vec::new(),
            upload_jobs: Vec::new(),
        }
    }

    /// #816, #864: a time with `fp` on `track` and `car` is official: the default tuning and an allowed install's files, or
    /// the weekly challenge's pinned ones (`Reference::official`; without Daily nothing can be pinned).
    fn official(&self, fp: &Fingerprint, track: u8, car: u8) -> bool {
        match self.daily.as_ref() {
            Some(d) => d.official(fp, track, car),
            None => crate::daily::store::Reference::default().official(fp, track, car),
        }
    }

    /// A server on a UDP socket at `addr`.
    pub fn bind(addr: SocketAddr, cfg: ServerConfig) -> io::Result<Server> {
        Ok(Server::new(Box::new(UdpLink::bind(addr)?), cfg))
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.link.local_addr()
    }

    /// How long `wait` may sleep after a step at `now_ms`: to the next relay while a race runs, a short while
    /// with players connected (their resend and room timers), long when empty.
    pub fn idle_wait_ms(&self, now_ms: u64) -> u64 {
        let runs = self.daily.as_ref().is_some_and(|d| d.room().runs().any(|(_, r)| r.started()));
        if runs || self.sessions.values().any(Session::relaying) {
            self.next_relay_ms.saturating_sub(now_ms).clamp(1, 20)
        } else if self.conns.is_empty() {
            250
        } else {
            20
        }
    }

    /// Sleep until a datagram comes or `wait_ms` pass. Take the time for `step` after this, not before: the
    /// server's clock in a `Pong` has to be the moment the ping was read.
    pub fn wait(&mut self, wait_ms: u64) {
        if self.held.is_none() {
            let mut buf = [0u8; RECV_BUF];
            self.held = self.link.recv(0, &mut buf, wait_ms.max(1)).map(|g| (g.from, buf[..g.len].to_vec()));
        }
    }

    /// Handle every datagram that has arrived, run the timers, send what is due.
    pub fn step(&mut self, now_ms: u64) {
        let mut buf = [0u8; RECV_BUF];
        if let Some((from, data)) = self.held.take() {
            self.on_datagram(now_ms, from, &data);
        }
        let mut taken = 0;
        while taken < STEP_DATAGRAMS {
            let Some(got) = self.link.recv(now_ms, &mut buf, 0) else { break };
            self.on_datagram(now_ms, got.from, &buf[..got.len]);
            taken += 1;
        }
        if taken == STEP_DATAGRAMS {
            self.capped += 1;
        }
        self.timers(now_ms);
        self.flush(now_ms);
    }

    /// #672: how many steps since the last call took the most datagrams a step takes (`STEP_DATAGRAMS`): the server
    /// was not keeping up with what arrived.
    pub fn take_capped(&mut self) -> u64 {
        std::mem::take(&mut self.capped)
    }

    /// UTC now, ms since 1970 (#578): the weekly challenge's week and day follow it. `spawn` gives it on every pass,
    /// a test its virtual time. It never goes back: a smaller time than the last is ignored.
    pub fn set_unix_ms(&mut self, unix_ms: u64) {
        self.unix_ms = self.unix_ms.max(unix_ms);
    }

    /// The weekly challenge's files that changed since the last call (#578), for its folder (`DailyCfg::dir`): text files
    /// and best-lap tapes; #865: `players.txt` of `ReserveNames` with the weekly off. The caller writes them (`daily::store::Job::run`), away from the relay.
    pub fn drain_daily(&mut self) -> Vec<DailyJob> {
        let mut jobs: Vec<DailyJob> = self.names_writes.drain(..).map(DailyJob::File).collect();
        if let Some(d) = self.daily.as_mut() {
            jobs.extend(d.drain_writes().into_iter().map(DailyJob::File));
            jobs.extend(d.drain_tapes().into_iter().map(DailyJob::Tape));
        }
        jobs
    }

    /// #784: the lines the weekly challenge's feed has to append since the last call (`DailyCfg::feed`), whole JSON lines.
    pub fn drain_feed(&mut self) -> Vec<String> {
        self.daily.as_mut().map(Daily::drain_feed).unwrap_or_default()
    }

    pub fn drain_log(&mut self) -> Vec<LogLine> {
        self.log.drain(..).collect()
    }

    /// The recordings finished since the last call, for the race archive (`ServerConfig::record_dir`, #563); kept
    /// only while there is an archive. The caller writes them (`archive::keep`), away from the relay.
    pub fn drain_tapes(&mut self) -> Vec<Finished> {
        std::mem::take(&mut self.finished)
    }

    /// Tell everybody the server is closing.
    pub fn shutdown(&mut self, now_ms: u64) {
        for addr in self.conns.keys().copied().collect::<Vec<_>>() {
            self.drop_conn(now_ms, addr, Reason::ServerClosed, true);
        }
        self.say_all(now_ms, false, "server closed".into());
    }

    /// #838: `fp` against the allowed installs (#864) and the weekly challenge's pin.
    fn files_of(&self, fp: &Fingerprint) -> PlayerFiles {
        let Some(d) = self.daily.as_ref() else { return PlayerFiles::Unknown };
        if !fp.reported() {
            return PlayerFiles::NoReport;
        }
        match d.reference().differing(fp) {
            (0, 0) => PlayerFiles::Same,
            (tracks, cars) => PlayerFiles::Differs { tracks: tracks as u8, cars: cars as u8 },
        }
    }

    pub fn snapshot(&self, now_ms: u64) -> Snapshot {
        let mut players: Vec<PlayerInfo> = self
            .conns
            .iter()
            .filter_map(|(addr, c)| {
                Some(PlayerInfo { id: c.player?, name: c.name.clone(), addr: *addr, ping_ms: c.ping, session: c.session, idle_ms: now_ms.saturating_sub(c.ep.last_heard_ms), away: c.held(), connected_ms: now_ms.saturating_sub(c.since_ms), resends: c.ep.stats.resends, files: self.files_of(&c.fp) })
            })
            .collect();
        // seats held for a rejoin (#554): where the game was, away
        players.extend(self.parked.iter().map(|(&id, k)| PlayerInfo { id, name: k.name.clone(), addr: k.addr, ping_ms: 0, session: Some(k.session), idle_ms: now_ms.saturating_sub(k.heard_ms), away: true, connected_ms: now_ms.saturating_sub(k.since_ms), resends: 0, files: PlayerFiles::Unknown }));
        players.sort_by_key(|p| p.id);
        let sessions = self
            .sessions
            .values()
            .map(|s| SessionInfo {
                id: s.id,
                name: s.name.clone(),
                locked: !s.password.is_empty(),
                track: s.track,
                laps: s.laps,
                min_players: s.min_players,
                owner: s.owner,
                phase: s.phase,
                start_at: s.start_at,
                go_ms: s.relaying().then_some(s.go_ms),
                races: s.ended,
                record: s.record.is_some(),
                members: s
                    .members
                    .iter()
                    .map(|m| {
                        let r = m.slot.and_then(|slot| s.racers.get(usize::from(slot)));
                        MemberInfo {
                            id: m.id,
                            name: m.name.clone(),
                            car: m.car,
                            ready: m.ready,
                            ping_ms: m.ping,
                            slot: m.slot,
                            loaded: r.is_some_and(|r| r.loaded),
                            lap: r.map_or(0, |r| r.lap),
                            keys: r.map_or(0, |r| r.keys),
                            laps_done: r.map_or(0, |r| r.laps),
                            best_lap_ms: r.map_or(0, |r| r.best_lap_ms),
                            finished_ms: r.and_then(|r| r.finished_ms),
                        }
                    })
                    .collect(),
            })
            .collect();
        let mut banned: Vec<IpAddr> = self.banned.iter().copied().collect();
        banned.sort();
        let mut counters = self.counters;
        counters.resends += self.conns.values().map(|c| c.ep.stats.resends).sum::<u64>();
        let r = self.traffic.rates(now_ms);
        Snapshot {
            now_ms,
            name: self.cfg.name.clone(),
            version: self.cfg.version.clone(),
            players,
            sessions,
            banned,
            counters,
            rate_in: r.bytes[0],
            rate_out: r.bytes[1],
            pkts_in: r.datagrams[0],
            pkts_out: r.datagrams[1],
            motd: self.cfg.motd.clone(),
            max_clients: self.cfg.max_clients,
            max_sessions: self.cfg.max_sessions,
            daily: self.daily_info(),
            records_top: self.cfg.records_top,
        }
    }

    /// The weekly challenge for the status page (#578), once this week is rolled.
    fn daily_info(&self) -> Option<DailyInfo> {
        let (d, unix) = (self.daily.as_ref()?, self.unix_ms);
        let s = d.summary(&KeyHash([0; 16]), unix)?;
        let (week, today) = (d.page(TableKind::Week, 0, See::Public, unix), d.page(TableKind::Today, 0, See::Public, unix));
        let on_track = d.seats().into_iter().enumerate().filter(|(_, r)| r.player != 0).map(|(i, r)| DailyDriver { seat: i as u8, name: r.name, laps_done: r.laps_done, laps: r.laps, best_ms: r.best_ms }).collect();
        Some(DailyInfo {
            week: s.week.to_string(),
            track: s.track,
            car: s.car,
            weather: s.weather,
            per_day: s.per_day,
            ends_in_ms: s.ends_in_ms,
            blind: s.blind,
            members: d.room().members().len(),
            max_members: d.cfg().max,
            queued: d.room().queue().len(),
            on_track,
            week_top: week.rows,
            week_drivers: week.total,
            today_top: today.rows,
            today_drivers: today.total,
            players: d.players().len(),
            pinned: d.reference().pinned.clone(),
        })
    }

    /// An operator's command; the answer is a line for the operator.
    pub fn admin(&mut self, now_ms: u64, cmd: Admin) -> Result<String, String> {
        // what the answer says, and whether a viewer may read it in the log: not when it holds an address or the operator's own words
        let viewer = matches!(cmd, Admin::Kick(_) | Admin::CloseSession(_) | Admin::Daily | Admin::DailyStrike(_) | Admin::DailyReplay(_) | Admin::DailyReroll | Admin::DailyPin(_) | Admin::DailyUnpin | Admin::DailyRelease(_) | Admin::RecordsStrike(_));
        let done = match cmd {
            Admin::Daily | Admin::DailyStrike(_) | Admin::DailyReplay(_) | Admin::DailyReroll | Admin::DailyPin(_) | Admin::DailyUnpin | Admin::DailyRelease(_) => self.admin_daily(now_ms, cmd)?,
            Admin::NameCodes => self.name_codes()?,
            Admin::NameMove(name, code) => self.name_move(now_ms, &name, &code)?,
            Admin::RecordsStrike(name) => {
                let board = self.records.clone().ok_or("the records are off (Records)")?;
                let gone = board.write().unwrap_or_else(|e| e.into_inner()).strike(&name);
                if gone.is_empty() {
                    return Err(format!("no records of {name}"));
                }
                let n = gone.len();
                self.record_jobs.push(RecordJob::Strike(gone));
                format!("records of {name} struck ({n} player{})", if n == 1 { "" } else { "s" })
            }
            Admin::CloseSession(DAILY_ID) if self.daily.is_some() => return Err("the weekly room cannot be closed (its players can be kicked)".into()),
            Admin::Kick(player) => {
                if let Some(k) = self.parked.remove(&player) {
                    // a seat held for a rejoin (#554) is given up
                    self.leave_session(now_ms, k.session, player);
                    format!("kicked {} ({player}), whose seat was held", k.name)
                } else {
                    let addr = *self.by_player.get(&player).ok_or(format!("no player {player}"))?;
                    let name = self.conns.get(&addr).map(|c| c.name.clone()).unwrap_or_default();
                    self.drop_conn(now_ms, addr, Reason::Kicked, true);
                    format!("kicked {name} ({player})")
                }
            }
            Admin::CloseSession(id) => {
                let mut s = self.sessions.remove(&id).ok_or(format!("no session {id}"))?;
                self.forget_races(&s);
                self.kicked.remove(&id);
                let mut out = Out::new();
                s.close(Reason::SessionClosed, &mut out);
                for c in self.conns.values_mut().filter(|c| c.session == Some(id)) {
                    c.session = None;
                }
                self.parked.retain(|_, k| k.session != id);
                self.deliver(out);
                format!("closed session {id} \"{}\"", s.name)
            }
            Admin::Ban(ip) => {
                let ip = addr_key(ip);
                self.banned.insert(ip);
                let hit: Vec<SocketAddr> = self.conns.keys().filter(|a| addr_key(a.ip()) == ip).copied().collect();
                for addr in &hit {
                    self.drop_conn(now_ms, *addr, Reason::Banned, true);
                }
                // a seat held for a game at that address is given up (#554)
                let held: Vec<PlayerId> = self.parked.iter().filter(|(_, k)| addr_key(k.addr.ip()) == ip).map(|(&p, _)| p).collect();
                for p in held {
                    if let Some(k) = self.parked.remove(&p) {
                        self.leave_session(now_ms, k.session, p);
                    }
                }
                let saved = self.save_bans(now_ms).map(|why| format!("; WARNING: {why}")).unwrap_or_default();
                format!("banned {ip} ({} connections dropped){saved}", hit.len())
            }
            Admin::Unban(ip) => {
                let ip = addr_key(ip);
                if !self.banned.remove(&ip) {
                    return Err(format!("{ip} is not banned"));
                }
                let saved = self.save_bans(now_ms).map(|why| format!("; WARNING: {why}")).unwrap_or_default();
                format!("unbanned {ip}{saved}")
            }
            Admin::Say(text) => {
                let text = clean(&text, CHAT_CHARS);
                if text.is_empty() {
                    return Err("nothing to say".into());
                }
                let to: Vec<PlayerId> = self.by_player.keys().copied().collect();
                self.deliver(to.into_iter().map(|p| (p, ServerMsg::Chat { from: None, text: text.clone() })).collect());
                format!("said to {} players: {text}", self.by_player.len())
            }
            Admin::Configure(live) => {
                live.apply(&mut self.cfg);
                if let Some(d) = self.daily.as_mut() {
                    d.set_telemetry(self.cfg.telemetry);
                }
                format!("settings changed: \"{}\", up to {} rooms and {} players", self.cfg.name, self.cfg.max_sessions, self.cfg.max_clients)
            }
            Admin::SetMotd(text) => {
                self.cfg.motd = clean(&text, CHAT_CHARS);
                if self.cfg.motd.is_empty() {
                    "no message of the day".into()
                } else {
                    format!("message of the day: {}", self.cfg.motd)
                }
            }
        };
        self.line(now_ms, false, true, viewer, format!("admin: {done}"));
        self.flush(now_ms);
        Ok(done)
    }

    /// #865: `name codes`: the codes kept, newest first, with how long ago and why; no addresses (#567).
    fn name_codes(&self) -> Result<String, String> {
        let r = self.register().ok_or("this server keeps no player names (ReserveNames Off, Daily Off)")?;
        let lines: Vec<String> = r
            .codes()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|c| {
                let why = match c.kind {
                    daily_store::CodeKind::Refused => "refused",
                    daily_store::CodeKind::TookOver { .. } => "took over a lapsed claim",
                };
                format!("\n  {}  {}  {why}, {} ago", c.name, c.code(), ago(self.unix_ms.saturating_sub(c.at_ms)))
            })
            .collect();
        if lines.is_empty() {
            return Ok("no codes: no player key was refused a name since the server started".into());
        }
        Ok(format!("name codes, newest first (`name move NAME CODE`):{}", lines.concat()))
    }

    /// #865: `name move NAME CODE` (`Register::move_name`): the files are written, and the connections of both keys end,
    /// so the old key is out at once and the new one comes back as the name's player.
    fn name_move(&mut self, now_ms: u64, name: &str, code: &str) -> Result<String, String> {
        let today = Day::from_unix_ms(self.unix_ms);
        let moved = match self.daily.as_mut() {
            Some(d) => {
                let m = d.register_mut().move_name(name, code, today)?;
                d.save_register();
                m
            }
            None => {
                let r = self.names.as_mut().ok_or("this server keeps no player names (ReserveNames Off, Daily Off)")?;
                let m = r.move_name(name, code, today)?;
                let (p, a) = (r.write(), r.write_aliases());
                self.queue_names(p);
                self.queue_names(a);
                m
            }
        };
        let gone: Vec<SocketAddr> = self.conns.iter().filter(|(_, c)| c.key.is_some_and(|k| k == moved.old || k == moved.new)).map(|(a, _)| *a).collect();
        for addr in gone {
            self.drop_conn(now_ms, addr, Reason::Kicked, true);
        }
        Ok(moved.line)
    }

    /// #578: the weekly challenge's commands.
    fn admin_daily(&mut self, now_ms: u64, cmd: Admin) -> Result<String, String> {
        let unix = self.unix_ms;
        // a fingerprint and a name to pin: a player who is connected
        let pin = match &cmd {
            Admin::DailyPin(id) => Some(self.by_player.get(id).and_then(|a| self.conns.get(a)).map(|c| (c.fp, c.name.clone())).ok_or(format!("no player {id}"))?),
            _ => None,
        };
        // #865: names are kept with the weekly off too (`ReserveNames On`)
        if let (Admin::DailyRelease(name), None, Some(r)) = (&cmd, &self.daily, self.names.as_mut()) {
            if !r.players.release(name, Day::from_unix_ms(unix)) {
                return Err(format!("nobody holds the name \"{name}\""));
            }
            let w = r.write();
            self.queue_names(w);
            return Ok(format!("the name \"{name}\" is free"));
        }
        // with ReserveNames the name is free in every room, not only in the weekly one
        let scope = if self.cfg.reserve_names { "" } else { " in the weekly challenge" };
        let d = self.daily.as_mut().ok_or("this server has no weekly challenge (Daily Off)")?;
        let done = match cmd {
            Admin::Daily => return Ok(d.status(unix)),
            Admin::DailyReplay(name) => {
                // into the race archive, which the web interface lists and the game's Ghost list reads (#563)
                let r = d.replay(&name, unix)?;
                if self.cfg.record_dir.is_none() {
                    return Ok(format!("{}; this server has no race archive (RecordDir) to put it in", r.line));
                }
                let line = format!("{}; put into the race archive as {}", r.line, r.archive_name);
                self.finished.push(Finished { room: DAILY_ID, race: r.ms, name: r.archive_name, tape: r.tape });
                return Ok(line);
            }
            Admin::DailyStrike(name) => d.strike(&name, unix)?,
            Admin::DailyReroll => d.reroll(unix)?,
            Admin::DailyPin(id) => {
                let (fp, name) = pin.unwrap_or_default();
                if !d.pin(&fp, &name, unix) {
                    return Err(format!("{name} ({id})'s game reported no files to pin"));
                }
                format!("the weekly challenge's track and car files are pinned from {name}'s game ({id}): files other than these and the allowed installs' make a time unofficial")
            }
            Admin::DailyUnpin => {
                if !d.unpin() {
                    return Err("no files are pinned".into());
                }
                "the pinned track and car files are gone: only the allowed installs' files are official".to_owned()
            }
            Admin::DailyRelease(name) => {
                if !d.release(&name, unix) {
                    return Err(format!("nobody holds the name \"{name}\"{scope}"));
                }
                format!("the name \"{name}\" is free{scope}")
            }
            _ => return Err("not a weekly challenge command".into()),
        };
        // what the players see of it changed: their cards and tables at once
        (self.card_at_ms, self.tables_due, self.table_at_ms) = (0, true, 0);
        self.daily_timers(now_ms);
        Ok(done)
    }

    fn say(&mut self, ms: u64, verbose: bool, text: String) {
        self.line(ms, verbose, false, false, text);
    }

    /// A `say` the web page's viewers may read too (#567): the caller vouches that the text holds no address.
    fn say_all(&mut self, ms: u64, verbose: bool, text: String) {
        self.line(ms, verbose, false, true, text);
    }

    /// A log line a quiet log shows too.
    fn warn(&mut self, ms: u64, text: String) {
        self.line(ms, false, true, false, text);
    }

    fn line(&mut self, ms: u64, verbose: bool, warn: bool, viewer: bool, text: String) {
        if self.log.len() == LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(LogLine { ms, verbose, warn, viewer, text });
    }

    /// Write the ban list to its file, if there is one. The answer is what went wrong, for the operator.
    fn save_bans(&mut self, now_ms: u64) -> Option<String> {
        let path = self.cfg.ban_file.clone()?;
        let mut list: Vec<IpAddr> = self.banned.iter().copied().collect();
        list.sort();
        match bans::save(&path, &list) {
            Ok(()) => None,
            Err(e) => {
                let why = format!("the ban list could not be written to {}: {e}", path.display());
                self.warn(now_ms, why.clone());
                Some(why)
            }
        }
    }

    fn raw(&mut self, now_ms: u64, to: SocketAddr, data: &[u8]) {
        self.counters.datagrams_out += 1;
        self.counters.bytes_out += data.len() as u64;
        self.traffic.add(now_ms, true, data.len() as u64);
        self.link.send(now_ms, to, data);
    }

    /// The address of the connection with this salt.
    fn salt_at(&self, salt: u64) -> Option<SocketAddr> {
        self.conns.iter().find(|(_, c)| c.ep.salt == salt).map(|(a, _)| *a)
    }

    /// Connections from this address (`addr_key`).
    fn conns_of(&self, key: IpAddr) -> usize {
        self.conns.keys().filter(|a| addr_key(a.ip()) == key).count()
    }

    fn on_datagram(&mut self, now_ms: u64, from: SocketAddr, data: &[u8]) {
        self.counters.datagrams_in += 1;
        self.counters.bytes_in += data.len() as u64;
        self.traffic.add(now_ms, false, data.len() as u64);
        let key = addr_key(from.ip());
        if self.banned.contains(&key) {
            self.counters.refused += 1;
            return;
        }
        // the rates come before anything is read: the connection's own bucket, or its address's
        let lim = self.cfg.limits;
        let over = match self.conns.get_mut(&from) {
            Some(c) => {
                if c.bucket.take(now_ms, lim.conn) {
                    if c.over_since.is_some() && now_ms.saturating_sub(c.over_last_ms) > 1000 {
                        c.over_since = None;
                    }
                    None
                } else {
                    c.over_last_ms = now_ms;
                    Some(now_ms.saturating_sub(*c.over_since.get_or_insert(now_ms)) >= lim.flood_ms)
                }
            }
            None if self.addr_limits.take(now_ms, from.ip(), lim.addr) => None,
            None => Some(false),
        };
        if let Some(close) = over {
            self.counters.limited += 1;
            if close {
                self.counters.flooders += 1;
                self.warn(now_ms, format!("{from} keeps sending too fast"));
                self.drop_conn(now_ms, from, Reason::TooFast, true);
            }
            return;
        }
        match transport::parse(data) {
            Ok(Datagram::Connect { proto, salt }) => {
                // these answers are all smaller than a Connect. A game that hears nothing asks again from wherever
                // it is now (`transport`, a changed address): a salt we know is never turned away as "full"
                let room = self.conns.contains_key(&from) || self.salt_at(salt).is_some() || (self.conns.len() < self.cfg.max_clients && self.conns_of(key) < lim.max_per_addr);
                if proto != PROTO {
                    self.counters.refused += 1;
                    self.raw(now_ms, from, &transport::reject(Reason::Proto as u8));
                } else if !room {
                    self.counters.refused += 1;
                    self.raw(now_ms, from, &transport::reject(Reason::ServerFull as u8));
                } else {
                    let cookie = self.cookies.make(from, salt, now_ms);
                    self.raw(now_ms, from, &transport::challenge(salt, cookie));
                }
            }
            Ok(Datagram::Data { salt, cookie, body }) => {
                match self.conns.get(&from).map(|c| (c.ep.salt == salt, c.ep.cookie == cookie)) {
                    Some((true, true)) => {}
                    // the game is re-binding and this is early or late: its Rebind decides
                    Some((true, false)) => {
                        self.counters.bad_datagrams += 1;
                        return;
                    }
                    known => {
                        // a new connection, also from an address that had one (the game was restarted): only with a
                        // cookie of ours, which proves the sender can receive at that address. Never a second one
                        // for a salt that has one: that game has moved and has to re-bind
                        let full = known.is_none() && (self.conns.len() >= self.cfg.max_clients || self.conns_of(key) >= lim.max_per_addr);
                        if full || self.salt_at(salt).is_some() || !self.cookies.check(from, salt, cookie, now_ms) {
                            self.counters.bad_datagrams += 1;
                            return;
                        }
                        // a racer's seat stays for the restarted game's rejoin (#554)
                        self.lose_conn(now_ms, from, Reason::Left, false);
                        self.say(now_ms, true, format!("{from} passed the handshake"));
                        self.conns.insert(from, Conn::new(salt, cookie, now_ms, &lim));
                    }
                }
                let mut msgs = Vec::new();
                let read = self.conns.get_mut(&from).map(|c| c.ep.receive(now_ms, body, &mut msgs));
                if read != Some(Ok(())) {
                    self.counters.bad_datagrams += 1;
                    return;
                }
                self.set_away(now_ms, from, false);
                for m in msgs {
                    if !self.conns.contains_key(&from) {
                        break;
                    }
                    match ClientMsg::decode(&m) {
                        Ok(msg) => self.on_msg(now_ms, from, msg),
                        Err(_) => self.drop_conn(now_ms, from, Reason::Protocol, true),
                    }
                }
            }
            Ok(Datagram::Bye { salt, cookie, .. }) => {
                if self.conns.get(&from).is_some_and(|c| (c.ep.salt, c.ep.cookie) == (salt, cookie)) {
                    self.drop_conn(now_ms, from, Reason::Left, false);
                }
            }
            Ok(Datagram::Rebind { salt, old, new }) => {
                // `new` is ours and for this address: the sender can receive here. `old` is the connection's secret
                if !self.cookies.check(from, salt, new, now_ms) {
                    self.counters.bad_datagrams += 1;
                    return;
                }
                let at = self.conns.iter().find(|(_, c)| c.ep.salt == salt && (c.ep.cookie == old || c.prev_cookie == Some(old))).map(|(a, _)| *a);
                let Some(at) = at else {
                    if self.salt_at(salt).is_none() {
                        // no such seat (any more): said once, so the game does not wait out its timeout
                        self.raw(now_ms, from, &transport::bye(salt, new, Reason::Timeout as u8, ""));
                    } else {
                        // the seat is there but this is not its cookie (a stray or stale Rebind): no word, least
                        // of all a goodbye the game would take for the end of a connection that lives
                        self.counters.bad_datagrams += 1;
                    }
                    return;
                };
                if at != from && self.conns.contains_key(&from) {
                    // somebody else's connection lives there
                    self.counters.bad_datagrams += 1;
                    return;
                }
                let Some(mut c) = self.conns.remove(&at) else { return };
                if c.ep.cookie != new {
                    (c.prev_cookie, c.ep.cookie) = (Some(old), new);
                    self.counters.rebinds += 1;
                    let who = if c.name.is_empty() { at.to_string() } else { c.name.clone() };
                    let text = if at == from { format!("{who} re-bound at {from}") } else { format!("{who} moved from {at} to {from}") };
                    self.say(now_ms, at == from, text);
                }
                c.ep.last_heard_ms = now_ms;
                if let Some(player) = c.player {
                    self.by_player.insert(player, from);
                }
                self.conns.insert(from, c);
                self.set_away(now_ms, from, false);
            }
            Ok(Datagram::Query { nonce }) => self.answer_query(now_ms, from, nonce, data.len()),
            // Challenge, Reject and Info are the server's own kinds
            Ok(_) | Err(_) => self.counters.bad_datagrams += 1,
        }
    }

    /// #621: a status query, answered with what the Multi page shows of a saved server, no longer than the query was
    /// (`len`). Nothing is kept for the address and nothing is logged: asking is not joining.
    fn answer_query(&mut self, now_ms: u64, from: SocketAddr, nonce: u64, len: usize) {
        let lim = self.cfg.limits;
        if !self.query_limits.take(now_ms, from.ip(), lim.query) || !self.query_all.get_or_insert_with(|| Bucket::full(lim.query_all, now_ms)).take(now_ms, lim.query_all) {
            self.counters.limited += 1;
            return;
        }
        let players = self.conns.values().filter(|c| c.player.is_some()).count();
        let info = transport::Info {
            nonce,
            proto: PROTO,
            version_hash: crate::lan::version_hash(&self.cfg.version),
            name: self.cfg.name.clone(),
            sessions: self.sessions.len().min(usize::from(u16::MAX)) as u16,
            players: players.min(usize::from(u16::MAX)) as u16,
            weekly: self.daily.is_some(),
        };
        if let Some(b) = transport::info(&info, len) {
            self.counters.queries += 1;
            self.raw(now_ms, from, &b);
        }
    }

    /// The first message of a connection has to be `Hello`: the player gets an id, or the door.
    fn hello(&mut self, now_ms: u64, from: SocketAddr, msg: ClientMsg) {
        let ClientMsg::Hello { version, name, colour, fp, horn, key } = msg else { return self.refuse_conn(now_ms, from, Reason::Protocol) };
        let name = clean(&name, NAME_CHARS);
        if version != self.cfg.version {
            self.say(now_ms, false, format!("{from} refused: game version {version}, this server is {}", self.cfg.version));
            return self.refuse_conn(now_ms, from, Reason::Version);
        }
        if name.is_empty() {
            return self.refuse_conn(now_ms, from, Reason::BadName);
        }
        // #578: who the player is, from its key (the server keeps only the hash): while it has a weekly challenge or
        // reserves names (#865)
        let raw = self.register().and_then(|r| r.raw_hash(&key));
        let hash = raw.and_then(|h| self.register().and_then(|r| r.resolve(h)));
        let reserved = self.reserve_name(&name, hash);
        self.register_log(now_ms);
        if let Err(why) = reserved {
            // #865 phase 2: a key refused a name gets a code to give the admin, who can move the name to it (`name move`)
            let unix = self.unix_ms;
            let code = match (why, hash, self.register_mut()) {
                (Reason::NameTaken, Some(_), Some(r)) => raw.map(|raw| r.refused(&name, raw, unix)),
                _ => None,
            };
            let what = if why == Reason::NameTaken { "belongs to another player key" } else { "has characters the game cannot type" };
            let code_note = code.as_deref().map(|c| format!(" (code {c})")).unwrap_or_default();
            self.say(now_ms, false, format!("{from} refused: the name {name} {what}{code_note}"));
            self.counters.refused += 1;
            return self.end_conn(now_ms, from, why, Some(code.unwrap_or_default()));
        }
        let id = self.new_player_id();
        let Some(c) = self.conns.get_mut(&from) else { return };
        // #864: the allowed installs' hashes as one per slot, for every comparison from here on (sessions, strict rooms, the pin)
        (c.player, c.name, c.colour, c.fp, c.horn, c.key) = (Some(id), name.clone(), colour, crate::known::canonical(&fp), horn_name(&horn), hash);
        self.by_player.insert(id, from);
        self.counters.connects += 1;
        self.say(now_ms, false, format!("{name} ({id}) connected from {from}"));
        self.deliver(vec![(id, ServerMsg::Welcome { player: id, server_name: self.cfg.name.clone(), record: self.cfg.record.on })]);
        // the weekly card, and its rank change since the last visit, which counts from now for the next one
        if let Some(card) = self.card_for(from) {
            self.deliver(vec![(id, card)]);
            if let (Some(d), Some(hash)) = (self.daily.as_mut(), hash) {
                d.seen(&hash, self.unix_ms);
            }
        }
    }

    /// #865: the keys and name claims, the weekly challenge's or `ReserveNames`'s; `None` with neither.
    fn register(&self) -> Option<&Register> {
        self.daily.as_ref().map(Daily::register).or(self.names.as_ref())
    }

    /// #865: the register to change; `None` with neither the weekly challenge nor `ReserveNames`.
    fn register_mut(&mut self) -> Option<&mut Register> {
        match self.daily.as_mut() {
            Some(d) => Some(d.register_mut()),
            None => self.names.as_mut(),
        }
    }

    /// #865: a file of the register (`ReserveNames` with the weekly off) to write at the next `drain_daily`.
    fn queue_names(&mut self, w: DailyWrite) {
        self.names_writes.retain(|q| q.file != w.file);
        self.names_writes.push(w);
    }

    /// #865: the register's log lines (a takeover's code), for the operator only.
    fn register_log(&mut self, now_ms: u64) {
        for line in self.register_mut().map(Register::take_log).unwrap_or_default() {
            self.say(now_ms, false, line);
        }
    }

    /// #865: with `ReserveNames On`, may a player with key `hash` connect as `name` (already `clean`)? A name the game
    /// cannot type is `BadName`; `Player` is everybody's; a name another key holds, or any held name without a key, is
    /// `NameTaken`; else the key claims it (or moves its claim to it) from today.
    fn reserve_name(&mut self, name: &str, hash: Option<KeyHash>) -> Result<(), Reason> {
        if !self.cfg.reserve_names {
            return Ok(());
        }
        if !daily_store::typable(name) {
            return Err(Reason::BadName);
        }
        if !daily_store::reservable(name) {
            return Ok(());
        }
        let (unix, today) = (self.unix_ms, Day::from_unix_ms(self.unix_ms));
        let Some(hash) = hash else {
            return match self.register().and_then(|r| r.players.holder(name, today)) {
                Some(_) => Err(Reason::NameTaken),
                None => Ok(()),
            };
        };
        if let Some(d) = self.daily.as_mut() {
            return d.reserve(hash, name, unix);
        }
        if let Some(r) = self.names.as_mut() {
            if r.reserve(hash, name, today, 0)? {
                let w = r.write();
                self.queue_names(w);
            }
        }
        Ok(())
    }

    /// #578: the weekly card of the player at `addr`, kept as the one it was sent last; `None` without a key or before
    /// this week is rolled.
    fn card_for(&mut self, addr: SocketAddr) -> Option<ServerMsg> {
        let c = self.conns.get_mut(&addr)?;
        let card = self.daily.as_ref()?.summary(c.key.as_ref()?, self.unix_ms)?.card();
        c.card = Some(DailyCard { ends_in_ms: 0, ..card.clone() });
        Some(ServerMsg::DailySummary(card))
    }

    /// #578: the player's tier, for a room's player list.
    fn tier_of(&self, addr: SocketAddr) -> u8 {
        self.conns.get(&addr).and_then(|c| Some(self.daily.as_ref()?.tier_of(c.key.as_ref()?))).unwrap_or(0)
    }

    /// #578: player `player` at `from` wants into the weekly room (`JoinSession{DAILY_ID}`).
    fn join_daily(&mut self, now_ms: u64, from: SocketAddr, player: PlayerId, session: Option<SessionId>, out: &mut Out) {
        let unix = self.unix_ms;
        let Some(c) = self.conns.get(&from) else { return };
        let member = c.key.map(|hash| room::Member::new(player, hash, &c.name, c.colour, c.fp).with_horn(&c.horn).with_profile(c.profile.clone()));
        let name = c.name.clone();
        let done = match (self.daily.as_mut(), member) {
            _ if session.is_some() => Err(Reason::NotNow),
            // no weekly room, no key, or not rolled yet
            (None, _) | (_, None) => Err(Reason::DailyOff),
            (Some(d), _) if d.week().is_none() => Err(Reason::DailyOff),
            (Some(d), Some(m)) => d.join(m, unix),
        };
        self.register_log(now_ms);
        if let Err(why) = done {
            self.say_all(now_ms, true, format!("{name} ({player}) was not let into the weekly room: {why}"));
            out.push((player, ServerMsg::Refuse(why)));
            return;
        }
        if let Some(c) = self.conns.get_mut(&from) {
            (c.session, c.view) = (Some(DAILY_ID), (TableKind::Week, 0));
        }
        self.say_all(now_ms, false, format!("{name} ({player}) entered the weekly room"));
        // the roster (with the player in it) to everybody, then the room as it is to the player
        self.daily_changes(out);
        if let Some(card) = self.card_for(from) {
            out.push((player, card));
        }
        if let Some(d) = &self.daily {
            out.push((player, ServerMsg::DailySeats(d.seats())));
        }
        if let Some(t) = self.table_for(from, TableKind::Week, 0) {
            out.push((player, t));
        }
        self.greet(player, out);
    }

    /// #578: page `page` of a weekly table as the player at `addr` may see it (its own row whole).
    fn table_for(&self, addr: SocketAddr, kind: TableKind, page: u16) -> Option<ServerMsg> {
        let see = self.conns.get(&addr)?.key.map_or(See::Public, See::Player);
        Some(ServerMsg::DailyTable(self.daily.as_ref()?.page(kind, u32::from(page), see, self.unix_ms)))
    }

    /// #578: a message of a member of the weekly room (`Daily`); what a race room takes and the weekly room does not is
    /// refused.
    fn daily_msg(&mut self, now_ms: u64, player: PlayerId, msg: ClientMsg, out: &mut Out) {
        let unix = self.unix_ms;
        let Some(d) = self.daily.as_mut() else { return };
        match msg {
            ClientMsg::StartRun => {
                if let Err(why) = d.start_run(player, now_ms, unix, out) {
                    out.push((player, ServerMsg::Refuse(why)));
                }
            }
            ClientMsg::EndRun => d.end_run(player, now_ms, unix, out),
            ClientMsg::Chat(_) | ClientMsg::Loaded | ClientMsg::Compiling | ClientMsg::Lap { .. } | ClientMsg::Finished { .. } | ClientMsg::State(_) => d.on_msg(player, msg, now_ms, unix, out),
            msg if msg.reliable() => out.push((player, ServerMsg::Refuse(Reason::NotNow))),
            _ => {}
        }
        self.session_logs(now_ms);
    }

    /// #578: what changed in the weekly room since the last call, to its members: the roster, the seats, the runs that
    /// ended (with the player's card after it); a lap time makes the tables due.
    fn daily_changes(&mut self, out: &mut Out) {
        let Some(d) = self.daily.as_mut() else { return };
        let ch = d.take_changes();
        let members: Vec<PlayerId> = d.room().members().iter().map(|m| m.id).collect();
        if ch.roster {
            let rows = d.roster();
            let pages: Vec<&[RosterRow]> = if rows.is_empty() { vec![&[][..]] } else { rows.chunks(ROSTER_PER_MSG).collect() };
            for (i, page) in pages.iter().enumerate() {
                let msg = ServerMsg::DailyRoster { last: i + 1 == pages.len(), rows: page.to_vec() };
                out.extend(members.iter().map(|&p| (p, msg.clone())));
            }
        }
        if ch.seats || ch.results {
            let seats = ServerMsg::DailySeats(d.seats());
            out.extend(members.iter().map(|&p| (p, seats.clone())));
        }
        self.tables_due |= ch.results;
        let over = d.drain_run_over();
        for (player, r) in over {
            let attempts = r.attempts.into_iter().take(RUN_ATTEMPTS_MAX).collect();
            out.push((player, ServerMsg::RunOver(RunResult { why: r.why, laps: r.laps, laps_done: r.laps_done, attempts })));
            if let Some(card) = self.by_player.get(&player).copied().and_then(|a| self.card_for(a)) {
                out.push((player, card));
            }
        }
    }

    fn on_msg(&mut self, now_ms: u64, from: SocketAddr, msg: ClientMsg) {
        let Some((player, session)) = self.conns.get(&from).map(|c| (c.player, c.session)) else { return };
        let Some(player) = player else {
            // the reliable channel's first message is the Hello; a ping can still come before it, when the datagram
            // that carried both was lost and the next one has only the next ping
            if msg.reliable() {
                self.hello(now_ms, from, msg);
            }
            return;
        };
        let mut out = Out::new();
        // what a player does in the lobby has its rates (`limit`); the race's own messages (loaded, lap, finish)
        // are few by their nature and are never dropped here
        if matches!(
            msg,
            ClientMsg::ListSessions | ClientMsg::CreateSession { .. } | ClientMsg::JoinSession { .. } | ClientMsg::SetCar(_) | ClientMsg::SetReady(_) | ClientMsg::SetTrack(_) | ClientMsg::SetLaps(_) | ClientMsg::Chat(_) | ClientMsg::Kick(_) | ClientMsg::SetPassword(_) | ClientMsg::SetRecord(_) | ClientMsg::SetExtraCars(_) | ClientMsg::SetWeather(_) | ClientMsg::Profile(_) | ClientMsg::GetTape(_) | ClientMsg::Rejoin { .. } | ClientMsg::StartRun | ClientMsg::EndRun | ClientMsg::DailyTable { .. }
        ) {
            let lim = self.cfg.limits;
            let Some(c) = self.conns.get_mut(&from) else { return };
            let (ok, tell) = match &msg {
                _ if !c.msgs.take(now_ms, lim.msgs) => (false, false),
                ClientMsg::Chat(_) => (c.chat.take(now_ms, lim.chat), true),
                ClientMsg::CreateSession { .. } | ClientMsg::JoinSession { .. } | ClientMsg::Rejoin { .. } => (c.joins.take(now_ms, lim.joins), true),
                ClientMsg::ListSessions | ClientMsg::DailyTable { .. } => (c.lists.take(now_ms, lim.lists), false),
                _ => (true, false),
            };
            if !ok {
                self.counters.limited += 1;
                if tell {
                    self.deliver(vec![(player, ServerMsg::Refuse(Reason::TooFast))]);
                }
                return;
            }
        }
        match msg {
            ClientMsg::Hello { .. } => {}
            ClientMsg::Ping { t, rtt } => {
                if let Some(c) = self.conns.get_mut(&from) {
                    c.ping = rtt;
                    c.ep.set_rtt(u64::from(rtt));
                }
                out.push((player, ServerMsg::Pong { t, server_ms: now_ms }));
                if let Some(s) = session.and_then(|id| self.sessions.get_mut(&id)) {
                    s.set_ping(player, rtt);
                }
            }
            ClientMsg::ListSessions => {
                // the weekly room first (#578), once it has a week
                let all: Vec<SessionEntry> = self.daily.iter().filter(|d| d.week().is_some()).map(Daily::entry).chain(self.sessions.values().map(Session::entry)).collect();
                let pages = all.chunks(SESSIONS_PER_MSG).count().max(1);
                for (i, page) in all.chunks(SESSIONS_PER_MSG).chain(all.is_empty().then_some(&[][..])).enumerate() {
                    out.push((player, ServerMsg::Sessions { last: i + 1 == pages, entries: page.to_vec() }));
                }
            }
            ClientMsg::CreateSession { name, password, track, laps, min_players, car, strict, extra_cars, weather } => {
                let name = clean(&name, SESSION_NAME_CHARS);
                let ok = !name.is_empty() && (1..=TRACK_MAX).contains(&track) && (1..=LAPS_MAX).contains(&laps) && (1..=MAX_PLAYERS as u8).contains(&min_players) && (1..=CAR_MAX).contains(&car);
                let fp = self.conns.get(&from).map(|c| c.fp).unwrap_or_default();
                let why = if session.is_some() {
                    Some(Reason::NotNow)
                } else if !ok {
                    Some(Reason::BadValue)
                } else if !fp.has_car(car) {
                    Some(Reason::CarMissing)
                } else if strict && !fp.reported() {
                    // nothing to compare the others with
                    Some(Reason::DataDiffers)
                } else if self.sessions.len() >= self.cfg.max_sessions {
                    Some(Reason::TooManySessions)
                } else {
                    None
                };
                if let Some(why) = why {
                    out.push((player, ServerMsg::Refuse(why)));
                } else {
                    let id = self.new_session_id();
                    let token = self.new_token();
                    let tier = self.tier_of(from);
                    let Some(c) = self.conns.get_mut(&from) else { return };
                    c.session = Some(id);
                    // #705: a car the session will not allow becomes the creator's lowest one
                    let car = if extra_cars || !is_extra_car(car) { car } else { (1..=CAR_MAX).find(|&n| !is_extra_car(n) && c.fp.has_car(n)).unwrap_or(1) };
                    let owner = Member::new(player, &c.name, c.colour, car).with_fp(c.fp).with_horn(&c.horn).with_token(token).with_tier(tier).with_profile(c.profile.clone());
                    out.push((player, ServerMsg::Seat { token }));
                    let text = format!("{} ({player}) opened session {id} \"{name}\"{}{}{}: track {track}, {laps} laps, weather {}", c.name, if password.is_empty() { "" } else { " with a password" }, if strict { ", strict" } else { "" }, if extra_cars { "" } else { ", no extra cars" }, weather.name());
                    let mut s = Session::new(id, name, clean(&password, PASSWORD_CHARS), track, laps, min_players, strict, owner, self.cfg.timing, now_ms, &mut out);
                    s.rec_cfg = self.cfg.record;
                    s.telemetry = self.cfg.telemetry;
                    s.upload = self.cfg.upload && self.cfg.upload_dir.is_some();
                    if !extra_cars {
                        s.open_without_extra_cars(now_ms, &mut out);
                    }
                    // #638
                    if weather != WeatherPick::Dry {
                        s.open_with_weather(weather, now_ms, &mut out);
                    }
                    self.sessions.insert(id, s);
                    self.counters.sessions_created += 1;
                    self.say_all(now_ms, false, text);
                    self.greet(player, &mut out);
                }
            }
            ClientMsg::JoinSession { id: DAILY_ID, .. } if self.daily.is_some() => self.join_daily(now_ms, from, player, session, &mut out),
            ClientMsg::JoinSession { id, password, car } => {
                let tier = self.tier_of(from);
                let Some(member) = self.conns.get(&from).map(|c| Member::new(player, &c.name, c.colour, car).with_fp(c.fp).with_horn(&c.horn).with_tier(tier).with_profile(c.profile.clone())) else { return };
                // #705: a car the session does not allow is swapped for its stand-in, not refused
                let member = match self.sessions.get(&id) {
                    Some(s) if (1..=CAR_MAX).contains(&car) => s.fit_car(member),
                    _ => member,
                };
                let why = match self.sessions.get(&id) {
                    _ if session.is_some() => Some(Reason::NotNow),
                    None => Some(Reason::NotFound),
                    Some(_) if self.kicked.get(&id).is_some_and(|k| k.contains(&addr_key(from.ip()))) => Some(Reason::Kicked),
                    Some(s) if s.password != clean(&password, PASSWORD_CHARS) => Some(Reason::WrongPassword),
                    Some(s) if s.is_full() => Some(Reason::SessionFull),
                    Some(_) if !(1..=CAR_MAX).contains(&car) => Some(Reason::BadValue),
                    // the game's data and cars against the room's (`Session::refuses`)
                    Some(s) => s.refuses(&member),
                };
                if let Some(why) = why {
                    if let (Reason::CarMissing, Some(s)) = (why, self.sessions.get(&id)) {
                        // the room hears of it: somebody there can change car
                        s.tell(&format!("{} could not join: not every game has the cars driven here", member.name), &mut out);
                    }
                    self.say_all(now_ms, true, format!("{} ({player}) was not let into session {id}: {why}", member.name));
                    out.push((player, ServerMsg::Refuse(why)));
                } else {
                    let token = self.new_token();
                    if let (Some(s), Some(c)) = (self.sessions.get_mut(&id), self.conns.get_mut(&from)) {
                        c.session = Some(id);
                        let text = format!("{} ({player}) joined session {id}", member.name);
                        out.push((player, ServerMsg::Seat { token }));
                        s.join(member.with_token(token), now_ms, &mut out);
                        self.say_all(now_ms, false, text);
                        self.greet(player, &mut out);
                    }
                }
            }
            ClientMsg::Rejoin { id, token } => self.rejoin(now_ms, from, player, session, id, token, &mut out),
            ClientMsg::Kick(target) => {
                let why = match session.and_then(|id| self.sessions.get(&id)) {
                    None => Some(Reason::NotNow),
                    Some(s) if s.owner != player => Some(Reason::NotOwner),
                    Some(s) if target == player || !s.members.iter().any(|m| m.id == target) => Some(Reason::BadValue),
                    Some(_) => None,
                };
                if let Some(why) = why {
                    out.push((player, ServerMsg::Refuse(why)));
                } else if let Some(id) = session {
                    // out of the session, not off the server; the address does not get back into this session
                    if let Some(addr) = self.by_player.get(&target).copied() {
                        self.kicked.entry(id).or_default().insert(addr_key(addr.ip()));
                        if let Some(c) = self.conns.get_mut(&addr) {
                            c.session = None;
                            let text = format!("{} ({target}) was kicked from session {id} by its owner", c.name);
                            self.say_all(now_ms, false, text);
                        }
                    } else if let Some(k) = self.parked.remove(&target) {
                        // a seat held for a rejoin (#554): the game does not get back in from there either
                        self.kicked.entry(id).or_default().insert(addr_key(k.addr.ip()));
                        self.say_all(now_ms, false, format!("{} ({target}), whose seat was held, was kicked from session {id} by its owner", k.name));
                    }
                    self.leave_session(now_ms, id, target);
                    out.push((target, ServerMsg::Left(Reason::Kicked)));
                }
            }
            ClientMsg::Profile(mut p) => {
                // #835: kept on the connection (a room made or joined later takes it) and handed to the room it is in
                p.team = clean(&p.team, TEAM_CHARS);
                if let Some(c) = self.conns.get_mut(&from) {
                    c.profile = Some(p.clone());
                }
                if session == Some(DAILY_ID) {
                    if let Some(d) = self.daily.as_mut() {
                        d.set_profile(player, p);
                    }
                } else if let Some(s) = session.and_then(|id| self.sessions.get_mut(&id)) {
                    s.set_profile(player, p);
                }
            }
            ClientMsg::GetTape(id) => {
                // only the last recording of the player's own room
                let data = session.and_then(|sid| self.sessions.get(&sid)).and_then(|s| s.last_tape.as_ref()).filter(|t| t.0 == id).map(|t| t.1.clone());
                match (data, self.conns.get_mut(&from)) {
                    (Some(data), Some(c)) => {
                        // a second request starts again from the beginning
                        let text = format!("{} ({player}) fetches recording {id}: {} KB", c.name, data.len().div_ceil(1024));
                        c.tape = Some(Download { id, data, offset: 0, credit: 0.0, at_ms: now_ms });
                        self.say_all(now_ms, true, text);
                    }
                    _ => out.push((player, ServerMsg::TapeGone(id))),
                }
            }
            ClientMsg::LeaveSession => match session {
                Some(id) => {
                    if let Some(c) = self.conns.get_mut(&from) {
                        c.session = None;
                        // the weekly room's line is `leave_session`'s; drops, kicks and held seats have their own
                        if id != DAILY_ID {
                            let text = format!("{} ({player}) left session {id}", c.name);
                            self.say_all(now_ms, false, text);
                        }
                    }
                    self.leave_session(now_ms, id, player);
                    out.push((player, ServerMsg::Left(Reason::Left)));
                }
                None => out.push((player, ServerMsg::Refuse(Reason::NotNow))),
            },
            ClientMsg::DailyTable { kind, page } => match self.table_for(from, kind, page) {
                Some(t) => {
                    // in the room it goes again while results come in
                    if let Some(c) = self.conns.get_mut(&from).filter(|c| c.session == Some(DAILY_ID)) {
                        c.view = (kind, page);
                    }
                    out.push((player, t));
                }
                None => out.push((player, ServerMsg::Refuse(Reason::DailyOff))),
            },
            msg if session == Some(DAILY_ID) => self.daily_msg(now_ms, player, msg, &mut out),
            ClientMsg::StartRun | ClientMsg::EndRun => out.push((player, ServerMsg::Refuse(Reason::NotNow))),
            msg => match session.and_then(|id| self.sessions.get_mut(&id)) {
                Some(s) => s.on_msg(player, msg, now_ms, &mut out),
                // a state after the session is gone is just late
                None if msg.reliable() => out.push((player, ServerMsg::Refuse(Reason::NotNow))),
                None => {}
            },
        }
        self.session_logs(now_ms);
        self.deliver(out);
    }

    /// The message of the day, as a line from the server to a player who has just entered a room (after the room
    /// itself in `out`, so the game has the room to put it in).
    fn greet(&self, player: PlayerId, out: &mut Out) {
        if !self.cfg.motd.is_empty() {
            out.push((player, ServerMsg::Chat { from: None, text: self.cfg.motd.clone() }));
        }
    }

    /// A connection that is not let in: told why and forgotten.
    fn refuse_conn(&mut self, now_ms: u64, addr: SocketAddr, why: Reason) {
        self.counters.refused += 1;
        self.drop_conn(now_ms, addr, why, true);
    }

    fn new_player_id(&mut self) -> PlayerId {
        loop {
            let id = self.next_player;
            // 0 is nobody, 65535 is the server (in chat)
            self.next_player = if id >= u16::MAX - 1 { 1 } else { id + 1 };
            // a held seat keeps its id for the rejoin (#554)
            if !self.by_player.contains_key(&id) && !self.parked.contains_key(&id) {
                return id;
            }
        }
    }

    fn new_session_id(&mut self) -> SessionId {
        loop {
            let id = self.next_session;
            self.next_session = if id == u16::MAX { 1 } else { id + 1 };
            if !self.sessions.contains_key(&id) {
                return id;
            }
        }
    }

    /// Queue messages for their players.
    fn deliver(&mut self, out: Out) {
        for (player, msg) in out {
            let Some(addr) = self.by_player.get(&player) else { continue };
            let Some(c) = self.conns.get_mut(addr) else { continue };
            if let ServerMsg::States(list) = &msg {
                self.counters.states_relayed += list.len() as u64;
            }
            if !msg.reliable() {
                // nothing that is gone in a moment anyway for a connection that is not heard from
                if !c.held() {
                    c.ep.send_unreliable(msg.encode());
                }
            } else if !c.ep.send_reliable(msg.encode()) {
                self.dead.push(*addr);
            }
        }
    }

    /// The sessions' own log lines, and their race counts, into the server's.
    fn session_logs(&mut self, now_ms: u64) {
        let mut lines = Vec::new();
        let (mut started, mut ended) = (0, 0);
        let archive = self.cfg.record_dir.is_some();
        let mut results = Vec::new();
        let mut reports = Vec::new();
        for s in self.sessions.values_mut() {
            lines.extend(s.log.drain(..).map(|l| format!("session {}: {l}", s.id)));
            results.extend(s.results.take());
            reports.extend(s.report.take());
            if let Some((race, name, tape)) = s.finished.take().filter(|_| archive) {
                self.finished.push(Finished { room: s.id, race, name, tape });
            }
            started += u64::from(s.started);
            ended += u64::from(s.ended);
        }
        for text in lines {
            self.say_all(now_ms, false, text);
        }
        self.take_records(results);
        self.take_reports(reports, now_ms);
        let weekly = self.daily.as_mut().map(Daily::drain_uploads).unwrap_or_default();
        self.take_weekly_reports(weekly, now_ms);
        // sessions come and go: count what they add
        self.counters.races_started += started.saturating_sub(self.session_races.0);
        self.counters.races_finished += ended.saturating_sub(self.session_races.1);
        self.session_races = (started, ended);
    }

    /// #816: the races' official finishers and the weekly challenge's official laps, into the records and the file's
    /// queue. Official = the pinned reference passes (`Reference::official`); without a pin nothing is.
    fn take_records(&mut self, results: Vec<RaceResult>) {
        let weekly = self.daily.as_mut().map(Daily::drain_laps).unwrap_or_default();
        let Some(board) = self.records.clone() else { return };
        let at_ms = self.unix_ms / 1000 * 1000;
        let mut rows = Vec::new();
        for r in results {
            for f in r.finishers {
                if !self.official(&f.fp, r.track, f.car) {
                    continue;
                }
                let key = self.by_player.get(&f.player).and_then(|a| self.conns.get(a)).and_then(|c| c.key);
                rows.push(Record { at_ms, src: Src::Room, track: r.track, car: f.car, laps: r.laps, race_ms: f.race_ms, lap_ms: f.lap_ms, wet: r.wet, who: records::who(key.as_ref(), &f.name), name: f.name });
            }
        }
        rows.extend(weekly.into_iter().map(|l| Record { at_ms: l.at_ms, src: Src::Weekly, track: l.track, car: l.car, laps: 0, race_ms: 0, lap_ms: l.ms, wet: l.wet, who: records::who(Some(&l.hash), &l.name), name: l.name }));
        if rows.is_empty() {
            return;
        }
        let mut b = board.write().unwrap_or_else(|e| e.into_inner());
        for r in &rows {
            b.add(r);
        }
        drop(b);
        self.record_jobs.push(RecordJob::Append(rows));
    }

    /// #835: the races' official rows become report files (`upload::Job`), queued for the writer. Official as for the
    /// records (`take_records`): default tuning and allowed or pinned files. A race with no such row is not reported.
    fn take_reports(&mut self, reports: Vec<RaceReport>, now_ms: u64) {
        if reports.is_empty() || !self.cfg.upload || self.cfg.upload_dir.is_none() {
            return;
        }
        for r in reports {
            let official = |f: &Fingerprint, car: u8| self.official(f, r.track, car);
            let mut rows = Vec::new();
            for (i, row) in r.rows.iter().enumerate().filter(|(_, row)| official(&row.fp, row.car)) {
                // #835 phase 2: what the game said about its player. A bot or a test client said nothing, and the site takes
                // no gearbox or controller outside the game's (probed 2026-12-06): such a row is not reported.
                let Some(p) = row.profile.as_ref() else { continue };
                rows.push(upload::Row {
                    position: i as u32 + 1,
                    name: row.name.clone(),
                    team: p.team.clone(),
                    car: row.car,
                    gearbox: Profile::gearbox(p).into(),
                    controller: p.controller.name().into(),
                    status: row.status,
                    race_ms: row.race_ms,
                    best_lap_ms: row.best_lap_ms,
                    best_lap_start_ms: row.best_lap_start_ms,
                    colour: row.colour,
                    car_colours: p.paint,
                });
            }
            if rows.is_empty() {
                continue;
            }
            let id = match upload::uuid_v4() {
                Ok(id) => id,
                Err(e) => {
                    self.warn(now_ms, format!("upload: a race is not reported: {e}"));
                    continue;
                }
            };
            // GO was `now_ms - go_ms` ago on the server's clock
            let started = self.unix_ms.saturating_sub(now_ms.saturating_sub(r.go_ms)) / 1000;
            let report = upload::Report { server: self.cfg.name.clone(), id, started, mode: upload::Mode::Race, track: r.track, laps: r.laps, wet: r.wet, rows, recording: r.tape };
            self.upload_jobs.push(UploadJob(report));
        }
    }

    /// #835 phase 4: the weekly challenge's official laps (`Daily::drain_uploads`, their tapes final) become report files,
    /// one row and one lap each (`"mode":"weekly"`), the lap's ghost tape as the recording. A lap of a game that sent no
    /// profile is not reported, as a room's row.
    fn take_weekly_reports(&mut self, laps: Vec<WeeklyUpload>, now_ms: u64) {
        if laps.is_empty() || !self.cfg.upload || self.cfg.upload_dir.is_none() {
            return;
        }
        for u in laps {
            let Some(p) = u.profile.as_ref() else {
                self.say_all(now_ms, false, format!("upload: weekly lap of {} not reported: its game sent no profile", u.lap.name));
                continue;
            };
            let id = match upload::uuid_v4() {
                Ok(id) => id,
                Err(e) => {
                    self.warn(now_ms, format!("upload: a weekly lap is not reported: {e}"));
                    continue;
                }
            };
            let l = &u.lap;
            let row = upload::Row {
                position: 1,
                name: l.name.clone(),
                team: p.team.clone(),
                car: l.car,
                gearbox: Profile::gearbox(p).into(),
                controller: p.controller.name().into(),
                status: upload::Status::Finished,
                race_ms: l.ms,
                best_lap_ms: l.ms,
                best_lap_start_ms: 0,
                colour: u.colour,
                car_colours: p.paint,
            };
            let recording = u.tape.as_ref().map(|t| Arc::from(t.encode()));
            let started = l.at_ms.saturating_sub(u64::from(l.ms)) / 1000;
            let report = upload::Report { server: self.cfg.name.clone(), id, started, mode: upload::Mode::Weekly, track: l.track, laps: 1, wet: l.wet, rows: vec![row], recording };
            self.upload_jobs.push(UploadJob(report));
        }
    }

    /// #835: the reports queued since the last call, for `UploadDir`. The caller writes them (`upload::Job::run`),
    /// away from the relay.
    pub fn drain_uploads(&mut self) -> Vec<UploadJob> {
        std::mem::take(&mut self.upload_jobs)
    }

    /// #816: the records' file changes since the last call, for `RecordsDir`. The caller writes them
    /// (`records::Job::run`), away from the relay.
    pub fn drain_records(&mut self) -> Vec<RecordJob> {
        std::mem::take(&mut self.record_jobs)
    }

    /// #816: the best official times, shared (`Records On`), for the web interface.
    pub fn records(&self) -> Option<Arc<RwLock<Board>>> {
        self.records.clone()
    }

    /// The player is out of the session (their connection's `session` is the caller's to clear).
    fn leave_session(&mut self, now_ms: u64, id: SessionId, player: PlayerId) {
        if id == DAILY_ID {
            // #578: never removed; a run ends with its player (`lose_conn` never parks one)
            let unix = self.unix_ms;
            let Some(d) = self.daily.as_mut() else { return };
            let name = d.room().member(player).map(|m| m.name.clone());
            let mut out = Out::new();
            d.leave(player, now_ms, unix, &mut out);
            if let Some(name) = name {
                self.say_all(now_ms, false, format!("{name} ({player}) left the weekly room"));
            }
            self.daily_changes(&mut out);
            self.session_logs(now_ms);
            self.deliver(out);
            return;
        }
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let mut out = Out::new();
        s.leave(player, now_ms, &mut out);
        let empty = s.is_empty();
        self.session_logs(now_ms);
        if empty {
            self.remove_session(now_ms, id);
        }
        self.deliver(out);
    }

    /// A session goes: its races stay in the counters, so they leave the running sum.
    fn forget_races(&mut self, s: &Session) {
        self.session_races.0 = self.session_races.0.saturating_sub(u64::from(s.started));
        self.session_races.1 = self.session_races.1.saturating_sub(u64::from(s.ended));
    }

    fn remove_session(&mut self, now_ms: u64, id: SessionId) {
        if let Some(s) = self.sessions.remove(&id) {
            self.forget_races(&s);
            self.kicked.remove(&id);
            self.say_all(now_ms, false, format!("session {id} \"{}\" is empty and closed", s.name));
        }
    }

    /// A connection is gone without a word from its game (silence, a send queue that never empties, a new game at
    /// its address). A racer in a running race keeps its seat for a `Rejoin` (#554): the member stays, away, until
    /// `rejoin_ms` after it was last heard (`parked_timers`). Anyone else is gone (`drop_conn`).
    fn lose_conn(&mut self, now_ms: u64, addr: SocketAddr, why: Reason, bye: bool) {
        let rejoin_ms = self.cfg.rejoin_ms;
        // a hold that would already be over (`RejoinTimeout` no longer than the seat timeout) is no hold
        let seat = self.conns.get(&addr).filter(|c| c.ep.last_heard_ms + rejoin_ms > now_ms).and_then(|c| Some((c.player?, c.session?))).filter(|(p, id)| self.sessions.get(id).is_some_and(|s| s.parkable(*p)));
        let Some((player, id)) = seat else { return self.drop_conn(now_ms, addr, why, bye) };
        let Some(c) = self.conns.remove(&addr) else { return };
        self.counters.resends += c.ep.stats.resends;
        if bye {
            let d = transport::bye(c.ep.salt, c.ep.cookie, why as u8, "");
            for _ in 0..BYE_REPEAT {
                self.raw(now_ms, addr, &d);
            }
        }
        self.by_player.remove(&player);
        self.counters.disconnects += 1;
        let until_ms = c.ep.last_heard_ms + self.cfg.rejoin_ms;
        self.say_all(now_ms, false, format!("{} ({player}) is gone: {why}; the seat in the race is held for {} s ({})", c.name, until_ms.saturating_sub(now_ms).div_ceil(1000), link_summary(&c, now_ms)));
        self.parked.insert(player, Parked { session: id, name: c.name, addr, since_ms: c.since_ms, heard_ms: c.ep.last_heard_ms, until_ms });
        // its car passes through the others meanwhile (the game ghosts an away car)
        let mut out = Out::new();
        if let Some(s) = self.sessions.get_mut(&id) {
            s.set_away(player, true, now_ms, &mut out);
        }
        self.deliver(out);
    }

    /// #554: a new connection (`player`, not in a session) shows the seat token of session `id`. If the seat is held
    /// (parked, or its old connection is still waiting out its silence), the connection takes the seat's player id
    /// over, the old connection is forgotten without a leave, and the session tells the game the race (`rejoin`).
    #[allow(clippy::too_many_arguments)]
    fn rejoin(&mut self, now_ms: u64, from: SocketAddr, player: PlayerId, session: Option<SessionId>, id: SessionId, token: u64, out: &mut Out) {
        let fp = self.conns.get(&from).map(|c| c.fp).unwrap_or_default();
        let seat = self.sessions.get(&id).and_then(|s| s.seat_of(token).filter(|&p| p != player && s.parkable(p)));
        let (p, why) = match seat {
            _ if session.is_some() => (None, Reason::NotNow),
            None => (None, Reason::NoSeat),
            Some(p) => {
                let token = self.new_token();
                match self.sessions.get_mut(&id).map(|s| s.rejoin(p, token, fp, now_ms, out)) {
                    Some(Ok(())) => (Some(p), Reason::NoSeat),
                    Some(Err(why)) => (None, why),
                    None => (None, Reason::NoSeat),
                }
            }
        };
        let Some(p) = p else {
            let name = self.conns.get(&from).map(|c| c.name.clone()).unwrap_or_default();
            self.say_all(now_ms, true, format!("{name} ({player}) could not rejoin session {id}: {why}"));
            out.push((player, ServerMsg::Refuse(why)));
            return;
        };
        // the game's old connection, if it is still waiting out its silence: it is this game's no more
        let old = self.by_player.remove(&p);
        if let Some((old, c)) = old.and_then(|a| self.conns.remove(&a).map(|c| (a, c))) {
            self.counters.resends += c.ep.stats.resends;
            let d = transport::bye(c.ep.salt, c.ep.cookie, Reason::Left as u8, "");
            for _ in 0..BYE_REPEAT {
                self.raw(now_ms, old, &d);
            }
        }
        self.parked.remove(&p);
        self.by_player.remove(&player);
        let name = self.sessions.get(&id).and_then(|s| s.members.iter().find(|m| m.id == p)).map(|m| m.name.clone()).unwrap_or_default();
        if let Some(c) = self.conns.get_mut(&from) {
            (c.player, c.session, c.name) = (Some(p), Some(id), name.clone());
        }
        self.by_player.insert(p, from);
        self.counters.rejoins += 1;
        self.say(now_ms, false, format!("{name} ({p}) rejoined session {id} from {from}"));
    }

    /// The next seat token (#554).
    fn new_token(&mut self) -> u64 {
        self.tokens += 1;
        self.cookies.token(self.tokens)
    }

    /// Forget a connection; `bye` tells the other side why.
    fn drop_conn(&mut self, now_ms: u64, addr: SocketAddr, why: Reason, bye: bool) {
        self.end_conn(now_ms, addr, why, bye.then(String::new));
    }

    /// `drop_conn` with the goodbye's note (`None` = no goodbye): a game with another version is told ours whatever
    /// the note; #865: a refused name, the code for the admin.
    fn end_conn(&mut self, now_ms: u64, addr: SocketAddr, why: Reason, bye: Option<String>) {
        let Some(c) = self.conns.remove(&addr) else { return };
        self.counters.resends += c.ep.stats.resends;
        if let Some(note) = bye {
            let note = if why == Reason::Version { self.cfg.version.as_str() } else { note.as_str() };
            let d = transport::bye(c.ep.salt, c.ep.cookie, why as u8, note);
            for _ in 0..BYE_REPEAT {
                self.raw(now_ms, addr, &d);
            }
        }
        let Some(player) = c.player else { return };
        self.by_player.remove(&player);
        self.counters.disconnects += 1;
        self.say_all(now_ms, false, format!("{} ({player}) is gone: {why} ({})", c.name, link_summary(&c, now_ms)));
        if let Some(id) = c.session {
            self.leave_session(now_ms, id, player);
        }
    }

    /// The connection went quiet, or is heard again: its session is told (`Session::set_away`).
    fn set_away(&mut self, now_ms: u64, addr: SocketAddr, away: bool) {
        let Some(c) = self.conns.get_mut(&addr) else { return };
        if c.away == away {
            return;
        }
        c.away = away;
        let (Some(player), Some(id)) = (c.player, c.session) else { return };
        let text = format!("{} ({player}) {}", c.name, if away { "is not heard from: the seat is held" } else { "is back" });
        self.say_all(now_ms, false, text);
        let mut out = Out::new();
        if let Some(s) = self.sessions.get_mut(&id) {
            s.set_away(player, away, now_ms, &mut out);
        }
        self.deliver(out);
    }

    fn timers(&mut self, now_ms: u64) {
        let (mut gone, mut quiet) = (Vec::new(), Vec::new());
        for (addr, c) in &self.conns {
            let silent = now_ms.saturating_sub(c.ep.last_heard_ms);
            // a seat in a session is held longer than a connection that only looks around; #788: a game that builds its
            // shaders at the loading barrier (its frame blocks, it sends nothing) up to the load timeout
            let compile = match (c.player, c.session) {
                (Some(p), Some(DAILY_ID)) => self.daily.as_ref().and_then(|d| d.room().compile_wait_ms(p)),
                (Some(p), Some(id)) => self.sessions.get(&id).and_then(|s| s.compile_wait_ms(p)),
                _ => None,
            };
            let limit = if c.session.is_some() { self.cfg.seat_ms.max(self.cfg.timeout_ms).max(compile.unwrap_or(0)) } else { self.cfg.timeout_ms };
            if silent > limit || (c.player.is_none() && now_ms.saturating_sub(c.since_ms) > HELLO_MS) {
                gone.push(*addr);
            } else if c.session.is_some() && !c.away && silent > self.cfg.away_ms {
                quiet.push(*addr);
            }
        }
        for addr in gone {
            self.counters.timeouts += 1;
            self.lose_conn(now_ms, addr, Reason::Timeout, true);
        }
        for addr in quiet {
            self.set_away(now_ms, addr, true);
        }
        let mut out = Out::new();
        for s in self.sessions.values_mut() {
            s.tick(now_ms, &mut self.rng, &mut out);
        }
        if now_ms >= self.next_relay_ms {
            let period = u64::from(1000 / self.cfg.relay_hz.clamp(1, 1000));
            // on the beat, unless the server fell behind
            self.next_relay_ms = if now_ms > self.next_relay_ms + 4 * period { now_ms + period } else { self.next_relay_ms + period };
            for s in self.sessions.values_mut() {
                s.relay(&mut out);
            }
            if let Some(d) = self.daily.as_mut() {
                d.relay(now_ms, &mut out);
            }
        }
        self.session_logs(now_ms);
        self.deliver(out);
        self.send_tapes(now_ms);
        for addr in std::mem::take(&mut self.dead) {
            self.warn(now_ms, format!("{addr} does not acknowledge anything any more"));
            self.lose_conn(now_ms, addr, Reason::Timeout, true);
        }
        self.parked_timers(now_ms);
        self.daily_timers(now_ms);
    }

    /// #578: the weekly challenge's clock, once the UTC time is known: a new week rolls its track and car; the room's
    /// runs and timers; what changed to the members; the tables they look at (at most every `TABLE_MS`, and at a new
    /// day); the cards of the players outside a race that changed (looked at every `CARD_MS`).
    fn daily_timers(&mut self, now_ms: u64) {
        let unix_ms = self.unix_ms;
        let Some(d) = self.daily.as_mut().filter(|_| unix_ms > 0) else { return };
        let mut out = Out::new();
        let lines = d.tick(now_ms, unix_ms, &mut out);
        for text in lines {
            self.line(now_ms, false, false, true, text);
        }
        let today = Day::from_unix_ms(unix_ms);
        if self.daily_day != Some(today) {
            // TODAY is another table now, and everybody has new attempts
            (self.daily_day, self.tables_due, self.card_at_ms) = (Some(today), true, 0);
        }
        self.daily_changes(&mut out);
        if self.tables_due && now_ms >= self.table_at_ms {
            (self.tables_due, self.table_at_ms) = (false, now_ms + TABLE_MS);
            let views: Vec<(SocketAddr, PlayerId, (TableKind, u16))> = self.conns.iter().filter(|(_, c)| c.session == Some(DAILY_ID)).filter_map(|(a, c)| Some((*a, c.player?, c.view))).collect();
            for (addr, player, (kind, page)) in views {
                if let Some(t) = self.table_for(addr, kind, page) {
                    out.push((player, t));
                }
            }
        }
        if now_ms >= self.card_at_ms {
            self.card_at_ms = now_ms + CARD_MS;
            if let Some(d) = self.daily.as_ref() {
                // in no room or in the weekly one: those who look at the card
                for c in self.conns.values_mut().filter(|c| c.session.is_none() || c.session == Some(DAILY_ID)) {
                    let (Some(player), Some(hash)) = (c.player, c.key) else { continue };
                    let Some(card) = d.summary(&hash, unix_ms).map(|s| s.card()) else { continue };
                    let still = DailyCard { ends_in_ms: 0, ..card.clone() };
                    if c.card.as_ref() != Some(&still) {
                        c.card = Some(still);
                        out.push((player, ServerMsg::DailySummary(card)));
                    }
                }
            }
        }
        self.deliver(out);
    }

    /// #554: a held seat ends when its time is up, or when there is no race to come back to any more (the results,
    /// an admin closed the session, the loading barrier gave up on the car).
    fn parked_timers(&mut self, now_ms: u64) {
        let over: Vec<(PlayerId, bool)> = self
            .parked
            .iter()
            .filter_map(|(&p, k)| {
                let late = now_ms >= k.until_ms;
                (late || !self.sessions.get(&k.session).is_some_and(|s| s.parkable(p))).then_some((p, late))
            })
            .collect();
        for (p, late) in over {
            let Some(k) = self.parked.remove(&p) else { continue };
            let why = if late { "did not come back: the held seat is given up" } else { "has no race to come back to: the held seat is given up" };
            self.say_all(now_ms, false, format!("{} ({p}) {why}", k.name));
            self.leave_session(now_ms, k.session, p);
        }
    }

    /// Queue the next parts of every download the window and the rate allow (#412).
    fn send_tapes(&mut self, now_ms: u64) {
        let rate = f64::from(self.cfg.tape_rate.max(1));
        // a full window's worth may go at once, never more
        let burst = (TAPE_WINDOW * TAPE_CHUNK) as f64;
        for (addr, c) in self.conns.iter_mut() {
            let Some(d) = c.tape.as_mut().filter(|_| !c.away) else { continue };
            d.credit = (d.credit + now_ms.saturating_sub(d.at_ms) as f64 * rate / 1000.0).min(burst);
            d.at_ms = now_ms;
            while d.offset < d.data.len() && c.ep.unacked() < TAPE_WINDOW {
                let n = (d.data.len() - d.offset).min(TAPE_CHUNK);
                if d.credit < n as f64 {
                    break;
                }
                let part = ServerMsg::TapePart { id: d.id, offset: d.offset as u32, total: d.data.len() as u32, data: d.data[d.offset..d.offset + n].to_vec() };
                if !c.ep.send_reliable(part.encode()) {
                    self.dead.push(*addr);
                    break;
                }
                (d.offset, d.credit) = (d.offset + n, d.credit - n as f64);
            }
            if d.offset >= d.data.len() {
                c.tape = None;
            }
        }
    }

    fn flush(&mut self, now_ms: u64) {
        let (link, counters, traffic) = (&mut self.link, &mut self.counters, &mut self.traffic);
        // a held connection's queue waits for it: resending into the silence helps nobody
        for (addr, c) in self.conns.iter_mut().filter(|(_, c)| !c.held()) {
            c.ep.flush(now_ms, &mut |d| {
                counters.datagrams_out += 1;
                counters.bytes_out += d.len() as u64;
                traffic.add(now_ms, true, d.len() as u64);
                link.send(now_ms, *addr, d);
            });
        }
    }
}

/// A server running on its own thread (`spawn`). Dropping it stops the server.
pub struct ServerHandle {
    addr: SocketAddr,
    remote: Remote,
    thread: Option<JoinHandle<()>>,
    /// the LAN discovery answers (`answer_lan`, #411)
    lan: Option<JoinHandle<()>>,
    /// the web interface (`serve_web`, #414)
    web: Option<JoinHandle<()>>,
}

struct Shared {
    snapshot: Mutex<Snapshot>,
    /// the newest `RECENT_LOG` log lines
    recent: Mutex<VecDeque<LogLine>>,
    stop: AtomicBool,
}

type AdminRequest = (Admin, mpsc::Sender<Result<String, String>>);

/// What a thread beside the running server has of it: the snapshot, the recent log, the stop flag, the clock, and
/// the way to send it a command. The handle and the web interface's threads hold one each.
#[derive(Clone)]
pub(crate) struct Remote {
    shared: Arc<Shared>,
    admin: mpsc::Sender<AdminRequest>,
    start: Instant,
    /// #816: the leaderboard (`Records On`, fixed at the start)
    records: Option<Arc<RwLock<Board>>>,
}

impl Remote {
    pub(crate) fn snapshot(&self) -> Snapshot {
        self.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn admin(&self, cmd: Admin) -> Result<String, String> {
        let (answer, got) = mpsc::channel();
        self.admin.send((cmd, answer)).map_err(|_| "the server has stopped".to_owned())?;
        got.recv_timeout(Duration::from_secs(2)).map_err(|_| "the server did not answer".to_owned())?
    }

    /// #816: the leaderboard, `Records On`.
    pub(crate) fn records(&self) -> Option<&RwLock<Board>> {
        self.records.as_deref()
    }

    /// #816: `RecordsTop` as the snapshot has it, without a copy of the rest.
    pub(crate) fn records_top(&self) -> usize {
        self.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()).records_top
    }

    pub(crate) fn recent_log(&self) -> Vec<LogLine> {
        self.shared.recent.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
    }

    /// Keep a log line with the server's own for the web interface.
    pub(crate) fn note(&self, line: LogLine) {
        let mut recent = self.shared.recent.lock().unwrap_or_else(|e| e.into_inner());
        if recent.len() == RECENT_LOG {
            recent.pop_front();
        }
        recent.push_back(line);
    }

    /// The server's clock, ms (what `LogLine::ms` and `Snapshot::now_ms` count).
    pub(crate) fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub(crate) fn stopped(&self) -> bool {
        self.shared.stop.load(Ordering::Relaxed)
    }
}

/// The race archive's writer (#563): a thread that keeps each recording it is sent in `dir` (`archive::keep`), so the
/// disk never holds up the relay, and answers with a log line for each.
fn archive_writer(dir: PathBuf, keep: usize, start: Instant) -> io::Result<(mpsc::Sender<Finished>, mpsc::Receiver<LogLine>)> {
    let (to_disk, tapes) = mpsc::channel::<Finished>();
    let (say, said) = mpsc::channel();
    std::thread::Builder::new().name("motor-net archive".into()).spawn(move || {
        for f in tapes {
            let secs = crate::archive::unix(std::time::SystemTime::now());
            // a weekly lap (`daily replay`) or a room's race
            let what = if f.room == DAILY_ID { format!("weekly lap {}", f.name) } else { format!("session {}: race {}", f.room, f.race) };
            let (warn, text) = match crate::archive::keep(&dir, keep, &f, secs) {
                Ok((file, gone)) => {
                    let gone = if gone.is_empty() { String::new() } else { format!(" (removed {})", gone.join(", ")) };
                    (false, format!("{what} kept as {file}{gone}"))
                }
                Err(e) => (true, format!("{what} not kept: {e}")),
            };
            if say.send(LogLine { ms: start.elapsed().as_millis() as u64, verbose: false, warn, viewer: !warn, text }).is_err() {
                break;
            }
        }
    })?;
    Ok((to_disk, said))
}

/// The weekly challenge's writer (#578): a thread that writes the files the server changed into its folder
/// (`daily::store::Job`: text files and best-lap tapes), so the disk never holds up the relay. Of what is queued at a
/// time only each file's newest job is done. A file that cannot be written is a warning in the log; the server goes on
/// (and writes the whole file again at its next change).
type DailyWriter = (mpsc::Sender<DailyJob>, mpsc::Receiver<LogLine>, JoinHandle<()>);

fn daily_writer(dir: PathBuf, start: Instant) -> io::Result<DailyWriter> {
    let (to_disk, files) = mpsc::channel::<DailyJob>();
    let (say, said) = mpsc::channel();
    let thread = std::thread::Builder::new().name("motor-net daily".into()).spawn(move || {
        while let Ok(first) = files.recv() {
            let mut batch = vec![first];
            for w in files.try_iter() {
                batch.retain(|q| q.file() != w.file());
                batch.push(w);
            }
            for w in batch {
                if let Err(e) = w.run(&dir) {
                    let text = format!("weekly challenge: {} not written: {e}", w.file());
                    let _ = say.send(LogLine { ms: start.elapsed().as_millis() as u64, verbose: false, warn: true, viewer: false, text });
                }
            }
        }
    })?;
    Ok((to_disk, said, thread))
}

/// The feed's writer (#784): a thread that appends the lines the weekly challenge tells to `FeedFile`, in order, so the
/// disk never holds up the relay. A line that cannot be written is a warning in the log; the server goes on.
type FeedWriter = (mpsc::Sender<Vec<String>>, mpsc::Receiver<LogLine>, JoinHandle<()>);

fn feed_writer(path: PathBuf, start: Instant) -> io::Result<FeedWriter> {
    let (to_disk, jobs) = mpsc::channel::<Vec<String>>();
    let (say, said) = mpsc::channel();
    let thread = std::thread::Builder::new().name("motor-net feed".into()).spawn(move || {
        for lines in jobs {
            if let Err(e) = crate::daily::feed::append(&path, &lines) {
                let text = format!("weekly challenge: the feed {} not written: {e}", path.display());
                let _ = say.send(LogLine { ms: start.elapsed().as_millis() as u64, verbose: false, warn: true, viewer: false, text });
            }
        }
    })?;
    Ok((to_disk, said, thread))
}

/// The records' writer (#816): a thread that appends to and rewrites `records.txt` in `dir` (`records::Job`), in
/// order, so the disk never holds up the relay. A job that fails is a warning in the log; the server goes on.
type RecordsWriter = (mpsc::Sender<RecordJob>, mpsc::Receiver<LogLine>, JoinHandle<()>);

fn records_writer(dir: PathBuf, start: Instant) -> io::Result<RecordsWriter> {
    let (to_disk, jobs) = mpsc::channel::<RecordJob>();
    let (say, said) = mpsc::channel();
    let thread = std::thread::Builder::new().name("motor-net records".into()).spawn(move || {
        for job in jobs {
            if let Err(e) = job.run(&dir) {
                let text = format!("records: {} not written: {e}", records::FILE);
                let _ = say.send(LogLine { ms: start.elapsed().as_millis() as u64, verbose: false, warn: true, viewer: false, text });
            }
        }
    })?;
    Ok((to_disk, said, thread))
}

/// The upload's writer (#835): a thread that writes each race report into the outbox folder (`upload::Job`), in order,
/// so the render and the disk never hold up the relay. A report that cannot be written is a warning in the log.
type UploadWriter = (mpsc::Sender<UploadJob>, mpsc::Receiver<LogLine>, JoinHandle<()>);

fn upload_writer(dir: PathBuf, start: Instant) -> io::Result<UploadWriter> {
    let (to_disk, jobs) = mpsc::channel::<UploadJob>();
    let (say, said) = mpsc::channel();
    let thread = std::thread::Builder::new().name("motor-net upload".into()).spawn(move || {
        for job in jobs {
            let (warn, text) = match job.run(&dir) {
                Ok(()) => (false, format!("upload: race {} written to {}", job.what(), dir.display())),
                Err(e) => (true, format!("upload: race {} not written: {e}", job.what())),
            };
            if say.send(LogLine { ms: start.elapsed().as_millis() as u64, verbose: false, warn, viewer: false, text }).is_err() {
                break;
            }
        }
    })?;
    Ok((to_disk, said, thread))
}

/// Start a server on a UDP socket at `bind` (port 0 = any free one), on its own thread. `log` gets every log line.
pub fn spawn(bind: SocketAddr, cfg: ServerConfig, mut log: impl FnMut(&LogLine) + Send + 'static) -> io::Result<ServerHandle> {
    let mut server = Server::bind(bind, cfg)?;
    let addr = server.local_addr().ok_or_else(|| io::Error::other("the socket has no address"))?;
    let start = Instant::now();
    let shared = Arc::new(Shared { snapshot: Mutex::new(server.snapshot(0)), recent: Mutex::new(VecDeque::new()), stop: AtomicBool::new(false) });
    let (admin, commands) = mpsc::channel::<AdminRequest>();
    let remote = Remote { shared, admin, start, records: server.records() };
    let theirs = remote.clone();
    let archive = match server.cfg.record_dir.clone() {
        Some(dir) => Some(archive_writer(dir, server.cfg.record_keep, start)?),
        None => None,
    };
    let daily = match server.cfg.daily.dir.clone().filter(|_| server.cfg.daily.on || server.cfg.reserve_names) {
        Some(dir) => Some(daily_writer(dir, start)?),
        None => None,
    };
    let records = match server.cfg.records_dir.clone().filter(|_| server.cfg.records) {
        Some(dir) => Some(records_writer(dir, start)?),
        None => None,
    };
    let uploads = match server.cfg.upload_dir.clone() {
        Some(dir) => Some(upload_writer(dir, start)?),
        None => None,
    };
    let feed = match server.cfg.daily.feed.clone().filter(|_| server.cfg.daily.on) {
        Some(path) => Some(feed_writer(path, start)?),
        None => None,
    };
    let thread = std::thread::Builder::new().name("motor-net server".into()).spawn(move || {
        let clock = || start.elapsed().as_millis() as u64;
        let utc = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let mut next_snapshot = 0;
        // #672: the loop's health and the `stats` line
        let stats_ms = server.cfg.stats_ms;
        let (mut next_stats, mut since, mut load, mut slow_at) = (stats_ms, Totals::default(), Load::default(), 0);
        loop {
            server.wait(server.idle_wait_ms(clock()));
            let began = Instant::now();
            let now = clock();
            server.set_unix_ms(utc());
            server.step(now);
            if let Some((to_disk, said)) = &archive {
                for f in server.drain_tapes() {
                    let _ = to_disk.send(f);
                }
                for line in said.try_iter() {
                    log(&line);
                    theirs.note(line);
                }
            }
            let files = server.drain_daily();
            if let Some((to_disk, said, _)) = &daily {
                for w in files {
                    let _ = to_disk.send(w);
                }
                for line in said.try_iter() {
                    log(&line);
                    theirs.note(line);
                }
            }
            let told = server.drain_feed();
            if let Some((to_disk, said, _)) = &feed {
                if !told.is_empty() {
                    let _ = to_disk.send(told);
                }
                for line in said.try_iter() {
                    log(&line);
                    theirs.note(line);
                }
            }
            while let Ok((cmd, answer)) = commands.try_recv() {
                let _ = answer.send(server.admin(now, cmd));
                next_snapshot = 0;
            }
            let jobs = server.drain_records();
            if let Some((to_disk, said, _)) = &records {
                for j in jobs {
                    let _ = to_disk.send(j);
                }
                for line in said.try_iter() {
                    log(&line);
                    theirs.note(line);
                }
            }
            let reports = server.drain_uploads();
            if let Some((to_disk, said, _)) = &uploads {
                for j in reports {
                    let _ = to_disk.send(j);
                }
                for line in said.try_iter() {
                    log(&line);
                    theirs.note(line);
                }
            }
            let stop = theirs.stopped();
            if stop {
                server.shutdown(now);
            }
            for line in server.drain_log() {
                log(&line);
                theirs.note(line);
            }
            if now >= next_snapshot || stop {
                *theirs.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = server.snapshot(now);
                next_snapshot = now + 100;
            }
            if stop {
                break;
            }
            // #672: a pass that was slow (a stalled log write counts too) and the stats line; both go out with the next pass's lines
            let took = began.elapsed();
            load.add(took);
            load.capped += server.take_capped();
            if took.as_millis() as u64 >= SLOW_PASS_MS && now >= slow_at {
                slow_at = now + SLOW_WARN_MS;
                server.warn(now, format!("the server loop fell behind: one pass took {} ms", took.as_millis()));
            }
            if stats_ms > 0 && now >= next_stats {
                next_stats = now + stats_ms;
                if let Some((text, mark)) = stats_text(&server.snapshot(now), &since, &load) {
                    server.say(now, false, text);
                    since = mark;
                }
                load = Load::default();
            }
        }
        // the records' last changes are on disk before the server is gone
        if let Some((to_disk, said, writer)) = records {
            for j in server.drain_records() {
                let _ = to_disk.send(j);
            }
            drop(to_disk);
            let _ = writer.join();
            for line in said.try_iter() {
                log(&line);
                theirs.note(line);
            }
        }
        // the reports' last files are on disk before the server is gone
        if let Some((to_disk, said, writer)) = uploads {
            for j in server.drain_uploads() {
                let _ = to_disk.send(j);
            }
            drop(to_disk);
            let _ = writer.join();
            for line in said.try_iter() {
                log(&line);
                theirs.note(line);
            }
        }
        // the feed's last lines are on disk before the server is gone
        if let Some((to_disk, said, writer)) = feed {
            let told = server.drain_feed();
            if !told.is_empty() {
                let _ = to_disk.send(told);
            }
            drop(to_disk);
            let _ = writer.join();
            for line in said.try_iter() {
                log(&line);
                theirs.note(line);
            }
        }
        // the weekly challenge's last changes are on disk before the server is gone
        if let Some((to_disk, said, writer)) = daily {
            for w in server.drain_daily() {
                let _ = to_disk.send(w);
            }
            drop(to_disk);
            let _ = writer.join();
            for line in said.try_iter() {
                log(&line);
                theirs.note(line);
            }
        }
    })?;
    Ok(ServerHandle { addr, remote, thread: Some(thread), lan: None, web: None })
}

impl ServerHandle {
    /// The address it listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The server's clock, ms.
    pub fn now_ms(&self) -> f64 {
        self.remote.start.elapsed().as_secs_f64() * 1000.0
    }

    /// The server's state, at most a tenth of a second old.
    pub fn snapshot(&self) -> Snapshot {
        self.remote.snapshot()
    }

    pub fn admin(&self, cmd: Admin) -> Result<String, String> {
        self.remote.admin(cmd)
    }

    /// The newest log lines (up to 500), every level: what the web interface shows.
    pub fn recent_log(&self) -> Vec<LogLine> {
        self.remote.recent_log()
    }

    /// Serve the web interface (#414, `web.rs`) on TCP `cfg.bind` (port 0 = any free one), on a thread of its own,
    /// until the server stops. `log` gets the web interface's own warnings (a wrong admin token, who signed in, who
    /// sent which command). Gives the address it listens on. Once per server: a second call is an error; so is a
    /// system without random numbers when there are accounts (`WebConfig::users`, #566).
    pub fn serve_web(&mut self, cfg: crate::web::WebConfig, log: impl Fn(&LogLine) + Send + Sync + 'static) -> io::Result<SocketAddr> {
        if self.web.is_some() {
            return Err(io::Error::other("the server serves its web interface already"));
        }
        let cfg_bind = cfg.bind;
        let web = crate::web::Web::new(cfg, self.remote.clone(), Box::new(log)).map_err(io::Error::other)?;
        let listener = std::net::TcpListener::bind(cfg_bind)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        self.web = Some(std::thread::Builder::new().name("motor-net web".into()).spawn(move || web.run(&listener))?);
        Ok(addr)
    }

    /// Answer LAN discovery probes (`lan.rs`, #411) on UDP `port` of every interface (`lan::DISCOVERY_PORT`; 0 = any
    /// free one), on a thread of its own, until the server stops. Gives the port it listens on. Once per server: a
    /// second call is an error.
    pub fn answer_lan(&mut self, port: u16) -> io::Result<u16> {
        if self.lan.is_some() {
            return Err(io::Error::other("the server answers LAN probes already"));
        }
        let sock = std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, port))?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let port = sock.local_addr()?.port();
        let mut responder = crate::lan::Responder::new(Rng::from_os().next_u64(), self.addr.port());
        let (shared, start) = (self.remote.shared.clone(), self.remote.start);
        let thread = std::thread::Builder::new().name("motor-net lan".into()).spawn(move || {
            let mut buf = [0u8; crate::lan::PROBE_BYTES + 1];
            while !shared.stop.load(Ordering::Relaxed) {
                let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                let now = start.elapsed().as_millis() as u64;
                let answer = {
                    let snap = shared.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    responder.answer(now, from, &buf[..n], &snap)
                };
                if let Some(b) = answer {
                    let _ = sock.send_to(&b, from);
                }
            }
        })?;
        self.lan = Some(thread);
        Ok(port)
    }

    /// #672: the server's thread has ended. Only a panic does that before `stop`: the program then exits, so that
    /// whatever supervises it starts it again.
    pub fn died(&self) -> bool {
        self.thread.as_ref().is_some_and(JoinHandle::is_finished)
    }

    /// Tell the players, stop the threads.
    pub fn stop(&mut self) {
        self.remote.shared.stop.store(true, Ordering::Relaxed);
        for t in [self.thread.take(), self.lan.take(), self.web.take()].into_iter().flatten() {
            let _ = t.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, Identity};
    use crate::fake::{FakePlan, FakeRacer};
    use crate::transport::{Conditioner, LinkOptions, MemNet};

    /// #817: `status` names a player of the weekly room, who is in neither a session nor "no session".
    #[test]
    fn status_lists_the_players_of_the_weekly_room() {
        let player = |id, name: &str, session| PlayerInfo { id, name: name.into(), addr: "203.0.113.9:40000".parse().unwrap(), ping_ms: 30, session, idle_ms: 0, away: false, connected_ms: 0, resends: 0, files: PlayerFiles::Unknown };
        let snap = Snapshot { name: "S".into(), players: vec![player(3, "Ann", Some(DAILY_ID)), player(4, "Bob", None)], ..Snapshot::default() };
        let text = snap.to_string();
        assert!(text.starts_with("S (), up 0 s: 2 players, 0 sessions"), "{text}");
        assert!(text.contains("Ann") && text.contains("in the weekly room"), "{text}");
        assert!(text.contains("Bob") && text.contains("in no session"), "{text}");
        assert_eq!(text.matches("Ann").count(), 1, "listed once: {text}");
    }

    /// #672: the stats line says what changed since the last one, counts the loop's passes, and an idle server writes none.
    #[test]
    fn the_stats_line_reports_changes_and_stays_quiet_when_idle() {
        let net = MemNet::new();
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() });
        let mut snap = server.snapshot(0);
        let (none, load) = (Totals::default(), Load::default());
        assert_eq!(stats_text(&snap, &none, &load), None, "nobody on, nothing changed");
        // a stress test's minute: connections came and went, links were bad, one pass was slow, two steps hit the cap
        snap.counters.connects = 9;
        snap.counters.timeouts = 2;
        snap.counters.resends = 40;
        snap.counters.limited = 5;
        snap.rate_in = 41 * 1024;
        snap.pkts_out = 1900;
        let mut load = Load::default();
        for ms in [1, 3] {
            load.add(Duration::from_millis(ms));
        }
        load.capped = 2;
        let (text, mark) = stats_text(&snap, &none, &load).unwrap();
        assert_eq!(
            text,
            "stats players 0/128 sessions 0 racing 0 | in 41.0 KB/s 0 pkt/s out 0.0 KB/s 1900 pkt/s | +9 connects +2 timeouts +40 resends +5 limited +0 flooders +0 bad +0 refused | loop max 3.0 ms avg 2.00 ms capped 2"
        );
        // the next line counts from here: 3 more connects and nothing else; with nobody on and no change it is not written
        assert_eq!(stats_text(&snap, &mark, &Load::default()), None);
        snap.counters.connects = 12;
        let (text, _) = stats_text(&snap, &mark, &Load::default()).unwrap();
        assert!(text.contains("+3 connects +0 timeouts +0 resends +0 limited") && text.ends_with("loop max 0.0 ms avg 0.00 ms capped 0"), "{text}");
        // #708: a snapshot's counter has the live links' resends already, so a player's own figure is not added again
        snap.counters.resends = 47;
        snap.players = vec![PlayerInfo { id: 1, name: "Ann".into(), addr: MemNet::addr(1), ping_ms: 30, session: None, idle_ms: 0, away: false, connected_ms: 1000, resends: 7, files: PlayerFiles::Unknown }];
        let (text, _) = stats_text(&snap, &mark, &Load::default()).unwrap();
        assert!(text.contains("+7 resends"), "{text}");
        assert_eq!(server.take_capped(), 0);
    }

    /// #672: the program ends (and is restarted) when the server's thread panics, so `died` must tell. A log closure
    /// that panics on its first line is a thread that dies after the command it was answering.
    #[test]
    fn a_server_thread_that_panics_is_seen() {
        let cfg = ServerConfig { version: "test".into(), ..Default::default() };
        let server = spawn("127.0.0.1:0".parse().unwrap(), cfg, |_| panic!("the log closure of a test")).unwrap();
        assert!(!server.died());
        let _ = server.admin(Admin::Say("hello".into()));
        let t0 = Instant::now();
        while !server.died() && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(server.died());
    }

    /// #578: a server with the weekly challenge rolls the week at its first step that knows the UTC time, writes it,
    /// and a restart from the folder keeps it; the next Monday rolls a new one. Time never goes back.
    #[test]
    fn the_weekly_roll_survives_a_restart() {
        use crate::daily::calendar::{Day, DAY_MS};
        use crate::daily::store;
        let dir = std::env::temp_dir().join(format!("motor-net-server-daily-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = |d: &str| Day::parse(d).unwrap().start_ms();
        let start = |dir: &std::path::Path| {
            let net = MemNet::new();
            let daily = DailyCfg { on: true, dir: Some(dir.to_path_buf()), ..DailyCfg::default() };
            let cfg = ServerConfig { version: "test".into(), seed: Some(3), daily, daily_files: store::open(dir).unwrap(), ..Default::default() };
            Server::new(Box::new(net.link(MemNet::addr(0))), cfg)
        };
        let save = |server: &mut Server| {
            let files = server.drain_daily();
            for w in &files {
                w.run(&dir).unwrap();
            }
            files.len()
        };
        let mut server = start(&dir);
        server.step(10);
        assert!(server.drain_log().is_empty() && save(&mut server) == 0, "no UTC time yet, no roll");
        server.set_unix_ms(at("2026-11-18") + 5000);
        server.step(20);
        let log = server.drain_log();
        assert!(log.iter().any(|l| l.viewer && l.text.starts_with("weekly challenge 2026-W47: track ")), "{log:?}");
        assert_eq!(save(&mut server), 1);
        let rolled = server.daily.as_ref().and_then(Daily::week).cloned().unwrap();
        // the clock does not go back: an earlier time changes nothing
        server.set_unix_ms(at("2026-11-01"));
        assert_eq!(server.unix_ms, at("2026-11-18") + 5000);
        drop(server);
        // restarted on Friday: the same week, nothing rolled or written
        let mut server = start(&dir);
        server.set_unix_ms(at("2026-11-20"));
        server.step(10);
        assert_eq!((save(&mut server), server.daily.as_ref().and_then(Daily::week)), (0, Some(&rolled)));
        // Monday: the next week, on another track
        server.set_unix_ms(at("2026-11-22") + DAY_MS);
        server.step(20);
        assert_eq!(save(&mut server), 1);
        let next = server.daily.as_ref().and_then(Daily::week).cloned().unwrap();
        assert_eq!(next.week.to_string(), "2026-W48");
        assert_ne!(next.track, rolled.track);
        assert_eq!(store::open(&dir).unwrap().weeks, vec![rolled, next]);
        // a server without the weekly challenge has nothing to write
        let net = MemNet::new();
        let mut plain = Server::new(Box::new(net.link(MemNet::addr(0))), ServerConfig { version: "test".into(), ..Default::default() });
        plain.set_unix_ms(at("2026-11-18"));
        plain.step(10);
        assert!(plain.drain_daily().is_empty() && plain.daily.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #816: a race's official finishers become records (the pinned files and the default tuning); a game with
    /// another car file does not, and without a pin files no allowed install has (#864) are not kept. `records strike` takes a player out again.
    #[test]
    fn official_finishers_become_records() {
        use crate::daily::calendar::Day;
        use crate::proto::{CAR_MAX, DEFAULT_TUNE, TRACK_MAX};
        let fp = |car_file: u32| Fingerprint { tune: DEFAULT_TUNE, tracks: [7; TRACK_MAX as usize], cars: [car_file; CAR_MAX as usize] };
        let race = |pin: bool| -> (Server, Vec<RecordJob>) {
            let net = MemNet::new();
            let daily = DailyCfg { on: true, ..DailyCfg::default() };
            let cfg = ServerConfig { version: "test".into(), seed: Some(3), timing: Timing { min_lap_ms: 0, ..Timing::default() }, daily, records: true, ..Default::default() };
            let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
            if pin {
                assert!(server.daily.as_mut().unwrap().pin(&fp(5), "Ref", 0));
            }
            server.set_unix_ms(Day::parse("2026-11-18").unwrap().start_ms() + 12_345);
            let mut racers: Vec<FakeRacer> = (0..3u16)
                .map(|i| {
                    let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(1 + i)));
                    // P2's car files are not the pinned ones
                    let id = Identity { version: "test".into(), fp: fp(if i == 2 { 6 } else { 5 }), ..Identity::new(&format!("P{i}"), [1, 2, 3]) };
                    let plan = FakePlan { create: i == 0, session: "rec".into(), track: 8, laps: 2, min_players: 3, car: 1 + i as u8, lap_ms: 20_000 + 100 * u32::from(i), ..FakePlan::default() };
                    FakeRacer::new(Client::with_link(link, MemNet::addr(0), id), plan)
                })
                .collect();
            let mut now = 1000u64;
            while now < 300_000 && !racers.iter().all(|r| r.results.is_some()) {
                now += 4;
                server.step(now);
                for r in &mut racers {
                    r.step(now);
                }
            }
            assert!(racers.iter().all(|r| r.results.is_some()), "the race ended");
            let jobs = server.drain_records();
            (server, jobs)
        };
        let (_, jobs) = race(false);
        assert!(jobs.is_empty(), "without a pin, files no allowed install has are not official");
        let (mut server, jobs) = race(true);
        let [RecordJob::Append(rows)] = &jobs[..] else { panic!("{jobs:?}") };
        let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.who.as_str(), r.track, r.car, r.laps, r.src, r.wet)).collect();
        assert_eq!(got, [("P0", "n:p0", 8, 1, 2, Src::Room, false), ("P1", "n:p1", 8, 2, 2, Src::Room, false)]);
        assert!(rows.iter().all(|r| r.at_ms == Day::parse("2026-11-18").unwrap().start_ms() + 12_000 && r.lap_ms > 0 && r.race_ms >= 2 * r.lap_ms.min(20_000)), "{rows:?}");
        let board = server.records().unwrap();
        assert_eq!(board.read().unwrap().top(records::Kind::Race(2), 8, &[], 10).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["P0", "P1"]);
        // a moderator's strike: out of the board and the file
        assert_eq!(Admin::parse("records strike p0"), Ok(Admin::RecordsStrike("p0".into())));
        assert!(Admin::parse("records").is_err() && Admin::parse("records strike").is_err());
        assert_eq!(server.admin(0, Admin::RecordsStrike("p0".into())), Ok("records of p0 struck (1 player)".into()));
        assert_eq!(server.drain_records(), [RecordJob::Strike(vec!["n:p0".into()])]);
        assert_eq!(board.read().unwrap().top(records::Kind::Lap, 8, &[], 10).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["P1"]);
        assert_eq!(server.admin(0, Admin::RecordsStrike("p0".into())), Err("no records of p0".into()));
    }

    /// #835: an official race leaves one report with only its official rows (a gap in the places for the other),
    /// its recording and a fresh id; no pin, `Upload Off` or a second race change what comes out.
    #[test]
    fn an_official_race_becomes_a_report() {
        use crate::daily::calendar::Day;
        use crate::proto::{CAR_MAX, DEFAULT_TUNE, TRACK_MAX};
        let fp = |car_file: u32| Fingerprint { tune: DEFAULT_TUNE, tracks: [7; TRACK_MAX as usize], cars: [car_file; CAR_MAX as usize] };
        let race = |pin: bool, upload: bool, bare0: bool| -> (Server, Vec<UploadJob>) {
            let net = MemNet::new();
            let daily = DailyCfg { on: true, ..DailyCfg::default() };
            let cfg = ServerConfig { name: "Test srv".into(), version: "test".into(), seed: Some(3), timing: Timing { min_lap_ms: 0, ..Timing::default() }, daily, upload, upload_dir: Some(PathBuf::from("outbox")), ..Default::default() };
            let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
            if pin {
                assert!(server.daily.as_mut().unwrap().pin(&fp(5), "Ref", 0));
            }
            server.set_unix_ms(Day::parse("2026-11-18").unwrap().start_ms() + 45_296_000);
            let mut racers: Vec<FakeRacer> = (0..3u16)
                .map(|i| {
                    let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(1 + i)));
                    // P1's car files are not the pinned ones
                    let id = Identity { version: "test".into(), fp: fp(if i == 1 { 6 } else { 5 }), ..Identity::new(&format!("P{i}"), [1, 2, 3]) };
                    let plan = FakePlan { create: i == 0, session: "up".into(), track: 5, laps: 2, min_players: 3, car: 1 + i as u8, lap_ms: 20_000 + 100 * u32::from(i), profile: (!(bare0 && i == 0)).then(|| Profile { team: format!("T{i}"), manual: i != 2, controller: if i == 2 { Controller::Pad } else { Controller::Wheel }, paint: [[1, 2, 3], [4, 5, 6], [7, 8, 9]] }), ..FakePlan::default() };
                    FakeRacer::new(Client::with_link(link, MemNet::addr(0), id), plan)
                })
                .collect();
            let mut now = 1000u64;
            while now < 300_000 && !racers.iter().all(|r| r.results.is_some()) {
                now += 4;
                server.step(now);
                for r in &mut racers {
                    r.step(now);
                }
            }
            assert!(racers.iter().all(|r| r.results.is_some()), "the race ended");
            let jobs = server.drain_uploads();
            (server, jobs)
        };
        assert!(race(false, true, false).1.is_empty(), "without a pin, files no allowed install has are not official");
        assert!(race(true, false, false).1.is_empty(), "Upload Off writes nothing");
        // a game that sent no profile (a bot) is not reported: the site takes no "unknown" gearbox or controller
        let [UploadJob(bare)] = &race(true, true, true).1[..] else { panic!() };
        assert_eq!(bare.rows.iter().map(|r| (r.position, r.name.as_str())).collect::<Vec<_>>(), [(3, "P2")]);
        let (_, jobs) = race(true, true, false);
        let [UploadJob(report)] = &jobs[..] else { panic!("{jobs:?}") };
        let got: Vec<_> = report.rows.iter().map(|r| (r.position, r.name.as_str(), r.car, r.status)).collect();
        assert_eq!(got, [(1, "P0", 1, upload::Status::Finished), (3, "P2", 3, upload::Status::Finished)], "P1's game is not the reference: a gap");
        assert!(report.rows.iter().all(|r| r.race_ms >= 40_000 && r.best_lap_ms >= 20_000 && r.best_lap_start_ms <= r.race_ms && r.colour == [1, 2, 3]), "{:?}", report.rows);
        assert_eq!((report.server.as_str(), report.track, report.laps, report.mode, report.wet), ("Test srv", 5, 2, upload::Mode::Race, false));
        assert_eq!(report.id.len(), 36);
        let words: Vec<_> = report.rows.iter().map(|r| (r.team.as_str(), r.gearbox.as_str(), r.controller.as_str(), r.car_colours[1])).collect();
        assert_eq!(words, [("T0", "manual", "wheel", [4, 5, 6]), ("T2", "automatic", "gamepad", [4, 5, 6])]);
        // GO was a few seconds into the race's own clock, 12:34:56 UTC less what the race took
        let go_unix = report.started;
        let day = Day::parse("2026-11-18").unwrap().start_ms() / 1000;
        assert!(go_unix > day + 45_296 - 400 && go_unix < day + 45_296, "{go_unix} vs {}", day + 45_296);
        let text = report.render();
        assert!(text.contains("\"track\":\"okkunspeedway\"") && text.contains("\"car\":\"python v12\"") && text.contains("\"playerName\":\"P2\"") && !text.contains("\"P1\"") && !text.contains("apiKey"), "{}", &text[..text.len().min(400)]);
        assert!(report.recording.as_ref().is_some_and(|t| crate::tape::Tape::decode(t).is_ok()) && !text.contains("\"raceRecording\":null"));
        // a second race has an id of its own
        let (_, again) = race(true, true, false);
        assert_ne!(again[0].0.id, report.id);
        // the file the writer leaves
        let dir = std::env::temp_dir().join(format!("motor-net-report-{}", std::process::id()));
        jobs[0].run(&dir).unwrap();
        let file = dir.join(report.file_name());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // a check by hand (`python3 -m json.tool`) keeps the file
        if let Some(keep) = std::env::var_os("MOTOR_KEEP_REPORT") {
            std::fs::copy(&file, keep).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #412: a download over a lossy link never has more than the window in flight, and comes out whole.
    #[test]
    fn a_tape_download_keeps_to_its_window() {
        let net = MemNet::new();
        // fast enough that the window, not the rate, holds the download back
        let cfg = ServerConfig { version: "test".into(), seed: Some(3), timing: Timing { min_lap_ms: 0, ..Timing::default() }, tape_rate: 10 << 20, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let mut racers: Vec<FakeRacer> = (0..2u16)
            .map(|i| {
                let opt = LinkOptions { loss: if i == 1 { 0.05 } else { 0.0 }, lag_ms: 30, seed: 7 + u64::from(i), ..LinkOptions::default() };
                let link: Box<dyn Link> = Box::new(Conditioner::new(Box::new(net.link(MemNet::addr(1 + i))), opt));
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{i}"), [1, 2, 3]) };
                let plan = FakePlan { create: i == 0, session: "rec".into(), car: 1 + i as u8, lap_ms: 20_000 + 100 * u32::from(i), record: (i == 0).then(String::new), fetch_tape: i == 1, ..FakePlan::default() };
                FakeRacer::new(Client::with_link(link, MemNet::addr(0), id), plan)
            })
            .collect();
        let (mut now, mut most) = (1000u64, 0usize);
        while now < 300_000 && racers[1].tape.is_none() && racers[1].tape_failed.is_empty() {
            now += 4;
            server.step(now);
            for r in &mut racers {
                r.step(now);
            }
            if server.conns.values().any(|c| c.tape.is_some()) {
                most = most.max(server.conns.values().map(|c| c.ep.unacked()).max().unwrap_or(0));
            }
        }
        let bytes = racers[1].tape.as_ref().expect("the tape");
        let (_, data) = server.sessions.values().next().and_then(|s| s.last_tape.clone()).expect("the server's tape");
        assert_eq!(&bytes[..], &data[..], "byte for byte");
        // a 3-lap race of 20 s laps is far larger than the window, and the window was used
        assert!(data.len() > 4 * TAPE_WINDOW * TAPE_CHUNK, "{} bytes", data.len());
        // the parts, plus a room or a line that came in between
        assert!((TAPE_WINDOW..=TAPE_WINDOW + 4).contains(&most), "{most} unacked");
        assert!(server.conns.values().all(|c| c.tape.is_none()), "the download is over");
    }
}
