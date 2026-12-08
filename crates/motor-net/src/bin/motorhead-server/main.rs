//! motorhead-server: the Motorhead multiplayer server (#7). Headless, one UDP port, no game data.
//! It lists and hosts race sessions, relays the car states between the players of a race and referees the start
//! and the finish (`motor_net::server`).
//!
//! Usage: motorhead-server [--config FILE] [--port N] [--bind IP] [--name TEXT] [--motd TEXT]
//!                         [--max-sessions N] [--max-clients N] [--max-per-address N] [--ban-file FILE]
//!                         [--log-level quiet|normal|verbose] [--log-stats S] [--log-files on|off] [--log-dir DIR] [--log-keep DAYS]
//!                         [--seat-timeout S] [--rejoin-timeout S]
//!                         [--ready-delay S] [--load-timeout S] [--start-lead S] [--finish-timeout S] [--min-lap S]
//!                         [--web-port N] [--web-bind IP] [--web-token TEXT] [--web-users FILE] [--web-proxy IP] [--web-hosts NAMES]
//!                         [--record on|off] [--record-max-mb N] [--record-dir DIR] [--record-keep N] [--tape-rate KB]
//!                         [--daily on|off] [--daily-dir DIR] [--daily-tracks N,..] [--daily-cars N,..] [--daily-rain PCT]
//!                         [--daily-attempts N] [--daily-bank N] [--daily-blind on|off] [--daily-tape-mb N] [--daily-max N]
//!                         [--daily-grace MIN]
//!                         [--verbose] [--version]
//!
//! The settings are the keys of `motorhead-server.cfg` (`motor_net::config`; the guide is docs/server.md): the
//! file is `--config FILE`, else `motorhead-server.cfg` in the working folder, else next to the program, else there
//! is none. A flag is a key in lower case with dashes (`--max-sessions` is `MaxSessions`) and wins over the file.
//! `--verbose` is `--log-level verbose`.
//!
//! The log goes to stderr and, with `LogFiles` (on), into a file per UTC day beside the settings file, zipped after
//! midnight (`motor_net::logfile`, #715). Commands on stdin: status, kick ID, close ID, ban IP, unban IP, say TEXT, motd [TEXT], daily ..., records strike NAME, help, quit.
//! With `WebPort` set, the status and the same commands (all but `quit`: the page's Console, #817) are also a web interface (`motor_net::web`, #414), for the
//! owner's `WebToken` and for the accounts of `WebUsers` by their roles (#566).
//! Without a console (a service) it runs until it is stopped. Ctrl-C, SIGTERM, SIGHUP and closing the console
//! window stop it too, after the players have been told that the server is closing.

mod signals;

use std::io::BufRead;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use motor_net::{archive, bans, daily, records, users};
use motor_net::logfile::{self, LogFiles};
use motor_net::config::{self, LogLevel, Settings};
use motor_net::proto::PROTO;
use motor_net::server::{spawn, Admin, LogLine, ServerHandle};
use motor_net::web::{SettingsFile, WebConfig};

const USAGE: &str = "usage: motorhead-server [--config FILE] [--port N] [--bind IP] [--name TEXT] [--motd TEXT] [--max-sessions N]\n                        [--max-clients N] [--max-per-address N] [--ban-file FILE] [--log-level quiet|normal|verbose]\n                        [--log-stats S] [--log-files on|off] [--log-dir DIR] [--log-keep DAYS] [--seat-timeout S] [--rejoin-timeout S] [--ready-delay S] [--load-timeout S] [--start-lead S] [--finish-timeout S]\n                        [--min-lap S] [--web-port N] [--web-bind IP] [--web-token TEXT] [--web-users FILE] [--web-proxy IP] [--web-hosts NAMES]\n                        [--record on|off] [--record-max-mb N] [--record-dir DIR] [--record-keep N] [--tape-rate KB]\n                        [--daily on|off] [--daily-dir DIR] [--daily-tracks N,..] [--daily-cars N,..] [--daily-rain PCT] [--daily-attempts N] [--daily-bank N]\n                        [--daily-blind on|off] [--daily-tape-mb N] [--daily-max N] [--daily-grace MIN]\n                        [--records on|off] [--records-dir DIR] [--records-top N] [--verbose] [--version]";
const COMMANDS: &str = "commands: status | kick ID | close ID | ban IP | unban IP | say TEXT | motd [TEXT] | daily [strike NAME | replay NAME | reroll | pin ID | unpin | release NAME] | name codes | name move NAME CODE | name release NAME | records strike NAME | quit   (ids as status shows them)";

