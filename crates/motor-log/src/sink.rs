//! The log file (#637): rotated at open (`motorhead.log` -> `.1` -> `.2`), written by a background thread, flushed each
//! second and right after a warning or error, capped in size.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The last line of a session that ended normally (`shutdown`).
pub const CLEAN_EXIT: &str = "session clean exit";
/// Starts the line the panic hook writes.
pub const PANIC_MARK: &str = "PANIC";
/// How many earlier runs are kept beside the current one.
const KEEP: u32 = 2;
/// Bytes read from the end of the previous log to see how it ended.
const TAIL: u64 = 64 * 1024;

/// How the run before this one ended, from its log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Previous {
    /// no log from an earlier run
    None,
    Clean,
    /// no clean-exit line: the game crashed, was killed or the computer went down; `panicked`: a panic was logged
    Unclean { panicked: bool },
}

impl Previous {
    pub fn describe(self) -> &'static str {
        match self {
            Previous::None => "previous session: no log",
            Previous::Clean => "previous session: ended cleanly",
            Previous::Unclean { panicked: true } => "previous session: did not end cleanly (it crashed, see motorhead.1.log)",
            Previous::Unclean { panicked: false } => "previous session: did not end cleanly (killed, frozen or the system went down)",
        }
    }

    fn read(path: &Path) -> Previous {
        let Ok(mut f) = File::open(path) else { return Previous::None };
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(TAIL)));
        let mut b = Vec::new();
        let _ = f.read_to_end(&mut b);
        let text = String::from_utf8_lossy(&b);
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
        if last.ends_with(CLEAN_EXIT) {
            Previous::Clean
        } else {
            Previous::Unclean { panicked: text.lines().any(is_panic_line) }
        }
    }
}

fn is_panic_line(l: &str) -> bool {
    l.split_once("] ").is_some_and(|(_, r)| r.split_whitespace().nth(2) == Some(PANIC_MARK))
}

/// `motorhead.log` -> `motorhead.N.log`
pub fn rotated(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().map_or_else(Default::default, |s| s.to_string_lossy().into_owned());
    let ext = path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    path.with_file_name(format!("{stem}.{n}{ext}"))
}

/// Move the earlier runs down one place. Returns where this run writes: `path`, or `motorhead.PID.log` when the current
/// file cannot be moved (another copy of the game has it open, on Windows).
fn rotate(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    for n in (1..KEEP).rev() {
        let from = rotated(path, n);
        if from.exists() {
            let _ = std::fs::rename(&from, rotated(path, n + 1));
        }
    }
    match std::fs::rename(path, rotated(path, 1)) {
        Ok(()) => path.to_path_buf(),
        Err(_) => rotated(path, std::process::id()),
    }
}

pub(crate) enum Kind {
    Plain,
    /// warn / error: flushed at once
    Urgent,
    /// the panic and clean-exit lines: written past the size cap, flushed at once
    Must,
}

pub(crate) enum Msg {
    Line(String, Kind),
    /// everything sent so far is on disk: answer
    Sync(Sender<()>),
    Stop,
}

pub struct Sink {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    pub path: PathBuf,
}

