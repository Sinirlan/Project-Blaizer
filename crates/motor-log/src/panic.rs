//! The crash record (#637): a panic's message, thread, place and backtrace go into the log, on disk before the default
//! hook runs (which prints to the terminal as before).

use std::backtrace::Backtrace;
use std::sync::TryLockError;
use std::time::Duration;

use crate::sink::{self, PANIC_MARK};

/// How long the hook waits for the logger's lock (a panic inside the logger holds it) and for the disk.
const LOCK_WAIT: Duration = Duration::from_millis(200);
const DISK_WAIT: Duration = Duration::from_secs(2);

/// Chain a hook in front of the one installed now (call once, after `init`).
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "(no message)".into());
        let place = info.location().map_or("an unknown place".into(), |l| l.to_string());
        let thread = std::thread::current().name().unwrap_or("<unnamed>").to_string();
        let bt = Backtrace::force_capture();
        record(&format!("{PANIC_MARK} in thread '{thread}' at {place}: {msg}\nbacktrace:\n{bt}"));
        previous(info);
    }));
}

fn record(text: &str) {
    let Some(l) = crate::LOGGER.get() else { return };
    let waited = std::time::Instant::now();
    let st = loop {
        match l.state.try_lock() {
            Ok(s) => break s,
            Err(TryLockError::Poisoned(p)) => break p.into_inner(),
            Err(TryLockError::WouldBlock) if waited.elapsed() < LOCK_WAIT => std::thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => return,
        }
    };
    let Some(tx) = st.sink.as_ref().map(|s| s.sender()) else { return };
    let line = st.redact.apply(&l.format(log::Level::Error, "sys", text));
    drop(st);
    sink::send_and_sync(&tx, line, DISK_WAIT);
}