/// A mistake in what the program was told: said, with the usage, and no start (exit 2).
fn fail(text: &str) -> ! {
    eprintln!("motorhead-server: {text}\n{USAGE}");
    std::process::exit(2);
}

/// A settings problem (exit 2) or a start that cannot happen (exit 1): said, and no start.
fn die(code: i32, text: &str) -> ! {
    eprintln!("motorhead-server: {text}");
    std::process::exit(code);
}

/// The daily log files (#715), once they are open: `say` writes to them too.
static FILES: OnceLock<Arc<LogFiles>> = OnceLock::new();

/// One stamped line of the log: stderr and the day's file.
fn emit(text: &str) {
    let now = SystemTime::now();
    let (y, m, d, hh, mm, ss) = archive::utc(archive::unix(now));
    let line = format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} {text}");
    eprintln!("{line}");
    if let Some(files) = FILES.get() {
        files.write(archive::unix(now), &line);
    }
}

macro_rules! say {
    ($($arg:tt)*) => { emit(&format!($($arg)*)) };
}

/// The folder of the program, where its config file may be.
fn program_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// The settings: the config file (asked for, or found), then the flags over it. Also the keys the flags set
/// (`Settings::canon`, for the web page's Server Settings, #634).
fn settings() -> (Settings, Option<PathBuf>, Vec<String>) {
    let mut asked: Option<PathBuf> = None;
    let mut flags: Vec<(String, String)> = Vec::new();
    let mut verbose = false;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--version" => {
                println!("motorhead-server {} (protocol {PROTO})", motor_version::DISPLAY);
                std::process::exit(0);
            }
            "--help" | "-h" => {
                println!("{USAGE}\n{COMMANDS}\nkeys of the config file: {}", config::key_names().join(", "));
                std::process::exit(0);
            }
            "--verbose" | "-v" => verbose = true,
            "--config" => asked = Some(args.next().unwrap_or_else(|| fail("--config needs a file name")).into()),
            f if f.starts_with("--") && Settings::knows(f) => {
                let value = args.next().unwrap_or_else(|| fail(&format!("{f} needs a value")));
                flags.push((flag, value));
            }
            _ => fail(&format!("unknown option {flag}")),
        }
    }
    let dirs: Vec<PathBuf> = std::env::current_dir().ok().into_iter().chain(program_dir()).collect();
    let file = config::locate(asked.as_deref(), &dirs);
    let mut settings = match &file {
        Some(path) => {
            let text = std::fs::read_to_string(path).unwrap_or_else(|e| die(2, &format!("cannot read {}: {e}", path.display())));
            Settings::parse(&text, path.parent()).unwrap_or_else(|e| die(2, &format!("{}: {e}", path.display())))
        }
        None => Settings::default(),
    };
    let mut from_flags: Vec<String> = flags.iter().map(|(f, _)| Settings::canon(f)).collect();
    for (flag, value) in flags {
        settings.set(&flag, &value).unwrap_or_else(|e| die(2, &format!("{flag}: {e}")));
    }
    if verbose {
        settings.log = LogLevel::Verbose;
        from_flags.push(Settings::canon("LogLevel"));
    }
    settings.check().unwrap_or_else(|e| die(2, &e));
    (settings, file, from_flags)
}

/// Read the ban file, and write it back at once: a file that cannot be written is found out now, not at the first ban.
fn load_bans(settings: &mut Settings) -> Option<(usize, PathBuf)> {
    let path = settings.server.ban_file.clone()?;
    settings.server.bans = bans::load(&path).unwrap_or_else(|e| die(1, &format!("cannot read the ban file: {e}")));
    bans::save(&path, &settings.server.bans).unwrap_or_else(|e| die(1, &format!("cannot write the ban file {}: {e}", path.display())));
    Some((settings.server.bans.len(), path))
}

/// Read the web accounts file and write it back at once, like the ban file (#566): the people who may sign in to the
/// web interface.
fn load_users(settings: &Settings) -> Option<Arc<users::Users>> {
    let path = settings.web_users.as_deref()?;
    Some(Arc::new(users::Users::open(path).unwrap_or_else(|e| die(1, &format!("cannot use the web accounts file: {e}")))))
}

/// Lines typed on the console, from a thread of its own so that the main loop can watch for a signal too. The
/// channel closes when the input does.
fn console() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("console".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if line.map_or(true, |l| tx.send(l).is_err()) {
                break;
            }
        }
    });
    if spawned.is_err() {
        say!("no console: cannot start its thread");
    }
    rx
}