impl Sink {
    /// Rotate and open `path`; also how the run before ended.
    pub fn open(path: &Path, cap: u64) -> std::io::Result<(Sink, Previous)> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let prev = Previous::read(path);
        let path = rotate(path);
        let file = File::create(&path)?;
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new().name("motor-log".into()).spawn(move || write_loop(rx, BufWriter::new(file), cap))?;
        Ok((Sink { tx, thread: Some(thread), path }, prev))
    }

    pub fn send(&self, line: String, kind: Kind) {
        let _ = self.tx.send(Msg::Line(line, kind));
    }

    pub(crate) fn sender(&self) -> Sender<Msg> {
        self.tx.clone()
    }

    /// Stop the thread once everything sent is written.
    pub fn close(mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Send `line` on `tx` and wait (at most `wait`) until it is on disk: the panic hook, which cannot hold the logger.
pub(crate) fn send_and_sync(tx: &Sender<Msg>, line: String, wait: Duration) {
    let (ack, done) = mpsc::channel();
    if tx.send(Msg::Line(line, Kind::Must)).is_ok() && tx.send(Msg::Sync(ack)).is_ok() {
        let _ = done.recv_timeout(wait);
    }
}

fn write_loop(rx: Receiver<Msg>, mut w: BufWriter<File>, cap: u64) {
    let (mut written, mut capped) = (0u64, false);
    let mut flushed = Instant::now();
    let second = Duration::from_secs(1);
    loop {
        let msg = rx.recv_timeout(second);
        let mut flush = flushed.elapsed() >= second;
        match msg {
            Ok(Msg::Line(l, kind)) => {
                let must = matches!(kind, Kind::Must);
                flush |= !matches!(kind, Kind::Plain);
                if written + l.len() as u64 + 1 > cap && !must {
                    if !capped {
                        let _ = writeln!(w, "log size cap reached ({} MB): later lines are dropped", cap >> 20);
                        capped = true;
                        flush = true;
                    }
                } else {
                    written += l.len() as u64 + 1;
                    let _ = writeln!(w, "{l}");
                }
            }
            Ok(Msg::Sync(ack)) => {
                let _ = w.flush();
                let _ = ack.send(());
                flushed = Instant::now();
                continue;
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                let _ = w.flush();
                return;
            }
            Err(RecvTimeoutError::Timeout) => flush = true,
        }
        if flush {
            let _ = w.flush();
            flushed = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("motor-log-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    #[test]
    fn rotation_keeps_two_and_reads_the_end() {
        let d = dir("rotate");
        let p = d.join("motorhead.log");
        assert_eq!(rotated(&p, 1), d.join("motorhead.1.log"));
        let (s, prev) = Sink::open(&p, 1 << 20).unwrap();
        assert_eq!(prev, Previous::None);
        s.send("[    0.000s] INFO  sys: run 1".into(), Kind::Plain);
        s.close();
        let (s, prev) = Sink::open(&p, 1 << 20).unwrap();
        assert_eq!(prev, Previous::Unclean { panicked: false });
        s.send("[    0.000s] INFO  sys: run 2".into(), Kind::Plain);
        s.send("[    1.000s] ERROR sys: PANIC in thread 'main'".into(), Kind::Must);
        s.close();
        let (s, prev) = Sink::open(&p, 1 << 20).unwrap();
        assert_eq!(prev, Previous::Unclean { panicked: true });
        s.send("[    0.000s] INFO  sys: run 3".into(), Kind::Plain);
        s.send(format!("[    2.000s] INFO  sys: {CLEAN_EXIT}"), Kind::Must);
        s.close();
        let (s, prev) = Sink::open(&p, 1 << 20).unwrap();
        assert_eq!(prev, Previous::Clean);
        s.close();
        assert!(read(&d.join("motorhead.1.log")).contains("run 3"));
        assert!(read(&d.join("motorhead.2.log")).contains("run 2"));
        assert!(!d.join("motorhead.3.log").exists(), "only two earlier runs are kept");
        assert_eq!(read(&p), "");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn size_cap_drops_later_lines_but_not_the_last_word() {
        let d = dir("cap");
        let p = d.join("motorhead.log");
        let (s, _) = Sink::open(&p, 100).unwrap();
        for i in 0..10 {
            s.send(format!("line {i} {}", "x".repeat(20)), Kind::Plain);
        }
        s.send(CLEAN_EXIT.into(), Kind::Must);
        s.close();
        let t = read(&p);
        assert!(t.contains("line 0") && !t.contains("line 9"));
        assert_eq!(t.matches("log size cap reached").count(), 1);
        assert!(t.trim_end().ends_with(CLEAN_EXIT));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn panic_line_is_found_by_its_level_column() {
        assert!(is_panic_line("[   3.1s] ERROR sys: PANIC in thread 'main' at a.rs:1:1: boom"));
        assert!(!is_panic_line("[   3.1s] INFO  ui: the PANIC button"));
    }
}
