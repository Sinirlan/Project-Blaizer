//! The server program's settings (#7 phase 6b, our design): `motorhead-server.cfg` and the command line share one
//! set of keys.
//!
//! The file is `Key value` per line (`Key = value` works too). A blank line, or one that starts with `#` or `//`, is a
//! comment; nothing is cut off the end of a line, so a message of the day can hold a web address. A value may be
//! in double quotes. Keys are not case sensitive, and the command-line flag of a key is the key in lower case with
//! dashes: `--max-sessions` sets `MaxSessions`, and what the command line says wins over the file.
//!
//! A key the program does not know, a value it cannot use and a key given twice are errors that name the line:
//! a server that starts with half its settings is worse than one that does not start.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use crate::proto::{CAR_MAX, CHAT_CHARS, DEFAULT_PORT, SERVER_NAME_CHARS, TRACK_MAX};
use crate::records::TOP_MAX;
use crate::server::{LogLine, ServerConfig};
use crate::web::token_problem;
use crate::wire::clean;

/// The file the program looks for, in the working folder and then next to itself.
pub const FILE_NAME: &str = "motorhead-server.cfg";

/// #715: the default of `LogKeep`, days
pub const LOG_KEEP_DAYS: u32 = 90;

/// How much of the server's log is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// The program's own start and stop, the operator's commands and warnings (a connection that floods, a ban file
    /// that cannot be written); nothing about ordinary play.
    Quiet,
    /// Also who connects and leaves, the sessions and the races.
    Normal,
    /// Also the handshakes and every refusal.
    Verbose,
}

impl LogLevel {
    /// Whether a log line is shown at this level.
    pub fn shows(self, line: &LogLine) -> bool {
        match self {
            LogLevel::Quiet => line.warn,
            LogLevel::Normal => !line.verbose,
            LogLevel::Verbose => true,
        }
    }
}

/// Everything the program is told: where to listen, what to log, and the server's own `ServerConfig`.
#[derive(Debug, Clone)]
pub struct Settings {
    pub port: u16,
    pub bind: IpAddr,
    pub log: LogLevel,
    /// #715: the log also goes into a file per day (`logfile`)
    pub log_files: bool,
    /// #715: the folder of the log files; `None` = the config file's folder (else the working folder), see `logfile::folder`
    pub log_dir: Option<PathBuf>,
    /// #715: days a zipped daily log is kept; 0 = for ever
    pub log_keep: u32,
    /// TCP port of the web interface (#414); 0 = off
    pub web_port: u16,
    /// where the web interface listens: localhost unless the owner says otherwise
    pub web_bind: IpAddr,
    /// the web interface's admin token; empty = status only
    pub web_token: String,
    /// the web interface's accounts file (#566, `users`); `None` = no accounts
    pub web_users: Option<PathBuf>,
    /// the reverse proxy in front of the web interface (#566): `X-Forwarded-For` is believed from this address only
    pub web_proxy: Option<IpAddr>,
    /// the names besides IP addresses and `localhost` the web page may be opened under (#568), lower case, no trailing dot
    pub web_hosts: Vec<String>,
    /// this is a development server: its web page shows the blue dev icon (`WebDev`)
    pub web_dev: bool,
    pub server: ServerConfig,
    /// the folder of the config file while it is read: a relative path in it is meant from there
    base: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            port: DEFAULT_PORT,
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            log: LogLevel::Normal,
            log_files: true,
            log_dir: None,
            log_keep: LOG_KEEP_DAYS,
            web_port: 0,
            web_bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            web_token: String::new(),
            web_users: None,
            web_proxy: None,
            web_hosts: Vec::new(),
            web_dev: false,
            server: ServerConfig::default(),
            base: None,
        }
    }
}

/// An error in a config file: the line (from 1) and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ConfigError {}

/// What the web page's Server Settings (#634) may do with a key while the server runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// changed in the file and in the running server at once (`server::LiveConfig`)
    Live,
    /// changed in the file; the server takes it at its next start
    Restart,
    /// shown, not changed from the page: a file or folder, where the server listens, or the web interface's own
    /// keys (a browser must not be able to point the server's writes elsewhere or lock its owner out)
    ReadOnly,
}

impl Edit {
    /// The word the page shows.
    pub fn word(self) -> &'static str {
        match self {
            Edit::Live => "live",
            Edit::Restart => "restart",
            Edit::ReadOnly => "read-only",
        }
    }
}

/// One key: its name as the file spells it, what it does to the settings and how it reads back.
struct Key {
    name: &'static str,
    /// `Motd`, `WebToken`, `WebProxy`, `WebHosts` and the files and folders can be turned off by an empty value; every other key
    /// needs one
    may_be_empty: bool,
    edit: Edit,
    set: fn(&mut Settings, &str) -> Result<(), String>,
    /// the value as the file spells it (what `set` takes back); `WebToken` gives only whether one is set
    get: fn(&Settings) -> String,
}

/// A whole number from `lo` to `hi`.
fn whole(v: &str, lo: u64, hi: u64) -> Result<u64, String> {
    match v.parse::<u64>() {
        Ok(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("\"{v}\" is not a whole number from {lo} to {hi}")),
    }
}

/// Seconds, with a fraction if wanted, from `lo` to `hi`; the answer is in milliseconds.
fn seconds(v: &str, lo: u32, hi: u32) -> Result<u64, String> {
    match v.parse::<f64>() {
        Ok(s) if s.is_finite() && (f64::from(lo)..=f64::from(hi)).contains(&s) => Ok((s * 1000.0).round() as u64),
        _ => Err(format!("\"{v}\" is not a number of seconds from {lo} to {hi}")),
    }
}

/// `On` or `Off` (also yes / no, true / false, 1 / 0).
fn on_off(v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "yes" | "true" | "1" => Ok(true),
        "off" | "no" | "false" | "0" => Ok(false),
        _ => Err(format!("\"{v}\" is not On or Off")),
    }
}

/// Track or car numbers from 1 to `max`, separated by spaces or commas: at least one, each once (in the order given).
fn numbers(v: &str, max: u8) -> Result<Vec<u8>, String> {
    let mut list = Vec::new();
    for n in v.split([' ', ',', '\t']).filter(|n| !n.is_empty()) {
        let k = whole(n, 1, u64::from(max))? as u8;
        if !list.contains(&k) {
            list.push(k);
        }
    }
    if list.is_empty() {
        return Err(format!("\"{v}\" names none (numbers from 1 to {max}, separated by spaces or commas)"));
    }
    Ok(list)
}

/// A line of text as the protocol carries it (`wire::clean`), at most `max` characters.
fn text(v: &str, max: usize) -> Result<String, String> {
    let t = clean(v, usize::MAX);
    match t.chars().count() {
        n if n > max => Err(format!("{n} characters; at most {max}")),
        _ => Ok(t),
    }
}

