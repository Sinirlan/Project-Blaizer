//! The server's log files (#715): the log also goes into one file per UTC day, `motorhead-server-YYYY-MM-DD.log`, in a
//! folder beside the settings file. After midnight UTC the finished day's file is zipped to
//! `motorhead-server-YYYY-MM-DD.zip` (on a thread of its own) and the zips older than `LogKeep` days are deleted.
//!
//! The program writes through `LogFiles::write` (a stamped line) and calls `tick` from its main loop, so the day
//! changes right after midnight even when nobody is playing. A server that was off at midnight zips the files it finds
//! at its next start (`housekeep`). Only files with the names this module makes are ever zipped or deleted.
//!
//! The zip is one entry, raw deflate (`flate2`, a deliberate exception to "std only": deflate is not home-made), written
//! to `NAME.zip.tmp`, read back and compared (CRC and size), then moved into place; only then is the `.log` removed.
//! Time is passed in (`now`, seconds since 1970), so the tests need no clock.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

use crate::archive;

/// The start of every file name this module makes.
const PREFIX: &str = "motorhead-server-";
/// The seconds before a file that could not be opened is tried again.
const RETRY_SECS: u64 = 60;

/// The folder of the log files: the one asked for (`LogDir`), else the settings file's folder, else the working folder.
pub fn folder(asked: Option<&Path>, config: Option<&Path>, cwd: &Path) -> PathBuf {
    match (asked, config.and_then(Path::parent)) {
        (Some(dir), _) => dir.to_path_buf(),
        (None, Some(dir)) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => cwd.to_path_buf(),
    }
}

/// Days since 1970-01-01 of a calendar date (Howard Hinnant's days-from-civil, the inverse of `archive::utc`).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (i64::from(m) + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn day_of(secs: u64) -> i64 {
    (secs / 86_400) as i64
}

/// `motorhead-server-2026-11-28`
fn stem_of(day: i64) -> String {
    let (y, m, d, ..) = archive::utc(day as u64 * 86_400);
    format!("{PREFIX}{y:04}-{m:02}-{d:02}")
}

/// The day (since 1970) of a file this module made: `motorhead-server-YYYY-MM-DD.EXT`, for a zip also with a `-N` after
/// the date (a second zip of a day). `None` for every other name.
fn parse_day(file: &str, ext: &str) -> Option<i64> {
    let stem = file.strip_prefix(PREFIX)?.strip_suffix(ext)?.strip_suffix('.')?;
    let (date, rest) = stem.split_at_checked(10)?;
    let ok_rest = rest.is_empty() || (ext == "zip" && rest.strip_prefix('-').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
    let b = date.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !ok_rest || b[4] != b'-' || b[7] != b'-' || !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return None;
    }
    let (y, m, d): (i64, u32, u32) = (date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..].parse().ok()?);
    let day = days_from_civil(y, m, d);
    // 2026-02-30 and 2026-13-01 are not days: the date must come back the same
    ((1..=12).contains(&m) && (1..=31).contains(&d) && archive::utc(day as u64 * 86_400).1 == m && archive::utc(day as u64 * 86_400).2 == d).then_some(day)
}

/// Little-endian fields of a zip header.
trait Fields {
    fn u16s(&mut self, v: &[u16]);
    fn u32s(&mut self, v: &[u32]);
}

impl Fields for Vec<u8> {
    fn u16s(&mut self, v: &[u16]) {
        self.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    }
    fn u32s(&mut self, v: &[u32]) {
        self.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    }
}

/// Zip the log `log` (a `motorhead-server-DATE.log`) next to itself into `motorhead-server-DATE.zip` (`-2`, `-3`, ... when
/// that exists), check it by reading it back, and remove the log. The zip's path.
pub fn zip_day(log: &Path) -> io::Result<PathBuf> {
    let bad = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_owned());
    let name = log.file_name().and_then(|n| n.to_str()).ok_or_else(|| bad("no file name"))?;
    let day = parse_day(name, "log").ok_or_else(|| bad("not a daily log file"))?;
    let dir = log.parent().unwrap_or(Path::new("."));
    let stem = stem_of(day);
    let mut zip = dir.join(format!("{stem}.zip"));
    for n in 2.. {
        if !zip.exists() {
            break;
        }
        zip = dir.join(format!("{stem}-{n}.zip"));
    }
    let tmp = dir.join(format!("{}.tmp", zip.file_name().and_then(|n| n.to_str()).unwrap_or("log.zip")));
    let made = build_zip(log, &tmp, name, day).and_then(|()| fs::rename(&tmp, &zip));
    if let Err(e) = made {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::remove_file(log) {
        // the log stays: do not leave a second copy that the next pass would zip again
        let _ = fs::remove_file(&zip);
        return Err(e);
    }
    Ok(zip)
}