/// One console command. `true` = quit.
fn command(server: &ServerHandle, line: &str) -> bool {
    let line = line.trim();
    let done = match line {
        "" => return false,
        "status" => {
            println!("{}", server.snapshot());
            return false;
        }
        "help" | "?" => {
            println!("{COMMANDS}");
            return false;
        }
        "quit" | "exit" => return true,
        // the rest are the operator's commands, the same as the web interface's
        _ => match Admin::parse(line) {
            Ok(cmd) => server.admin(cmd),
            Err(e) if e.starts_with("unknown command") => Err(format!("unknown command \"{line}\"; {COMMANDS}")),
            Err(e) => Err(e),
        },
    };
    // what was done is in the log
    if let Err(e) = done {
        println!("error: {e}");
    }
    false
}

/// The exit status of a server whose thread died (#672). Not 1 or 2: the systemd unit does not restart those.
const EXIT_DIED: i32 = 3;

/// #672: a panic in any thread is a stamped line in the log (the default hook's text has no time and would be the only
/// trace of a thread that died while the program went on waiting for a signal).
fn panic_log() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let at = info.location().map_or_else(String::new, |l| format!(" at {}:{}", l.file(), l.line()));
        let what = info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        say!("FATAL: thread '{}' panicked{at}: {what}", thread.name().unwrap_or("?"));
    }));
}