/// A file or folder named by a key: `None` when the value is empty. A relative path in the config file is meant
/// from the file's folder; one on the command line from the working folder.
fn path(s: &Settings, v: &str) -> Option<PathBuf> {
    let path = PathBuf::from(v);
    (!v.is_empty()).then(|| match &s.base {
        Some(base) if path.is_relative() => base.join(&path),
        _ => path,
    })
}

/// Milliseconds as the file's seconds: `30`, `12.5`.
fn secs(ms: u64) -> String {
    format!("{}", ms as f64 / 1000.0)
}

fn on_off_word(on: bool) -> String {
    (if on { "On" } else { "Off" }).to_owned()
}

/// Track or car numbers as `numbers` takes them back.
fn list(v: &[u8]) -> String {
    v.iter().map(u8::to_string).collect::<Vec<_>>().join(" ")
}

fn path_text(p: &Option<PathBuf>) -> String {
    p.as_deref().map(|p| p.display().to_string()).unwrap_or_default()
}

fn opt_text<T: fmt::Display>(v: &Option<T>) -> String {
    v.as_ref().map(T::to_string).unwrap_or_default()
}

/// The keys. One table drives the file, the flags, the unknown-key message, the web page's Server Settings and the
/// tests.
const KEYS: &[Key] = &[
    Key { name: "Port", may_be_empty: false, edit: Edit::ReadOnly, set: |s, v| { s.port = whole(v, 0, 65_535)? as u16; Ok(()) }, get: |s| s.port.to_string() },
    Key {
        name: "Bind",
        may_be_empty: false,
        edit: Edit::ReadOnly,
        set: |s, v| {
            s.bind = v.parse().map_err(|_| format!("\"{v}\" is not an IP address (0.0.0.0 = every IPv4 interface, :: = every IPv6 one)"))?;
            Ok(())
        },
        get: |s| s.bind.to_string(),
    },
    Key { name: "Name", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.name = text(v, SERVER_NAME_CHARS)?; Ok(()) }, get: |s| s.server.name.clone() },
    Key { name: "Motd", may_be_empty: true, edit: Edit::Live, set: |s, v| { s.server.motd = text(v, CHAT_CHARS)?; Ok(()) }, get: |s| s.server.motd.clone() },
    Key { name: "MaxSessions", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.max_sessions = whole(v, 1, 1000)? as usize; Ok(()) }, get: |s| s.server.max_sessions.to_string() },
    Key { name: "MaxClients", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.max_clients = whole(v, 1, 1024)? as usize; Ok(()) }, get: |s| s.server.max_clients.to_string() },
    Key { name: "MaxPerAddress", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.limits.max_per_addr = whole(v, 1, 64)? as usize; Ok(()) }, get: |s| s.server.limits.max_per_addr.to_string() },
    Key {
        name: "LogLevel",
        may_be_empty: false,
        // the log closures of the program and of the web interface hold a copy of the level
        edit: Edit::Restart,
        set: |s, v| {
            s.log = match v.to_ascii_lowercase().as_str() {
                "quiet" => LogLevel::Quiet,
                "normal" => LogLevel::Normal,
                "verbose" => LogLevel::Verbose,
                _ => return Err(format!("\"{v}\" is not quiet, normal or verbose")),
            };
            Ok(())
        },
        get: |s| match s.log {
            LogLevel::Quiet => "quiet",
            LogLevel::Normal => "normal",
            LogLevel::Verbose => "verbose",
        }
        .to_owned(),
    },
    Key { name: "LogStats", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.stats_ms = seconds(v, 0, 3600)?; Ok(()) }, get: |s| secs(s.server.stats_ms) },
    Key { name: "LogFiles", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.log_files = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.log_files) },
    Key { name: "LogDir", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.log_dir = path(s, v); Ok(()) }, get: |s| path_text(&s.log_dir) },
    Key { name: "LogKeep", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.log_keep = whole(v, 0, 3650)? as u32; Ok(()) }, get: |s| s.log_keep.to_string() },
    // #715: a room takes it when it is made, a weekly run when it starts: live for new ones
    Key { name: "Telemetry", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.telemetry = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.telemetry) },
    Key { name: "BanFile", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.ban_file = path(s, v); Ok(()) }, get: |s| path_text(&s.server.ban_file) },
    Key { name: "WebPort", may_be_empty: false, edit: Edit::ReadOnly, set: |s, v| { s.web_port = whole(v, 0, 65_535)? as u16; Ok(()) }, get: |s| s.web_port.to_string() },
    Key {
        name: "WebBind",
        may_be_empty: false,
        edit: Edit::ReadOnly,
        set: |s, v| {
            s.web_bind = v.parse().map_err(|_| format!("\"{v}\" is not an IP address (127.0.0.1 = this machine only)"))?;
            Ok(())
        },
        get: |s| s.web_bind.to_string(),
    },
    Key {
        name: "WebToken",
        may_be_empty: true,
        edit: Edit::ReadOnly,
        set: |s, v| {
            if let Some(why) = (!v.is_empty()).then(|| token_problem(v)).flatten() {
                return Err(why);
            }
            s.web_token = v.to_owned();
            Ok(())
        },
        // never the token itself: what this gives goes to a web page
        get: |s| (if s.web_token.is_empty() { "" } else { "set" }).to_owned(),
    },
    Key { name: "WebUsers", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.web_users = path(s, v); Ok(()) }, get: |s| path_text(&s.web_users) },
    Key {
        name: "WebProxy",
        may_be_empty: true,
        edit: Edit::ReadOnly,
        set: |s, v| {
            s.web_proxy = match v {
                "" => None,
                _ => Some(v.parse().map_err(|_| format!("\"{v}\" is not an IP address (the address the reverse proxy connects from, 127.0.0.1 for one on this machine)"))?),
            };
            Ok(())
        },
        get: |s| opt_text(&s.web_proxy),
    },
    Key {
        name: "WebHosts",
        may_be_empty: true,
        edit: Edit::ReadOnly,
        set: |s, v| {
            let mut names = Vec::new();
            for n in v.split([' ', ',', '\t']).filter(|n| !n.is_empty()) {
                let n = n.strip_suffix('.').unwrap_or(n);
                if n.is_empty() || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') {
                    return Err(format!("\"{n}\" is not a name (letters, digits, - and . only, no port; names are separated by spaces or commas)"));
                }
                let n = n.to_ascii_lowercase();
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            s.web_hosts = names;
            Ok(())
        },
        get: |s| s.web_hosts.join(" "),
    },
    Key { name: "WebDev", may_be_empty: false, edit: Edit::ReadOnly, set: |s, v| { s.web_dev = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.web_dev) },
    Key { name: "SeatTimeout", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.seat_ms = seconds(v, 5, 30)?; Ok(()) }, get: |s| secs(s.server.seat_ms) },
    Key { name: "RejoinTimeout", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.rejoin_ms = seconds(v, 30, 300)?; Ok(()) }, get: |s| secs(s.server.rejoin_ms) },
    // the timing and the recording rules are copied into a room when it is made: live for new rooms
    Key { name: "ReadyDelay", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.timing.ready_delay_ms = seconds(v, 0, 60)?; Ok(()) }, get: |s| secs(s.server.timing.ready_delay_ms) },
    Key { name: "LoadTimeout", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.timing.load_timeout_ms = seconds(v, 5, 600)?; Ok(()) }, get: |s| secs(s.server.timing.load_timeout_ms) },
    Key { name: "StartLead", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.timing.start_lead_ms = seconds(v, 0, 120)?; Ok(()) }, get: |s| secs(s.server.timing.start_lead_ms) },
    Key { name: "FinishTimeout", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.timing.finish_timeout_ms = seconds(v, 5, 3600)?; Ok(()) }, get: |s| secs(s.server.timing.finish_timeout_ms) },
    Key { name: "MinLap", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.timing.min_lap_ms = seconds(v, 0, 600)?; Ok(()) }, get: |s| secs(s.server.timing.min_lap_ms) },
    Key { name: "Record", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.record.on = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.record.on) },
    Key { name: "RecordMaxMb", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.record.max_bytes = (whole(v, 1, 256)? as usize) << 20; Ok(()) }, get: |s| (s.server.record.max_bytes >> 20).to_string() },
    Key { name: "RecordDir", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.record_dir = path(s, v); Ok(()) }, get: |s| path_text(&s.server.record_dir) },
    // the archive's writer takes it at the start
    Key { name: "RecordKeep", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.record_keep = whole(v, 1, 1000)? as usize; Ok(()) }, get: |s| s.server.record_keep.to_string() },
    Key { name: "TapeRate", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.tape_rate = whole(v, 16, 100_000)? as u32 * 1024; Ok(()) }, get: |s| (s.server.tape_rate / 1024).to_string() },
    // the weekly challenge (#578): `Daily::new` takes a copy of these at the start
    Key { name: "Daily", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.on = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.daily.on) },
    Key { name: "DailyTracks", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.tracks = numbers(v, TRACK_MAX)?; Ok(()) }, get: |s| list(&s.server.daily.tracks) },
    Key { name: "DailyCars", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.cars = numbers(v, CAR_MAX)?; Ok(()) }, get: |s| list(&s.server.daily.cars) },
    Key { name: "DailyRain", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.rain = whole(v, 0, 100)? as u8; Ok(()) }, get: |s| s.server.daily.rain.to_string() },
    Key { name: "DailyAttempts", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.attempts = whole(v, 1, 50)? as u32; Ok(()) }, get: |s| s.server.daily.attempts.to_string() },
    Key { name: "DailyBank", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.bank = whole(v, 1, 350)? as u32; Ok(()) }, get: |s| s.server.daily.bank.to_string() },
    Key { name: "DailyBlind", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.blind = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.daily.blind) },
    Key { name: "DailyTapeMb", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.tape_bytes = (whole(v, 1, 4096)? as usize) << 20; Ok(()) }, get: |s| (s.server.daily.tape_bytes >> 20).to_string() },
    Key { name: "DailyDir", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.daily.dir = path(s, v); Ok(()) }, get: |s| path_text(&s.server.daily.dir) },
    Key { name: "DailyMax", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.max = whole(v, 1, 1024)? as usize; Ok(()) }, get: |s| s.server.daily.max.to_string() },
    Key { name: "DailyGrace", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.daily.grace_ms = whole(v, 0, 240)? * 60_000; Ok(()) }, get: |s| (s.server.daily.grace_ms / 60_000).to_string() },
    Key { name: "FeedFile", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.daily.feed = path(s, v); Ok(()) }, get: |s| path_text(&s.server.daily.feed) },
    // #865: the connect check needs the register `Server::new` builds at the start
    Key { name: "ReserveNames", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.reserve_names = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.reserve_names) },
    Key { name: "Records", may_be_empty: false, edit: Edit::Restart, set: |s, v| { s.server.records = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.records) },
    Key { name: "RecordsDir", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.records_dir = path(s, v); Ok(()) }, get: |s| path_text(&s.server.records_dir) },
    Key { name: "RecordsTop", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.records_top = whole(v, 1, TOP_MAX as u64)? as usize; Ok(()) }, get: |s| s.server.records_top.to_string() },
    // #835: a room takes `Upload` when it is made; the folder is read at the start
    Key { name: "Upload", may_be_empty: false, edit: Edit::Live, set: |s, v| { s.server.upload = on_off(v)?; Ok(()) }, get: |s| on_off_word(s.server.upload) },
    Key { name: "UploadDir", may_be_empty: true, edit: Edit::ReadOnly, set: |s, v| { s.server.upload_dir = path(s, v); Ok(()) }, get: |s| path_text(&s.server.upload_dir) },
];