/// One-entry zip of `src` at `dst`, named `entry` inside, dated at the start of `day`. Checked by reading it back.
fn build_zip(src: &Path, dst: &Path, entry: &str, day: i64) -> io::Result<()> {
    let bad = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_owned());
    let (y, m, d, ..) = archive::utc(day as u64 * 86_400);
    let dos_date = (((y.clamp(1980, 2107) - 1980) as u16) << 9) | ((m as u16) << 5) | d as u16;
    let name = entry.as_bytes();
    let mut local = Vec::new();
    // sig, version 2.0, flags 0, method 8 (deflate), time 00:00:00, date; the CRC and the sizes are patched in below
    local.u32s(&[0x0403_4b50]);
    local.u16s(&[20, 0, 8, 0, dos_date]);
    local.u32s(&[0, 0, 0]);
    local.u16s(&[name.len() as u16, 0]);
    local.extend(name);

    let mut out = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(dst)?;
    out.write_all(&local)?;
    let data_at = local.len() as u64;
    let mut enc = DeflateEncoder::new(out, Compression::default());
    let (mut crc, mut buf, mut size) = (Crc::new(), vec![0u8; 64 * 1024], 0u64);
    let mut input = File::open(src)?;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        crc.update(&buf[..n]);
        size += n as u64;
        enc.write_all(&buf[..n])?;
    }
    let mut out = enc.finish()?;
    let end = out.stream_position()?;
    let csize = end - data_at;
    if size > u64::from(u32::MAX) || csize > u64::from(u32::MAX) {
        return Err(bad("the log is too large for a plain zip"));
    }
    let (crc, csize, size) = (crc.sum(), csize as u32, size as u32);
    // the central directory and the end record
    let mut tail = Vec::new();
    tail.u32s(&[0x0201_4b50]);
    tail.u16s(&[20, 20, 0, 8, 0, dos_date]);
    tail.u32s(&[crc, csize, size]);
    tail.u16s(&[name.len() as u16, 0, 0, 0, 0]);
    tail.u32s(&[0, 0]);
    tail.extend(name);
    let cd_len = tail.len() as u32;
    tail.u32s(&[0x0605_4b50]);
    tail.u16s(&[0, 0, 1, 1]);
    tail.u32s(&[cd_len, end as u32]);
    tail.u16s(&[0]);
    out.write_all(&tail)?;
    // the CRC and the sizes of the local header
    out.seek(SeekFrom::Start(14))?;
    let mut patch = Vec::new();
    patch.u32s(&[crc, csize, size]);
    out.write_all(&patch)?;
    out.sync_all()?;
    // read it back: the data must inflate to the same bytes
    out.seek(SeekFrom::Start(data_at))?;
    let mut back = DeflateDecoder::new(out.take(u64::from(csize)));
    let (mut check, mut total) = (Crc::new(), 0u64);
    loop {
        let n = back.read(&mut buf)?;
        if n == 0 {
            break;
        }
        check.update(&buf[..n]);
        total += n as u64;
    }
    if check.sum() != crc || total != u64::from(size) {
        return Err(bad("the zip does not read back the same"));
    }
    Ok(())
}

/// What `housekeeping` did, as log lines.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub lines: Vec<String>,
}

