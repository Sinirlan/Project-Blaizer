//! The game's debug log (#637): one plain-text `motorhead.log` per run beside settings.cfg (the two runs before it kept as
//! `motorhead.1.log`, `motorhead.2.log`), behind the `log` facade, so wgpu, naga and winit land in it too.
//!
//! - `init` first thing in `main` (the terminal only; lines wait in memory), `attach_file` once the game knows it persists
//!   (never for `--shot`, tests or tools), `shutdown` at a normal exit (its `session clean exit` line tells the next run
//!   that this one did not crash).
//! - Lines: `[  12.345s] INFO  net: text`; the start time is in the header once, as UTC.
//! - Areas (targets): `AREAS`. Levels: `Level` (settings.cfg `LogLevel`, `--log-level`), `MOTOR_LOG` on top (`Filter`).
//! - Privacy: call sites pass no names, addresses or paths; `Redact` cleans every line anyway.
//! - `install_panic_hook` writes a crash's message, place and backtrace before the default hook runs.

mod filter;
mod panic;
mod redact;
mod sink;
mod sys;

pub use filter::{is_own, Filter, Level, AREAS};
pub use panic::install_panic_hook;
pub use redact::{home_label, Redact};
pub use sink::{rotated, Previous, CLEAN_EXIT, PANIC_MARK};
pub use sys::{sysinfo_lines, utc};

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Instant, SystemTime};

use sink::{Kind, Sink};

/// The log's file name, beside settings.cfg.
pub const FILE_NAME: &str = "motorhead.log";
/// The most one run writes; later lines are dropped (the crash and clean-exit lines still go in).
pub const CAP_BYTES: u64 = 20 << 20;
/// Lines kept in memory until `attach_file`.
const EARLY_MAX: usize = 2000;

pub struct Config {
    pub level: Level,
    /// the `MOTOR_LOG` filter (wins over `level`)
    pub env: Option<String>,
    /// also print every line on stderr
    pub tee_stderr: bool,
}

impl Config {
    /// `level`, `MOTOR_LOG` from the environment, lines on stderr too.
    pub fn from_env(level: Level) -> Config {
        Config { level, env: std::env::var("MOTOR_LOG").ok().filter(|v| !v.trim().is_empty()), tee_stderr: true }
    }
}

struct State {
    env: Option<String>,
    filter: Filter,
    redact: Redact,
    tee: bool,
    early: Vec<String>,
    early_dropped: usize,
    sink: Option<Sink>,
    previous: Option<Previous>,
    /// every line is flushed at once (a tool that ends without `shutdown`)
    flush_each: bool,
    /// after `shutdown`: the terminal only
    closed: bool,
}

struct Logger {
    start: Instant,
    started: SystemTime,
    state: Mutex<State>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

impl Logger {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn format(&self, level: log::Level, target: &str, msg: &str) -> String {
        format!("[{:>9.3}s] {level:<5} {target}: {msg}", self.start.elapsed().as_secs_f64())
    }
}

impl State {
    fn emit(&mut self, line: String, kind: Kind) {
        if self.tee {
            eprintln!("{line}");
        }
        if self.closed {
            return;
        }
        let kind = if self.flush_each { Kind::Urgent } else { kind };
        match &self.sink {
            Some(s) => s.send(line, kind),
            None if self.early.len() < EARLY_MAX => self.early.push(line),
            None => self.early_dropped += 1,
        }
    }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.lock().filter.level_for(m.target())
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        // formatted outside the lock: a Display that logs must not wait for itself
        let line = self.format(r.level(), r.target(), &r.args().to_string());
        let mut st = self.lock();
        let line = st.redact.apply(&line);
        let kind = if r.level() <= log::Level::Warn { Kind::Urgent } else { Kind::Plain };
        st.emit(line, kind);
    }

    fn flush(&self) {}
}

/// Install the logger (once per process; a second call returns false and changes nothing).
pub fn init(cfg: Config) -> bool {
    let (filter, bad) = Filter::new(cfg.level, cfg.env.as_deref());
    let max = filter.max();
    let state = State { env: cfg.env, filter, redact: Redact::from_env(), tee: cfg.tee_stderr, early: Vec::new(), early_dropped: 0, sink: None, previous: None, flush_each: false, closed: false };
    if LOGGER.set(Logger { start: Instant::now(), started: SystemTime::now(), state: Mutex::new(state) }).is_err() {
        return false;
    }
    if log::set_logger(LOGGER.get().expect("just set")).is_err() {
        return false;
    }
    log::set_max_level(max);
    for b in bad {
        log::warn!(target: "sys", "MOTOR_LOG: '{b}' is not a filter item (a level, or target=level)");
    }
    true
}

/// Start writing the file at `path` (rotating the earlier runs); the lines logged so far go first. Returns the file
/// written: `path`, or `motorhead.PID.log` when another running copy of the game holds `path` (Windows).
pub fn attach_file(path: &Path) -> Result<PathBuf, String> {
    let l = LOGGER.get().ok_or("the log is not set up")?;
    let mut st = l.lock();
    if let Some(s) = &st.sink {
        return Ok(s.path.clone());
    }
    let (sink, prev) = Sink::open(path, CAP_BYTES).map_err(|e| e.to_string())?;
    for line in st.early.drain(..) {
        sink.send(line, Kind::Plain);
    }
    if st.early_dropped > 0 {
        sink.send(format!("({} early lines dropped)", st.early_dropped), Kind::Plain);
    }
    let written = sink.path.clone();
    st.sink = Some(sink);
    st.previous = Some(prev);
    drop(st);
    log::info!(target: "sys", "{}", prev.describe());
    Ok(written)
}

/// `attach_file` for a tool that may end without `shutdown` (`process::exit`): every line is flushed as it is logged, so none is
/// lost at the exit. Fine for the few lines a tool writes; the game uses `attach_file`.
pub fn attach_file_flushing(path: &Path) -> Result<PathBuf, String> {
    let written = attach_file(path)?;
    if let Some(l) = LOGGER.get() {
        l.lock().flush_each = true;
    }
    Ok(written)
}

/// The player's detail level (the `MOTOR_LOG` filter still wins).
pub fn set_level(level: Level) {
    let Some(l) = LOGGER.get() else { return };
    let mut st = l.lock();
    let (f, _) = Filter::new(level, st.env.as_deref());
    log::set_max_level(f.max());
    st.filter = f;
}

/// The player's name, kept out of every line as `<player>` (empty: none).
pub fn set_player_name(name: &str) {
    if let Some(l) = LOGGER.get() {
        l.lock().redact.set_player(name);
    }
}

/// How the run before this one ended (`None` until `attach_file`).
pub fn previous_session() -> Option<Previous> {
    LOGGER.get().and_then(|l| l.lock().previous)
}

/// When this run started, as UTC text (for the header).
pub fn started_utc() -> String {
    LOGGER.get().map_or_else(|| utc(SystemTime::now()), |l| utc(l.started))
}

/// A normal end: the clean-exit line, then everything is on disk. Later lines go to the terminal only.
pub fn shutdown() {
    let Some(l) = LOGGER.get() else { return };
    let mut st = l.lock();
    let line = l.format(log::Level::Info, "sys", CLEAN_EXIT);
    if st.tee {
        eprintln!("{line}");
    }
    st.closed = true;
    if let Some(s) = st.sink.take() {
        s.send(line, Kind::Must);
        s.close();
    }
}