/// A key as it is compared: no case, no dashes or underscores (so `--max-sessions` is `MaxSessions`).
fn canon(key: &str) -> String {
    key.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The names of the keys, as the file spells them.
pub fn key_names() -> Vec<&'static str> {
    KEYS.iter().map(|k| k.name).collect()
}

/// `Key value` or `Key = value`: the key ends at the first space, tab or `=`; a value in double quotes loses them.
fn split(line: &str) -> (&str, &str) {
    let (key, rest) = line.split_at(line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len()));
    let rest = rest.trim_start();
    let value = rest.strip_prefix('=').unwrap_or(rest).trim();
    (key, value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value))
}

/// A `Key value` line as the file has it, the key and the value (`split`): what the web page's save sends (#634).
pub fn split_line(line: &str) -> (&str, &str) {
    split(line.trim())
}

impl Settings {
    /// Whether `key` (a key of the file, or a flag) is one of the settings.
    pub fn knows(key: &str) -> bool {
        let want = canon(key);
        KEYS.iter().any(|k| canon(k.name) == want)
    }

    /// A key's name as the file spells it and what the web page may do with it; `None` for an unknown key.
    pub fn key(key: &str) -> Option<(&'static str, Edit)> {
        let want = canon(key);
        KEYS.iter().find(|k| canon(k.name) == want).map(|k| (k.name, k.edit))
    }

    /// A key's value as the file spells it (`WebToken`: only `set` or nothing); `None` for an unknown key.
    pub fn get(&self, key: &str) -> Option<String> {
        let want = canon(key);
        KEYS.iter().find(|k| canon(k.name) == want).map(|k| (k.get)(self))
    }

    /// The `canon` form of a key or flag, to compare names (`--max-sessions` = `MaxSessions`).
    pub fn canon(key: &str) -> String {
        canon(key)
    }