/// Zip every daily log of a day before `today` (days since 1970) in `dir`, delete the zips older than `keep` days
/// (0 = never), and remove the `.zip.tmp` that a stopped zip left. Files with other names are not touched.
pub fn housekeeping(dir: &Path, keep: u32, today: i64) -> Report {
    let mut report = Report::default();
    let Ok(entries) = fs::read_dir(dir) else { return report };
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.starts_with(PREFIX)).collect();
    names.sort();
    for name in &names {
        let path = dir.join(name);
        if name.ends_with(".zip.tmp") && parse_day(name.strip_suffix(".tmp").unwrap_or(name), "zip").is_some() {
            let _ = fs::remove_file(&path);
        } else if parse_day(name, "log").is_some_and(|day| day < today) {
            match zip_day(&path) {
                Ok(zip) => report.lines.push(format!("log: zipped {name} to {}", zip.file_name().and_then(|n| n.to_str()).unwrap_or("?"))),
                Err(e) => report.lines.push(format!("log: cannot zip {name}: {e}")),
            }
        } else if keep > 0 && parse_day(name, "zip").is_some_and(|day| today - day > i64::from(keep)) {
            match fs::remove_file(&path) {
                Ok(()) => report.lines.push(format!("log: deleted {name} (older than {keep} days)")),
                Err(e) => report.lines.push(format!("log: cannot delete {name}: {e}")),
            }
        }
    }
    report
}

struct State {
    /// the day of the open file (days since 1970)
    day: i64,
    file: Option<File>,
    /// a file that could not be opened is tried again after this second
    retry_at: u64,
    /// the failure has been said once
    said: bool,
}

/// The daily log files of a running server. Shared between the threads that log.
pub struct LogFiles {
    dir: PathBuf,
    keep: u32,
    state: Mutex<State>,
    /// the day of the open file, for `tick` to compare without the lock
    day: AtomicI64,
    job: Mutex<Option<JoinHandle<()>>>,
    /// where the zip thread's lines go (the program's `say`, which also writes them to the file)
    notice: Box<dyn Fn(&str) + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl LogFiles {
    /// Make the folder and open today's file for appending. An error names the folder: the server then does not start.
    pub fn open(dir: &Path, keep: u32, now: u64, notice: impl Fn(&str) + Send + Sync + 'static) -> Result<Arc<LogFiles>, String> {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let day = day_of(now);
        let file = Self::file(dir, day).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Arc::new(LogFiles { dir: dir.to_path_buf(), keep, state: Mutex::new(State { day, file: Some(file), retry_at: 0, said: false }), day: AtomicI64::new(day), job: Mutex::new(None), notice: Box::new(notice) }))
    }