fn main() {
    panic_log();
    signals::install();
    let (mut settings, file, from_flags) = settings();
    // what the web page's Server Settings (#634) shows and changes: the file read, else one the first save makes in
    // the working folder (the first place the next start looks); taken before the bans and the token are moved out
    let settings_file = SettingsFile {
        path: file.clone().unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join(config::FILE_NAME)),
        current: settings.clone(),
        from_flags,
    };
    let bans = load_bans(&mut settings);
    let accounts = load_users(&settings);
    // the log files (#715): a folder that cannot be written is found out now, like the race archive's
    let files = settings.log_files.then(|| {
        let dir = logfile::folder(settings.log_dir.as_deref(), file.as_deref(), &std::env::current_dir().unwrap_or_default());
        LogFiles::open(&dir, settings.log_keep, archive::unix(SystemTime::now()), emit).unwrap_or_else(|e| die(1, &format!("cannot write the log files: {e}")))
    });
    if let Some(files) = &files {
        let _ = FILES.set(Arc::clone(files));
    }
    // the race archive: a folder that cannot be written is found out now, not at the first recorded race
    let races = settings.server.record_dir.clone();
    if let Some(dir) = &races {
        archive::probe(dir).unwrap_or_else(|e| die(1, &format!("cannot write the race archive: {e}")));
    }
    // the weekly challenge (#578) and the reserved names (#865): their folder is read now, and a file in it that cannot be
    // understood stops the start
    let (on, reserve) = (settings.server.daily.on, settings.server.reserve_names);
    if let Some(dir) = settings.server.daily.dir.clone().filter(|_| on || reserve) {
        settings.server.daily_files = daily::store::open(&dir).unwrap_or_else(|e| die(1, &format!("cannot use the weekly challenge's folder: {e}")));
    }
    let weekly = settings.server.daily.dir.clone().filter(|_| on);
    let reserved = settings.server.daily.dir.clone().filter(|_| reserve).map(|dir| (dir, settings.server.daily_files.players.len()));
    // the feed (#784): its folder and file are made now, and the keys of its end read so a restart tells nothing twice
    if let Some(path) = settings.server.daily.feed.clone().filter(|_| settings.server.daily.on) {
        settings.server.daily_files.feed_seen = daily::feed::open(&path).unwrap_or_else(|e| die(1, &format!("cannot use the feed file {}: {e}", path.display())));
    }
    // the records (#816): read now; a folder that cannot be used stops the start, a line that cannot be read is skipped
    let records = settings.server.records_dir.clone().filter(|_| settings.server.records);
    let records = records.map(|dir| {
        let (board, bad) = records::open(&dir).unwrap_or_else(|e| die(1, &format!("cannot use the records' folder: {e}")));
        settings.server.records_board = board;
        (dir, bad)
    });
    // the upload (#835): its outbox is made now, so a folder that cannot be written stops the start, not the first race
    let outbox = settings.server.upload_dir.clone().filter(|_| settings.server.upload);
    if let Some(dir) = &outbox {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| die(1, &format!("cannot use the upload folder {}: {e}", dir.display())));
    }
    let weekly = weekly.map(|dir| (dir, settings.server.daily_files.players.len(), settings.server.daily_files.weeks.last().map(|w| (w.week, w.track, w.car))));
    let (bind, level, keep_logs) = (SocketAddr::new(settings.bind, settings.port), settings.log, settings.log_keep);
    let (name, sessions, clients, keep) = (settings.server.name.clone(), settings.server.max_sessions, settings.server.max_clients, settings.server.record_keep);
    let web = (settings.web_port != 0).then(|| WebConfig { bind: SocketAddr::new(settings.web_bind, settings.web_port), token: std::mem::take(&mut settings.web_token), log: level, record_dir: settings.server.record_dir.clone(), users: accounts.clone(), cost: users::Cost::LIVE, proxy: settings.web_proxy, hosts: settings.web_hosts.clone(), dev: settings.web_dev, settings: Some(settings_file) });
    let log = move |line: &LogLine| {
        if level.shows(line) {
            say!("{}", line.text);
        }
    };
    let mut server = spawn(bind, settings.server, log).unwrap_or_else(|e| die(1, &format!("cannot listen on {bind}: {e}")));
    say!("motorhead-server {} \"{name}\" listens on UDP {} (protocol {PROTO}; up to {sessions} sessions, {clients} players)", motor_version::DISPLAY, server.addr());
    match &file {
        Some(path) => say!("settings: {}", path.display()),
        None => say!("settings: none found (the defaults and the flags)"),
    }
    if let Some(files) = &files {
        let kept = if keep_logs == 0 { "all zips kept".to_owned() } else { format!("zips kept {keep_logs} days") };
        say!("log files in {} (a file per day, zipped after 00:00 UTC, {kept})", files.dir().display());
        files.housekeep(archive::unix(SystemTime::now()));
    }
    if let Some(cfg) = web {
        let (want, token, signs_in, proxy) = (cfg.bind, !cfg.token.is_empty(), cfg.users.is_some(), cfg.proxy);
        // the log closure only holds the level, so it is a copy that serves the web thread
        let at = server.serve_web(cfg, log).unwrap_or_else(|e| die(1, &format!("cannot serve the web interface on TCP {want}: {e}")));
        let admin = match (token, signs_in) {
            (true, true) => "on: the owner token and the accounts",
            (true, false) => "on",
            (false, true) => "on: the accounts, no WebToken",
            (false, false) => "off: no WebToken",
        };
        say!("web interface on http://{at}/ (admin actions {admin})");
        if let Some(proxy) = proxy {
            say!("web interface: X-Forwarded-For is believed from the proxy at {proxy}");
        }
        if (token || signs_in) && !at.ip().is_loopback() {
            let what = if signs_in { "passwords, sign-in keys and the admin token" } else { "the admin token" };
            say!("WARNING: {what} would cross the network in plain HTTP on {at}; put a TLS proxy or an SSH tunnel in front (docs/server.md)");
        }
    }
    if let Some(dir) = races {
        say!("recorded races kept in {} (the newest {})", dir.display(), keep);
    }
    if let Some((dir, players, last)) = weekly {
        let last = last.map_or_else(|| "no week rolled yet".to_owned(), |(w, t, c)| format!("last rolled {w}: track {t}, car {c}"));
        say!("weekly challenge on: {} ({players} player{}, {last})", dir.display(), if players == 1 { "" } else { "s" });
    }
    if let Some((dir, players)) = reserved {
        say!("names reserved: {} ({players} player{})", dir.join(daily::store::PLAYERS_FILE).display(), if players == 1 { "" } else { "s" });
    }
    if let Some((dir, bad)) = records {
        let skipped = if bad == 0 { String::new() } else { format!(" ({bad} line{} that could not be read skipped)", if bad == 1 { "" } else { "s" }) };
        say!("records on: {}{skipped}", dir.join(records::FILE).display());
    }
    if let Some(dir) = outbox {
        say!("upload on: race reports are written to {} (every race is recorded; only official rows are reported)", dir.display());
    }
    if let Some(users) = &accounts {
        let n = users.snapshot().len();
        say!("{n} web account{} in {}", if n == 1 { "" } else { "s" }, users.path().display());
    }
    if let Some((n, path)) = bans {
        say!("{n} banned address{} in {}", if n == 1 { "" } else { "es" }, path.display());
    }

    let lines = console();
    let mut console_open = true;
    let why = loop {
        if let Some(signal) = signals::requested() {
            break signal;
        }
        if let Some(files) = &files {
            files.tick(archive::unix(SystemTime::now()));
        }
        if server.died() {
            // #672: the server's thread panicked (the hook has said where): end with a status a supervisor restarts on
            say!("FATAL: the server thread has ended; exiting");
            std::process::exit(EXIT_DIED);
        }
        if !console_open {
            // no console (started as a service, or its input was closed): only a signal or the end of the machine stops it
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if command(&server, &line) {
                    break "the quit command";
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => console_open = false,
        }
    };
    say!("stopping: {why}; telling the players");
    server.stop();
    signals::finished();
    say!("stopped");
    if let Some(files) = &files {
        files.finish();
    }
}