    /// Set one key. The error says what is wrong with the key or its value.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let want = canon(key);
        let Some(k) = KEYS.iter().find(|k| canon(k.name) == want) else {
            return Err(format!("unknown key \"{key}\"; the keys are {}", key_names().join(", ")));
        };
        if value.is_empty() && !k.may_be_empty {
            return Err(format!("{} needs a value", k.name));
        }
        (k.set)(self, value).map_err(|e| format!("{}: {e}", k.name))
    }

    /// What the keys are wrong about together, after the file and the flags: `Daily On` and `ReserveNames On` (#865) need `DailyDir`,
    /// `Records On` needs `RecordsDir` (#816), `Upload On` needs `UploadDir` (#835), and the bank holds at least a day's attempts.
    pub fn check(&self) -> Result<(), String> {
        let d = &self.server.daily;
        if d.on && d.dir.is_none() {
            return Err("Daily On needs DailyDir: the folder where the weekly challenge keeps its players and weeks".into());
        }
        if self.server.reserve_names && d.dir.is_none() {
            return Err("ReserveNames On needs DailyDir: the folder where the server keeps the players' keys and names".into());
        }
        if d.feed.is_some() && !d.on {
            return Err("FeedFile needs Daily On: the feed tells what happens in the weekly challenge".into());
        }
        if self.server.records && self.server.records_dir.is_none() {
            return Err("Records On needs RecordsDir: the folder where the official times are kept".into());
        }
        if self.server.upload && self.server.upload_dir.is_none() {
            return Err("Upload On needs UploadDir: the folder where the race reports wait for the uploader".into());
        }
        if d.bank < d.attempts {
            return Err(format!("DailyBank {} is less than DailyAttempts {}: the bank has to hold at least one day's attempts", d.bank, d.attempts));
        }
        Ok(())
    }

    /// The settings of a config file's text. A relative path in it is meant from `dir`, the file's folder.
    pub fn parse(text: &str, dir: Option<&Path>) -> Result<Settings, ConfigError> {
        let mut s = Settings { base: dir.map(Path::to_path_buf), ..Settings::default() };
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let (line, t) = (i + 1, raw.trim());
            if t.is_empty() || t.starts_with('#') || t.starts_with("//") {
                continue;
            }
            let (key, value) = split(t);
            if let Some(first) = seen.insert(canon(key), line) {
                return Err(ConfigError { line, message: format!("{key} is set twice (line {first} and here)") });
            }
            s.set(key, value).map_err(|message| ConfigError { line, message })?;
        }
        // what the command line sets after this is relative to where the program runs
        s.base = None;
        Ok(s)
    }
}

/// The config file to read: the one asked for, else `motorhead-server.cfg` in the first of `dirs` that has one.
pub fn locate(asked: Option<&Path>, dirs: &[PathBuf]) -> Option<PathBuf> {
    asked.map(Path::to_path_buf).or_else(|| dirs.iter().map(|d| d.join(FILE_NAME)).find(|p| p.is_file()))
}

// ---- the web page's Server Settings (#634) ----

/// The settings file that ships (docs/server/motorhead-server.cfg): its groups and comments are the help the web
/// page shows, so the file and the page say the same.
const EXAMPLE: &str = include_str!("../../../docs/server/motorhead-server.cfg");

/// The line above the keys that the web page adds to a file that did not have them.
const ADDED: &str = "# ---- Set from the web page ----";

/// What the web page shows of a key besides its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub name: &'static str,
    /// the section of the shipped file (`# ---- Timing, in seconds ----`)
    pub group: String,
    /// the comment above the key in the shipped file; paragraphs (`quiet: ...`) are separated by a new line
    pub help: String,
    pub edit: Edit,
    /// the values to choose from; empty = any text that `Settings::set` takes
    pub choices: &'static [&'static str],
}

/// The values a key offers to choose from.
fn choices(name: &str) -> &'static [&'static str] {
    match name {
        "LogLevel" => &["quiet", "normal", "verbose"],
        "LogFiles" | "Record" | "Telemetry" | "Daily" | "DailyBlind" | "ReserveNames" | "Records" | "Upload" => &["On", "Off"],
        _ => &[],
    }
}

/// The group and help of each key (by `canon` name) in the shipped file. A key's help is the comment block right
/// above its line; a key right below another (`DailyCars` under `DailyTracks`) shares the other's. A commented-out
/// key (`# WebToken ...`) counts as its line.
fn example_help() -> HashMap<String, (String, String)> {
    let key_of = |t: &str| {
        let line = t.trim_start_matches('#').trim();
        let (key, _) = split(line);
        (!key.is_empty() && KEYS.iter().any(|k| k.name == key)).then(|| canon(key))
    };
    let mut out = HashMap::new();
    let (mut group, mut block, mut shared) = (String::new(), Vec::<&str>::new(), String::new());
    for raw in EXAMPLE.lines() {
        let t = raw.trim();
        if let Some(g) = t.strip_prefix("# ----").and_then(|g| g.strip_suffix("----")) {
            group = g.trim().to_owned();
            block.clear();
            shared.clear();
        } else if t.is_empty() {
            block.clear();
            shared.clear();
        } else if let Some(key) = key_of(t) {
            if !block.is_empty() {
                let mut help = String::new();
                for line in &block {
                    // a line that starts with `word:` is a paragraph of its own (the log levels)
                    let para = line.split_once(':').is_some_and(|(w, _)| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()));
                    if !help.is_empty() {
                        help.push(if para { '\n' } else { ' ' });
                    }
                    help.push_str(line);
                }
                shared = help;
            }
            out.insert(key, (group.clone(), shared.clone()));
            block.clear();
        } else if t.starts_with('#') {
            block.push(t.trim_start_matches('#').trim());
        }
    }
    out
}

/// Every key as the web page shows it, in the table's order.
pub fn key_info() -> Vec<KeyInfo> {
    let help = example_help();
    KEYS.iter()
        .map(|k| {
            let (group, help) = help.get(&canon(k.name)).cloned().unwrap_or_default();
            KeyInfo { name: k.name, group, help, edit: k.edit, choices: choices(k.name) }
        })
        .collect()
}

/// A value as a line of the file spells it: in double quotes when it is empty, has spaces at an end, or is in
/// quotes itself (which `split` would take off).
fn file_value(v: &str) -> String {
    if v.is_empty() || v != v.trim() || (v.len() >= 2 && v.starts_with('"') && v.ends_with('"')) {
        format!("\"{v}\"")
    } else {
        v.to_owned()
    }
}

/// The text of a config file with `changes` (key, value) made: the line of each key gets the new value (the key
/// spelled as the line had it), every other line stays as it is, comments and the line ends included. A key the file
/// does not have goes at its end, under `ADDED`.
pub fn rewrite(text: &str, changes: &[(&str, String)]) -> String {
    let bom = text.starts_with('\u{feff}');
    let body = text.trim_start_matches('\u{feff}');
    let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let mut done = vec![false; changes.len()];
    let mut out: Vec<String> = Vec::new();
    for raw in body.lines() {
        let t = raw.trim();
        if !(t.is_empty() || t.starts_with('#') || t.starts_with("//")) {
            let (key, _) = split(t);
            if let Some(i) = changes.iter().position(|(k, _)| canon(k) == canon(key)).filter(|&i| !done[i]) {
                out.push(format!("{key} {}", file_value(&changes[i].1)));
                done[i] = true;
                continue;
            }
        }
        out.push(raw.to_owned());
    }
    let missing: Vec<&(&str, String)> = changes.iter().zip(&done).filter(|(_, d)| !**d).map(|(c, _)| c).collect();
    if !missing.is_empty() {
        if !out.iter().any(|l| l.trim() == ADDED) {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(ADDED.to_owned());
        }
        for (k, v) in missing {
            out.push(format!("{k} {}", file_value(v)));
        }
    }
    let mut s = String::from(if bom { "\u{feff}" } else { "" });
    for line in out {
        s.push_str(&line);
        s.push_str(eol);
    }
    s
}