    fn file(dir: &Path, day: i64) -> io::Result<File> {
        OpenOptions::new().create(true).append(true).open(dir.join(format!("{}.log", stem_of(day))))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Zip the finished days and delete the old zips, on a thread of its own.
    pub fn housekeep(self: &Arc<Self>, now: u64) {
        let (me, today) = (Arc::clone(self), day_of(now));
        let job = std::thread::Builder::new().name("logzip".into()).spawn(move || {
            for line in housekeeping(&me.dir, me.keep, today).lines {
                (me.notice)(&line);
            }
        });
        if let Ok(job) = job {
            *lock(&self.job) = Some(job);
        }
    }

    /// Append `line` (already stamped, no line break) to the file of the day of `now`; the day changes here.
    pub fn write(self: &Arc<Self>, now: u64, line: &str) {
        let mut st = lock(&self.state);
        if self.roll(&mut st, now) {
            drop(st);
            self.housekeep(now);
            st = lock(&self.state);
        }
        if st.file.is_none() && now >= st.retry_at {
            st.retry_at = now + RETRY_SECS;
            st.file = Self::file(&self.dir, st.day).ok();
        }
        let failed = match st.file.as_mut() {
            Some(f) => f.write_all(format!("{line}\n").as_bytes()).is_err(),
            None => true,
        };
        if failed {
            st.file = None;
            if !std::mem::replace(&mut st.said, true) {
                eprintln!("motorhead-server: cannot write the log file in {}; the log goes to the console only (tried again every {RETRY_SECS} s)", self.dir.display());
            }
        } else {
            st.said = false;
        }
    }

    /// Called often (the main loop): changes the day's file at midnight although nothing was logged.
    pub fn tick(self: &Arc<Self>, now: u64) {
        if day_of(now) > self.day.load(Ordering::Relaxed) {
            let rolled = self.roll(&mut lock(&self.state), now);
            if rolled {
                self.housekeep(now);
            }
        }
    }

    /// Open the file of a later day. `true` = the day changed (the clock going back changes nothing).
    fn roll(&self, st: &mut State, now: u64) -> bool {
        let day = day_of(now);
        if day <= st.day {
            return false;
        }
        // the old file is closed before it is zipped
        st.file = None;
        st.day = day;
        self.day.store(day, Ordering::Relaxed);
        st.file = Self::file(&self.dir, day).ok();
        st.retry_at = now + RETRY_SECS;
        true
    }

    /// Wait for the zip thread (at the end of the program, so that a zip is not cut off).
    pub fn finish(&self) {
        if let Some(job) = lock(&self.job).take() {
            let _ = job.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motor-net-logfile-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 2026-11-28 00:00 UTC
    fn d0() -> u64 {
        (days_from_civil(2026, 11, 28) as u64) * DAY
    }

    #[test]
    fn days_and_names_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(archive::utc(d0()).0, 2026);
        assert_eq!(stem_of(day_of(d0())), "motorhead-server-2026-11-28");
        let day = day_of(d0());
        assert_eq!(parse_day("motorhead-server-2026-11-28.log", "log"), Some(day));
        assert_eq!(parse_day("motorhead-server-2026-11-28.zip", "zip"), Some(day));
        assert_eq!(parse_day("motorhead-server-2026-11-28-3.zip", "zip"), Some(day));
        // everything else is not ours
        for no in ["motorhead-server-2026-11-28-3.log", "motorhead-server-2026-13-01.log", "motorhead-server-2026-02-30.log", "motorhead-server-2026-11-28.log.bak", "server.log", "motorhead-server-2026-11-28-.zip", "motorhead-server-26-11-28.log", "motorhead-server.cfg"] {
            assert_eq!([parse_day(no, "log"), parse_day(no, "zip")], [None, None], "{no}");
        }
    }

    #[test]
    fn the_folder_is_the_asked_one_then_the_settings_files_then_the_working_one() {
        let cwd = Path::new("/work");
        assert_eq!(folder(Some(Path::new("/logs")), Some(Path::new("/etc/x/a.cfg")), cwd), Path::new("/logs"));
        assert_eq!(folder(None, Some(Path::new("/etc/x/a.cfg")), cwd), Path::new("/etc/x"));
        assert_eq!(folder(None, Some(Path::new("a.cfg")), cwd), Path::new("/work"));
        assert_eq!(folder(None, None, cwd), Path::new("/work"));
    }

    /// The zip is a real zip: the structure is read here by hand, the data inflated and compared.
    #[test]
    fn a_zipped_log_reads_back() {
        let dir = scratch("zip");
        let text: String = (0..5000).map(|i| format!("2026-11-27 12:00:{:02} session {i}: race results\n", i % 60)).collect();
        let log = dir.join("motorhead-server-2026-11-27.log");
        fs::write(&log, &text).unwrap();
        let zip = zip_day(&log).unwrap();
        assert_eq!(zip.file_name().unwrap(), "motorhead-server-2026-11-27.zip");
        assert!(!log.exists() && fs::read_dir(&dir).unwrap().count() == 1, "only the zip is left");
        let z = fs::read(&zip).unwrap();
        assert!(z.len() < text.len() / 4, "{} of {}", z.len(), text.len());
        let u32_at = |o: usize| u32::from_le_bytes(z[o..o + 4].try_into().unwrap());
        let u16_at = |o: usize| u16::from_le_bytes(z[o..o + 2].try_into().unwrap());
        assert_eq!((u32_at(0), u16_at(8)), (0x0403_4b50, 8));
        // the end record is the last 22 bytes; it names the central directory, which names the local header at 0
        let e = z.len() - 22;
        assert_eq!((u32_at(e), u16_at(e + 10)), (0x0605_4b50, 1));
        let cd = u32_at(e + 16) as usize;
        assert_eq!((u32_at(cd), u32_at(cd + 42)), (0x0201_4b50, 0));
        let (crc, csize, size) = (u32_at(14), u32_at(18) as usize, u32_at(22) as usize);
        assert_eq!((u32_at(cd + 16), u32_at(cd + 20) as usize, u32_at(cd + 24) as usize), (crc, csize, size));
        let name_len = u16_at(26) as usize;
        assert_eq!(&z[30..30 + name_len], b"motorhead-server-2026-11-27.log");
        assert_eq!(cd, 30 + name_len + csize);
        let mut inflated = Vec::new();
        DeflateDecoder::new(&z[30 + name_len..30 + name_len + csize]).read_to_end(&mut inflated).unwrap();
        assert_eq!(inflated, text.as_bytes());
        let mut c = Crc::new();
        c.update(&inflated);
        assert_eq!(c.sum(), crc);
        // the day's date, not today's
        assert_eq!(u16_at(12), ((2026 - 1980) << 9) | (11 << 5) | 27);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_zip_of_a_day_does_not_replace_the_first() {
        let dir = scratch("again");
        fs::write(dir.join("motorhead-server-2026-11-27.zip"), b"first").unwrap();
        let log = dir.join("motorhead-server-2026-11-27.log");
        fs::write(&log, "x\n").unwrap();
        assert_eq!(zip_day(&log).unwrap().file_name().unwrap(), "motorhead-server-2026-11-27-2.zip");
        assert_eq!(fs::read(dir.join("motorhead-server-2026-11-27.zip")).unwrap(), b"first");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn housekeeping_zips_old_days_and_deletes_only_old_zips_of_ours() {
        let dir = scratch("keep");
        let today = day_of(d0());
        for (name, body) in [
            ("motorhead-server-2026-11-26.log", "old\n"),
            ("motorhead-server-2026-11-28.log", "today\n"),
            ("motorhead-server-2026-11-29.log", "a clock that was ahead\n"),
            ("motorhead-server-2026-08-01.zip", "x"),
            ("motorhead-server-2026-11-01.zip", "x"),
            ("motorhead-server-2026-08-01.zip.tmp", "half"),
            ("motorhead-server.cfg", "Port 1\n"),
            ("motorhead-server-notes.zip", "mine"),
            ("bans.txt", ""),
        ] {
            fs::write(dir.join(name), body).unwrap();
        }
        let names = |d: &Path| -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };
        let report = housekeeping(&dir, 90, today);
        assert_eq!(report.lines.len(), 2, "{:?}", report.lines);
        assert_eq!(
            names(&dir),
            ["bans.txt", "motorhead-server-2026-11-01.zip", "motorhead-server-2026-11-26.zip", "motorhead-server-2026-11-28.log", "motorhead-server-2026-11-29.log", "motorhead-server-notes.zip", "motorhead-server.cfg"]
        );
        // keep 0 deletes nothing
        fs::write(dir.join("motorhead-server-2020-01-01.zip"), "x").unwrap();
        housekeeping(&dir, 0, today);
        assert!(dir.join("motorhead-server-2020-01-01.zip").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_day_changes_at_midnight_and_the_old_file_is_zipped() {
        let dir = scratch("roll");
        let said = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = LogFiles::open(&dir, 90, d0() + 100, { let said = Arc::clone(&said); move |t| lock(&said).push(t.to_owned()) }).unwrap();
        log.write(d0() + 100, "one");
        log.write(d0() + DAY - 1, "two");
        log.tick(d0() + DAY - 1);
        assert!(dir.join("motorhead-server-2026-11-28.log").exists() && !dir.join("motorhead-server-2026-11-28.zip").exists());
        // a quiet server: only the tick changes the day
        log.tick(d0() + DAY + 5);
        log.finish();
        assert!(dir.join("motorhead-server-2026-11-28.zip").exists() && !dir.join("motorhead-server-2026-11-28.log").exists());
        assert!(dir.join("motorhead-server-2026-11-29.log").exists());
        // a line goes into the new day's file; a clock that went back does not change the day again
        log.write(d0() + DAY + 6, "three");
        log.write(d0() + 50, "four");
        assert_eq!(fs::read_to_string(dir.join("motorhead-server-2026-11-29.log")).unwrap(), "three\nfour\n");
        assert_eq!(lock(&said).len(), 1, "{:?}", lock(&said));
        assert!(lock(&said)[0].contains("zipped motorhead-server-2026-11-28.log"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_an_error() {
        let dir = scratch("nope");
        fs::write(dir.join("file"), "").unwrap();
        assert!(LogFiles::open(&dir.join("file").join("logs"), 90, d0(), |_| {}).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