/// Write a config file: readable by the server's user only (it may hold the owner token), whole or not at all
/// (`users::write_private`).
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
    crate::users::write_private(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limit::Limits;
    use crate::session::Timing;

    fn parse(text: &str) -> Settings {
        Settings::parse(text, None).unwrap_or_else(|e| panic!("{e}"))
    }

    fn fails(text: &str) -> ConfigError {
        Settings::parse(text, None).unwrap_err()
    }

    #[test]
    fn nothing_set_is_the_defaults() {
        let s = parse("");
        let d = Settings::default();
        assert_eq!((s.port, s.bind, s.log), (16000, IpAddr::V4(Ipv4Addr::UNSPECIFIED), LogLevel::Normal));
        assert_eq!((s.server.name.as_str(), s.server.motd.as_str(), s.server.ban_file.as_deref()), (d.server.name.as_str(), "", None));
        assert_eq!((s.server.max_sessions, s.server.max_clients, s.server.seat_ms, s.server.rejoin_ms), (32, 128, 30_000, 90_000));
        assert_eq!(s.server.timing, Timing::default());
        assert_eq!(s.server.limits, Limits::default());
    }

    /// #835: `Upload On` without a folder is a start-up error, like `Records On`.
    #[test]
    fn upload_needs_its_folder() {
        let mut s = parse("Upload on");
        assert!(s.check().unwrap_err().starts_with("Upload On needs UploadDir"));
        s.set("UploadDir", "outbox").unwrap();
        assert_eq!(s.check(), Ok(()));
        assert_eq!(parse("").check(), Ok(()));
    }

    #[test]
    fn every_key_sets_its_field() {
        let s = parse(
            "Port 17000\nBind 127.0.0.1\nName Night Shift\nMotd Welcome, drive safe!\nMaxSessions 8\nMaxClients 40\nMaxPerAddress 4\n\
             LogLevel quiet\nBanFile bans.txt\nSeatTimeout 12.5\nRejoinTimeout 120\nReadyDelay 3\nLoadTimeout 90\nStartLead 14\nFinishTimeout 45\nMinLap 0\n\
             Record off\nRecordMaxMb 32\nRecordDir races\nRecordKeep 5\nTapeRate 64\n\
             Daily on\nDailyTracks 2, 4 6,4\nDailyCars 14 1\nDailyRain 60\nDailyAttempts 5\nDailyBank 20\nDailyBlind off\nDailyTapeMb 16\nDailyDir weekly\nDailyMax 12\nDailyGrace 45\nFeedFile feeds/week.txt\nRecords on\nRecordsDir records\nRecordsTop 25\nUpload on\nUploadDir outbox",
        );
        assert_eq!((s.server.records, s.server.records_dir.as_deref(), s.server.records_top), (true, Some(Path::new("records")), 25));
        assert_eq!((s.server.upload, s.server.upload_dir.as_deref()), (true, Some(Path::new("outbox"))));
        assert_eq!(s.server.daily.feed.as_deref(), Some(Path::new("feeds/week.txt")));
        assert_eq!((s.port, s.bind.to_string(), s.log), (17000, "127.0.0.1".into(), LogLevel::Quiet));
        let c = &s.server;
        assert_eq!((c.name.as_str(), c.motd.as_str()), ("Night Shift", "Welcome, drive safe!"));
        assert_eq!((c.max_sessions, c.max_clients, c.limits.max_per_addr), (8, 40, 4));
        assert_eq!(c.ban_file.as_deref(), Some(Path::new("bans.txt")));
        assert_eq!((c.seat_ms, c.rejoin_ms), (12_500, 120_000));
        let t = &c.timing;
        assert_eq!((t.ready_delay_ms, t.load_timeout_ms, t.start_lead_ms, t.finish_timeout_ms, t.min_lap_ms), (3000, 90_000, 14_000, 45_000, 0));
        assert_eq!((c.record.on, c.record.max_bytes, c.tape_rate), (false, 32 << 20, 64 * 1024));
        assert_eq!((c.record_dir.as_deref(), c.record_keep), (Some(Path::new("races")), 5));
        let d = &c.daily;
        assert_eq!((d.on, &d.tracks[..], &d.cars[..], d.attempts, d.bank, d.blind), (true, &[2, 4, 6][..], &[14, 1][..], 5, 20, false));
        assert_eq!((d.tape_bytes, d.dir.as_deref(), d.max, d.grace_ms, d.rain), (16 << 20, Some(Path::new("weekly")), 12, 45 * 60_000, 60));
        assert_eq!(s.check(), Ok(()));
        // nothing else changed
        assert_eq!((t.race_timeout_ms, c.limits.conn), (Timing::default().race_timeout_ms, Limits::default().conn));
    }

    #[test]
    fn the_file_syntax() {
        let s = parse(
            "\u{feff}# a comment\r\n\r\n   // another\r\n  port   17001  \r\nMOTD = Visit https://example.org/racing // not a comment\r\nName \"Quoted name\"\r\nbind=::1\r\nmax_sessions 3\r\n",
        );
        assert_eq!(s.port, 17001);
        // nothing is cut off the end of a line: a web address survives
        assert_eq!(s.server.motd, "Visit https://example.org/racing // not a comment");
        assert_eq!(s.server.name, "Quoted name");
        assert_eq!(s.bind, "::1".parse::<IpAddr>().unwrap());
        assert_eq!(s.server.max_sessions, 3);
        // `Motd` and `BanFile` can be switched off again
        let s = parse("Motd\nBanFile \"\"");
        assert_eq!((s.server.motd.as_str(), s.server.ban_file), ("", None));
    }

    #[test]
    fn a_relative_ban_file_is_meant_from_the_files_folder() {
        let s = Settings::parse("BanFile bans.txt", Some(Path::new("/etc/motorhead-server"))).unwrap();
        assert_eq!(s.server.ban_file.as_deref(), Some(Path::new("/etc/motorhead-server/bans.txt")));
        let abs = if cfg!(windows) { "C:\\data\\bans.txt" } else { "/var/lib/mh/bans.txt" };
        let s = Settings::parse(&format!("BanFile {abs}"), Some(Path::new("/etc/x"))).unwrap();
        assert_eq!(s.server.ban_file.as_deref(), Some(Path::new(abs)));
        // after the file, the command line is relative to the working folder
        let mut s = Settings::parse("", Some(Path::new("/etc/x"))).unwrap();
        s.set("--ban-file", "mine.txt").unwrap();
        assert_eq!(s.server.ban_file.as_deref(), Some(Path::new("mine.txt")));
        // the race archive likewise (#563)
        let s = Settings::parse("RecordDir races", Some(Path::new("/etc/motorhead-server"))).unwrap();
        assert_eq!(s.server.record_dir.as_deref(), Some(Path::new("/etc/motorhead-server/races")));
        assert_eq!(Settings::parse("RecordDir \"\"", None).unwrap().server.record_dir, None);
        // and the web accounts (#566)
        let s = Settings::parse("WebUsers users.txt", Some(Path::new("/etc/motorhead-server"))).unwrap();
        assert_eq!(s.web_users.as_deref(), Some(Path::new("/etc/motorhead-server/users.txt")));
        let mut s = Settings::parse("WebUsers users.txt", None).unwrap();
        assert_eq!(s.web_users.as_deref(), Some(Path::new("users.txt")));
        s.set("--web-users", "").unwrap();
        assert_eq!(s.web_users, None);
    }

    #[test]
    fn flags_are_the_keys_and_win_over_the_file() {
        let mut s = parse("Port 17000\nMaxSessions 8\nLogLevel quiet");
        for (flag, value) in [("--port", "17002"), ("--max-sessions", "9"), ("--log-level", "VERBOSE"), ("--finish-timeout", "30"), ("--seat-timeout", "20")] {
            s.set(flag, value).unwrap_or_else(|e| panic!("{flag}: {e}"));
        }
        assert_eq!((s.port, s.server.max_sessions, s.log), (17002, 9, LogLevel::Verbose));
        assert_eq!((s.server.timing.finish_timeout_ms, s.server.seat_ms), (30_000, 20_000));
        assert!(Settings::knows("--max-per-address") && Settings::knows("ban_file") && !Settings::knows("--verbose"));
    }

    #[test]
    fn telemetry_is_on_unless_switched_off() {
        let mut s = parse("");
        assert!(s.server.telemetry && s.get("Telemetry").as_deref() == Some("On"));
        s.set("Telemetry", "off").unwrap();
        assert!(!s.server.telemetry && s.get("Telemetry").as_deref() == Some("Off"));
        assert!(!parse("Telemetry Off").server.telemetry);
        assert_eq!(Settings::key("--telemetry"), Some(("Telemetry", Edit::Live)));
    }

    #[test]
    fn every_key_is_known_and_the_names_are_unique() {
        let names = key_names();
        assert_eq!(names.len(), 51);
        for n in &names {
            assert!(Settings::knows(n), "{n}");
            assert_eq!(names.iter().filter(|m| canon(m) == canon(n)).count(), 1, "{n} twice");
        }
    }

    #[test]
    fn the_web_interface_is_off_and_local_by_default() {
        let s = parse("");
        assert_eq!((s.web_port, s.web_bind, s.web_token.as_str(), s.web_users.as_deref(), s.web_proxy), (0, IpAddr::V4(Ipv4Addr::LOCALHOST), "", None, None));
        let s = parse("WebPort 16080\nWebBind 0.0.0.0\nWebToken 0123456789abcdef-XYZ");
        assert_eq!((s.web_port, s.web_bind.to_string(), s.web_token.as_str()), (16080, "0.0.0.0".into(), "0123456789abcdef-XYZ"));
        assert_eq!(parse("WebToken \"\"").web_token, "");
        assert_eq!(fails("WebToken secret").to_string(), "line 1: WebToken: 6 characters; 16 to 128");
        // a token in the form of a sign-in key would never be compared (#566)
        assert!(fails("WebToken mhs_0123456789abcdef").message.contains("mhs_"));
        // the reverse proxy whose X-Forwarded-For is believed: an address, or none
        assert_eq!(parse("WebProxy 127.0.0.1").web_proxy, Some(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert_eq!(parse("WebProxy ::1").web_proxy, Some("::1".parse().unwrap()));
        assert_eq!(parse("WebProxy").web_proxy, None);
        let mut s = parse("WebProxy 10.0.0.2");
        s.set("--web-proxy", "").unwrap();
        assert_eq!(s.web_proxy, None);
        assert!(fails("WebProxy localhost").message.starts_with("WebProxy: \"localhost\" is not an IP address"));
        assert_eq!(fails("WebProxy 10.0.0.0/8").line, 1);
        // the names the page may be opened under besides addresses and localhost
        assert_eq!(parse("").web_hosts, Vec::<String>::new());
        assert_eq!(parse("WebHosts Status.Example.org, other.example.org. status.example.org").web_hosts, ["status.example.org", "other.example.org"]);
        assert_eq!(parse("WebHosts").web_hosts, Vec::<String>::new());
        let mut s = parse("WebHosts a.example");
        s.set("--web-hosts", "").unwrap();
        assert!(s.web_hosts.is_empty());
        assert!(fails("WebHosts status.example.org:16080").message.starts_with("WebHosts: \"status.example.org:16080\" is not a name"));
        assert_eq!(fails("WebHosts a/b").line, 1);
        assert_eq!(fails("WebHosts .").line, 1);
        assert!(fails("WebToken \"0123456789 abcdef\"").message.contains("no spaces"));
        assert_eq!(fails("WebBind localhost").line, 1);
        assert_eq!(fails("WebPort 65536").line, 1);
    }

    #[test]
    fn errors_name_the_line() {
        let e = fails("Port 16000\n\nProt 1\n");
        assert_eq!(e.line, 3);
        assert!(e.message.starts_with("unknown key \"Prot\"; the keys are Port, Bind, Name, Motd, "), "{e}");
        assert_eq!(fails("Name Hi\nName Ho").to_string(), "line 2: Name is set twice (line 1 and here)");
        assert_eq!(fails("name Hi\nNAME Ho").line, 2);
        assert_eq!(fails("# x\nPort").to_string(), "line 2: Port needs a value");
        assert_eq!(fails("Port 70000").to_string(), "line 1: Port: \"70000\" is not a whole number from 0 to 65535");
        assert_eq!(fails("Port sixteen").line, 1);
        assert_eq!(fails("Bind not-an-ip").line, 1);
        assert_eq!(fails("LogLevel chatty").to_string(), "line 1: LogLevel: \"chatty\" is not quiet, normal or verbose");
        assert_eq!(fails("SeatTimeout 3").to_string(), "line 1: SeatTimeout: \"3\" is not a number of seconds from 5 to 30");
        assert_eq!(fails("SeatTimeout 31").line, 1);
        assert_eq!(fails("ReadyDelay -1").line, 1);
        assert_eq!(fails("ReadyDelay nan").line, 1);
        assert_eq!(fails("MaxClients 0").line, 1);
        assert_eq!(fails("MaxPerAddress 65").line, 1);
        let long = "x".repeat(CHAT_CHARS + 1);
        assert_eq!(fails(&format!("Motd {long}")).message, format!("Motd: {} characters; at most {CHAT_CHARS}", CHAT_CHARS + 1));
        assert!(fails(&format!("Name {}", "n".repeat(SERVER_NAME_CHARS + 1))).message.contains("at most 32"));
        // the longest that fits does
        assert_eq!(parse(&format!("Motd {}", "m".repeat(CHAT_CHARS))).server.motd.len(), CHAT_CHARS);
    }

    /// #578: the weekly challenge is off by default, and on needs a folder and a bank that holds a day.
    #[test]
    fn the_weekly_challenge_keys() {
        let s = parse("");
        let d = &s.server.daily;
        assert_eq!((d.on, d.dir.as_deref(), &d.tracks[..], d.cars.len(), d.attempts, d.bank, d.blind, d.rain), (false, None, &[1, 2, 3, 4, 5, 6, 7, 8][..], 10, 10, 30, true, 25));
        assert_eq!(s.check(), Ok(()));
        assert!(parse("Daily on").check().unwrap_err().starts_with("Daily On needs DailyDir"));
        assert_eq!(parse("Daily on\nDailyDir d").check(), Ok(()));
        assert!(parse("ReserveNames on").check().unwrap_err().starts_with("ReserveNames On needs DailyDir"));
        assert_eq!(parse("ReserveNames on\nDailyDir d").check(), Ok(()));
        assert!(parse("ReserveNames on\nDailyDir d").server.reserve_names && !parse("").server.reserve_names);
        assert!(parse("DailyAttempts 40").check().unwrap_err().starts_with("DailyBank 30 is less than DailyAttempts 40"));
        assert_eq!(parse("DailyAttempts 40\nDailyBank 40").check(), Ok(()));
        // a relative folder is meant from the file's, like RecordDir; empty is none
        assert_eq!(Settings::parse("DailyDir weekly", Some(Path::new("/srv/mh"))).unwrap().server.daily.dir.as_deref(), Some(Path::new("/srv/mh/weekly")));
        assert_eq!(parse("DailyDir").server.daily.dir, None);
        let mut s = parse("");
        s.set("--daily-tracks", "8").unwrap();
        s.set("--daily-grace", "0").unwrap();
        s.set("--daily-rain", "0").unwrap();
        assert_eq!((&s.server.daily.tracks[..], s.server.daily.grace_ms, s.server.daily.rain), (&[8][..], 0, 0));
        for (bad, why) in [
            ("DailyTracks 0", "DailyTracks: \"0\" is not a whole number from 1 to 8"),
            ("DailyTracks 9", "DailyTracks: \"9\" is not a whole number from 1 to 8"),
            ("DailyTracks ,", "DailyTracks: \",\" names none"),
            ("DailyCars 15", "DailyCars: \"15\" is not a whole number from 1 to 14"),
            ("DailyCars 1;2", "DailyCars: \"1;2\" is not"),
            ("DailyRain 101", "DailyRain: \"101\" is not a whole number from 0 to 100"),
            ("DailyRain 12.5", "DailyRain: \"12.5\" is not"),
            ("DailyAttempts 51", "DailyAttempts: \"51\" is not a whole number from 1 to 50"),
            ("DailyBank 0", "DailyBank: \"0\" is not"),
            ("DailyGrace 241", "DailyGrace: \"241\" is not"),
            ("DailyGrace 1.5", "DailyGrace: \"1.5\" is not"),
            ("DailyMax 0", "DailyMax: \"0\" is not"),
            ("DailyTapeMb 4097", "DailyTapeMb: \"4097\" is not"),
            ("Daily maybe", "Daily: \"maybe\" is not On or Off"),
        ] {
            let e = fails(bad);
            assert!(e.message.starts_with(why), "{bad}: {e}");
        }
    }

    /// #634: every key reads back as the file spells it, and `set` takes that back to the same; the token never.
    #[test]
    fn every_key_reads_back_what_it_was_set_to() {
        let full = parse(
            "Port 17000\nBind ::1\nName Night Shift\nMotd Welcome, drive safe!\nMaxSessions 8\nMaxClients 40\nMaxPerAddress 4\n\
             LogLevel quiet\nLogFiles off\nLogDir logs\nLogKeep 30\nBanFile bans.txt\nWebPort 16080\nWebToken 0123456789abcdef-XYZ\nWebUsers u.txt\nWebProxy 127.0.0.1\nWebHosts A.example b.example\n\
             SeatTimeout 12.5\nRejoinTimeout 120\nReadyDelay 3\nLoadTimeout 90\nStartLead 14\nFinishTimeout 45\nMinLap 0\n\
             Record off\nRecordMaxMb 32\nRecordDir races\nRecordKeep 5\nTapeRate 64\n\
             Daily on\nDailyTracks 2, 4 6,4\nDailyCars 14 1\nDailyRain 60\nDailyAttempts 5\nDailyBank 20\nDailyBlind off\nDailyTapeMb 16\nDailyDir weekly\nDailyMax 12\nDailyGrace 45\nFeedFile feeds/week.txt",
        );
        for s in [Settings::default(), full.clone()] {
            for n in key_names().into_iter().filter(|&n| n != "WebToken") {
                let v = s.get(n).unwrap();
                let mut t = s.clone();
                t.set(n, &v).unwrap_or_else(|e| panic!("{n} {v:?}: {e}"));
                assert_eq!(t.get(n).as_deref(), Some(v.as_str()), "{n}");
            }
        }
        let got = |n| full.get(n).unwrap();
        assert_eq!([got("SeatTimeout"), got("RejoinTimeout"), got("MinLap"), got("TapeRate"), got("RecordMaxMb"), got("DailyGrace")], ["12.5", "120", "0", "64", "32", "45"]);
        assert_eq!([got("Record"), got("Daily"), got("LogLevel"), got("DailyTracks"), got("WebHosts"), got("Bind")], ["Off", "On", "quiet", "2 4 6", "a.example b.example", "::1"]);
        assert_eq!((got("WebToken"), Settings::default().get("WebToken").unwrap()), ("set".to_owned(), String::new()));
        assert_eq!(Settings::default().get("RecordDir").as_deref(), Some(""));
        assert_eq!((Settings::default().get("nope"), Settings::key("--max-sessions")), (None, Some(("MaxSessions", Edit::Live))));
    }

    /// #634: what the web page may change, and the help it shows (the shipped file's).
    #[test]
    fn the_web_page_knows_every_key() {
        let info = key_info();
        let count = |e| info.iter().filter(|k| k.edit == e).count();
        assert_eq!((count(Edit::Live), count(Edit::Restart), count(Edit::ReadOnly)), (18, 17, 16));
        for k in &info {
            assert!(!k.group.is_empty() && !k.help.is_empty(), "{} has no group or help", k.name);
            for c in k.choices {
                Settings::default().set(k.name, c).unwrap_or_else(|e| panic!("{}: {e}", k.name));
            }
        }
        let of = |n: &str| info.iter().find(|k| k.name == n).unwrap().clone();
        assert_eq!((of("Port").group.as_str(), of("SeatTimeout").group.as_str()), ("Where it listens", "Timing, in seconds"));
        // #716: the recording and the weekly challenge keys have their own headings, not the Timing one
        assert_eq!(of("MinLap").group, "Timing, in seconds");
        for n in ["Record", "RecordMaxMb", "RecordDir", "RecordKeep", "TapeRate"] {
            assert_eq!(of(n).group, "Race recording", "{n}");
        }
        for n in ["Daily", "DailyTracks", "DailyCars", "DailyRain", "DailyAttempts", "DailyBank", "DailyBlind", "DailyTapeMb", "DailyDir", "DailyMax", "DailyGrace", "FeedFile"] {
            assert_eq!(of(n).group, "Weekly challenge", "{n}");
        }
        assert!(of("Port").help.starts_with("The UDP port the games connect to."), "{}", of("Port").help);
        assert_eq!(of("DailyCars").help, of("DailyTracks").help);
        assert!(of("WebToken").help.starts_with("The admin token"), "{}", of("WebToken").help);
        assert!(of("LogLevel").help.contains("\nnormal: also who connects"), "{}", of("LogLevel").help);
        // the web interface's own keys, the files and folders and where it listens are never changed from the page
        assert_eq!(of("ReserveNames").group, "Player names");
        for n in ["Records", "RecordsDir", "RecordsTop"] {
            assert_eq!(of(n).group, "Records", "{n}");
        }
        for n in ["Upload", "UploadDir"] {
            assert_eq!(of(n).group, "Upload", "{n}");
        }
        for n in ["Port", "Bind", "BanFile", "WebPort", "WebBind", "WebToken", "WebUsers", "WebProxy", "WebHosts", "RecordDir", "DailyDir", "FeedFile", "LogDir", "RecordsDir", "UploadDir"] {
            assert_eq!(of(n).edit, Edit::ReadOnly, "{n}");
        }
    }

    /// #634: a save changes the lines of its keys and nothing else.
    #[test]
    fn rewrite_changes_only_the_lines_of_its_keys() {
        let text = "# Name in a comment stays\n  port 16000\nName = Old\n\n// Motd\nMaxSessions 3\n";
        let out = rewrite(text, &[("Port", "17000".into()), ("Name", "New one".into()), ("Motd", String::new()), ("MaxClients", " x ".into())]);
        assert_eq!(out, "# Name in a comment stays\nport 17000\nName New one\n\n// Motd\nMaxSessions 3\n\n# ---- Set from the web page ----\nMotd \"\"\nMaxClients \" x \"\n");
        // what it wrote reads back
        let s = Settings::parse(&out.replace("MaxClients \" x \"\n", ""), None).unwrap();
        assert_eq!((s.port, s.server.name.as_str(), s.server.motd.as_str()), (17000, "New one", ""));
        // a second save does not add the heading again; CRLF, the BOM and a quoted value are kept
        let again = rewrite(&out, &[("MaxPerAddress", "2".into())]);
        assert_eq!(again.matches(ADDED).count(), 1);
        assert!(again.ends_with("MaxClients \" x \"\nMaxPerAddress 2\n"), "{again}");
        assert_eq!(rewrite("\u{feff}Name a\r\nPort 1\r\n", &[("Name", "\"q\"".into())]), "\u{feff}Name \"\"q\"\"\r\nPort 1\r\n");
        assert_eq!(Settings::parse("Name \"\"q\"\"", None).unwrap().server.name, "\"q\"");
        assert_eq!(rewrite("", &[("Port", "1".into())]), "# ---- Set from the web page ----\nPort 1\n");
    }

    #[test]
    fn locate_asked_then_working_folder_then_program_folder() {
        let tmp = std::env::temp_dir().join(format!("motor-net-config-{}", std::process::id()));
        let (work, prog) = (tmp.join("work"), tmp.join("prog"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&prog).unwrap();
        let dirs = [work.clone(), prog.clone()];
        assert_eq!(locate(None, &dirs), None);
        std::fs::write(prog.join(FILE_NAME), "").unwrap();
        assert_eq!(locate(None, &dirs), Some(prog.join(FILE_NAME)));
        std::fs::write(work.join(FILE_NAME), "").unwrap();
        assert_eq!(locate(None, &dirs), Some(work.join(FILE_NAME)), "the working folder first");
        // what was asked for is used as it is, also when it is not there (reading it is the error)
        assert_eq!(locate(Some(Path::new("/nowhere/x.cfg")), &dirs), Some(PathBuf::from("/nowhere/x.cfg")));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn log_levels_show_what_they_say() {
        let line = |verbose, warn| LogLine { ms: 0, verbose, warn, viewer: false, text: String::new() };
        let (plain, detail, warning) = (line(false, false), line(true, false), line(false, true));
        assert_eq!([LogLevel::Quiet, LogLevel::Normal, LogLevel::Verbose].map(|l| [l.shows(&plain), l.shows(&detail), l.shows(&warning)]), [[false, false, true], [true, false, true], [true, true, true]]);
    }

    /// The config that ships (docs/server/motorhead-server.cfg) is read by this parser and says what the defaults are.
    #[test]
    fn the_example_config_matches_the_defaults() {
        let s = Settings::parse(include_str!("../../../docs/server/motorhead-server.cfg"), None).unwrap_or_else(|e| panic!("the example config: {e}"));
        let d = Settings::default();
        assert_eq!((s.port, s.bind, s.log), (d.port, d.bind, d.log));
        assert_eq!((s.server.max_sessions, s.server.max_clients, s.server.limits), (d.server.max_sessions, d.server.max_clients, d.server.limits));
        assert_eq!((s.server.seat_ms, s.server.timing), (d.server.seat_ms, d.server.timing));
        assert_eq!((s.server.record, s.server.tape_rate), (d.server.record, d.server.tape_rate));
        assert_eq!((&s.server.record_dir, s.server.record_keep), (&d.server.record_dir, d.server.record_keep));
        assert_eq!(s.server.daily, d.server.daily);
        assert_eq!((s.server.records, &s.server.records_dir, s.server.records_top), (d.server.records, &d.server.records_dir, d.server.records_top));
        assert_eq!((s.server.upload, &s.server.upload_dir), (d.server.upload, &d.server.upload_dir));
        assert_eq!((&s.web_token, &s.web_users, s.web_proxy, &s.web_hosts), (&d.web_token, &d.web_users, d.web_proxy, &d.web_hosts));
        // and every key is in it, by name, so that nobody has to look the others up
        let file = include_str!("../../../docs/server/motorhead-server.cfg");
        for n in key_names() {
            assert!(file.lines().any(|l| l.trim_start_matches('#').split_whitespace().next() == Some(n)), "{n} is not in the example config");
        }
    }
}
