//! The server's race archive (#563, our design): every finished recording (`tape`) is also kept as a file in the
//! `RecordDir` folder, the newest `RecordKeep` of them, for the web interface to list and hand out.
//!
//! A file is the encoded `tape::Tape` as it is (`MHNT`), named `YYYYMMDD-HHMMSS-NAME.MHNT` (UTC, when the race
//! ended; `NAME` the owner's `/record NAME` in file-name characters, else `R<room>-<race>`), so the names sort by
//! age. The game's Ghost list reads such a file from its `Demos` folder.
//!
//! The server writes on a thread of its own (`server::spawn`), never on the relay's. A file is written beside its
//! name first and then moved there, so a crash leaves no half file under a name the list shows.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::server::Finished;
use crate::tape::Info;

/// The extension of an archived recording (upper case, as the game's own `.MDE`); compared without case.
pub const EXT: &str = "MHNT";
/// The longest file name the archive writes or serves.
const NAME_MAX: usize = 64;

/// UTC of `secs` since 1970: year, month, day, hour, minute, second (days to a date: Howard Hinnant's
/// civil-from-days).
pub fn utc(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let (days, s) = ((secs / 86_400) as i64 + 719_468, secs % 86_400);
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m as u32, d as u32, (s / 3600) as u32, (s / 60 % 60) as u32, (s % 60) as u32)
}

/// Seconds since 1970 of `t` (0 before it).
pub fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The file name of a recording without the folder's others in mind: `YYYYMMDD-HHMMSS-NAME.MHNT`.
pub fn file_name(name: &str, room: u16, race: u32, secs: u64) -> String {
    let (y, mo, d, h, mi, s) = utc(secs);
    let mut stem: String = name.trim().chars().map(|c| if c == ' ' { '_' } else { c }).filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect();
    if stem.is_empty() {
        stem = format!("R{room}-{race}");
    }
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{stem}.{EXT}")
}

/// A name the archive may serve: letters, digits, `_` and `-`, then `.MHNT`; never a path.
pub fn valid_name(file: &str) -> bool {
    let Some((stem, ext)) = file.rsplit_once('.') else { return false };
    file.len() <= NAME_MAX && !stem.is_empty() && ext.eq_ignore_ascii_case(EXT) && stem.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The name a download gets: without the date in front, so the Ghost list shows the race's own name.
pub fn download_name(file: &str) -> &str {
    let b = file.as_bytes();
    let stamped = b.len() > 16 && b[8] == b'-' && b[15] == b'-' && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit);
    if stamped { &file[16..] } else { file }
}

/// The recordings in `dir`, by file name (oldest first).
fn names(dir: &Path) -> io::Result<Vec<String>> {
    let mut v: Vec<String> = fs::read_dir(dir)?.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| valid_name(n)).collect();
    // by the name without `.MHNT`: `X` before `X-2`, which `-` < `.` would turn round
    v.sort_by(|a, b| a[..a.len() - EXT.len() - 1].cmp(&b[..b.len() - EXT.len() - 1]));
    Ok(v)
}

/// Can the archive write in `dir`? Makes the folder and a file in it, and removes the file: what the program checks
/// at its start, so a folder it cannot use stops it at once rather than at the first race.
pub fn probe(dir: &Path) -> Result<(), String> {
    let test = dir.join(".motorhead-server-probe");
    fs::create_dir_all(dir).and_then(|()| fs::write(&test, b"")).and_then(|()| fs::remove_file(&test)).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Write `bytes` to `dir/file`: first beside it, then moved there.
fn write(dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    let (path, tmp) = (dir.join(file), dir.join(format!("{file}.tmp")));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Remove the oldest recordings beyond `keep`; the names removed.
pub fn prune(dir: &Path, keep: usize) -> io::Result<Vec<String>> {
    let all = names(dir)?;
    let gone: Vec<String> = all[..all.len().saturating_sub(keep)].to_vec();
    for f in &gone {
        fs::remove_file(dir.join(f))?;
    }
    Ok(gone)
}

/// Keep the recording in `dir` (made if it is not there), finished at `secs`, then remove the oldest beyond `keep`.
/// The answer is the file's name and the names removed.
pub fn keep(dir: &Path, keep: usize, f: &Finished, secs: u64) -> Result<(String, Vec<String>), String> {
    let at = |e: io::Error| format!("{}: {e}", dir.display());
    fs::create_dir_all(dir).map_err(at)?;
    let first = file_name(&f.name, f.room, f.race, secs);
    let stem = first.trim_end_matches(&format!(".{EXT}")).to_owned();
    // a second race of the same name in the same second gets -2, -3, ...
    let file = (1..).map(|k| if k == 1 { first.clone() } else { format!("{stem}-{k}.{EXT}") }).find(|n| !dir.join(n).exists()).unwrap_or(first);
    write(dir, &file, &f.tape).map_err(at)?;
    let gone = prune(dir, keep).map_err(at)?;
    Ok((file, gone))
}

/// One recording of the archive, as the web interface lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub file: String,
    pub bytes: u64,
    /// when it was written, seconds since 1970
    pub secs: u64,
    pub info: Info,
}

/// The recordings in `dir`, newest first; a file that is not a recording is left out.
pub fn list(dir: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = names(dir)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .filter_map(|file| {
            let mut f = File::open(dir.join(&file)).ok()?;
            let meta = f.metadata().ok()?;
            let info = Info::read(&mut f, meta.len()).ok()?;
            Some(Entry { bytes: meta.len(), secs: meta.modified().map_or(0, unix), info, file })
        })
        .collect();
    v.truncate(1000);
    v
}

/// The file `file` of the archive at `dir`, if it is one.
pub fn path(dir: &Path, file: &str) -> Option<PathBuf> {
    let p = dir.join(file);
    (valid_name(file) && p.is_file()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tape::{Tape, TapeCar};
    use std::sync::Arc;

    /// A folder of this test's own, gone with it.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("motor-net-archive-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn finished(name: &str, race: u32) -> Finished {
        let car = TapeCar { player: 1, name: "Ann".into(), colour: [1, 2, 3], car: 4, states: vec![[race as u8; crate::proto::STATE_BYTES]; 2] };
        let tape = Tape { race, track: 8, laps: 5, weather: crate::weather::Weather::Dry, name: name.into(), cars: vec![car] };
        Finished { room: 3, race, name: name.into(), tape: Arc::from(tape.encode()) }
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc(0), (1970, 1, 1, 0, 0, 0));
        // 2026-11-17 08:23:48 UTC
        assert_eq!(utc(1_794_903_828), (2026, 11, 17, 8, 23, 48));
        // a leap day
        assert_eq!(utc(951_782_400), (2000, 2, 29, 0, 0, 0));
    }

    #[test]
    fn names_are_safe_and_sort_by_age() {
        let t = 1_794_903_828;
        assert_eq!(file_name("Gold Run!", 3, 2, t), "20261117-082348-Gold_Run.MHNT");
        assert_eq!(file_name("../../etc", 3, 2, t), "20261117-082348-etc.MHNT");
        assert_eq!(file_name("Żółw", 3, 2, t), "20261117-082348-w.MHNT");
        assert_eq!(file_name("Żółć", 3, 2, t), "20261117-082348-R3-2.MHNT");
        assert_eq!(file_name("", 12, 7, t), "20261117-082348-R12-7.MHNT");
        assert!(file_name("a", 1, 1, t) < file_name("a", 1, 1, t + 1));
        for ok in ["20261117-082348-Gold.MHNT", "x.mhnt", "A_b-9.MhNt"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", ".MHNT", "../x.MHNT", "a/b.MHNT", "a\\b.MHNT", "x.MDE", "x.MHNT.tmp", "x y.MHNT", "..", &format!("{}.MHNT", "x".repeat(60))] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(download_name("20261117-082348-Gold_Run.MHNT"), "Gold_Run.MHNT");
        assert_eq!(download_name("Gold.MHNT"), "Gold.MHNT");
    }

    #[test]
    fn the_archive_keeps_the_newest_and_lists_them() {
        let d = Dir::new("keep");
        let t = 1_794_903_828;
        let (a, gone) = keep(&d.0, 2, &finished("Gold", 1), t).unwrap();
        assert_eq!((a.as_str(), gone.len()), ("20261117-082348-Gold.MHNT", 0));
        // the same name in the same second
        assert_eq!(keep(&d.0, 2, &finished("Gold", 2), t).unwrap(), ("20261117-082348-Gold-2.MHNT".into(), vec![]));
        let (c, gone) = keep(&d.0, 2, &finished("", 3), t + 60).unwrap();
        assert_eq!((c.as_str(), gone), ("20261117-082448-R3-3.MHNT", vec![a.clone()]));
        // something else in the folder is neither listed nor removed; no file is left beside a recording
        fs::write(d.0.join("notes.txt"), "x").unwrap();
        fs::write(d.0.join("20200101-000000-junk.MHNT"), "not a tape").unwrap();
        let listed: Vec<(String, u32)> = list(&d.0).into_iter().map(|e| (e.file, e.info.race)).collect();
        assert_eq!(listed, vec![(c.clone(), 3), ("20261117-082348-Gold-2.MHNT".into(), 2)]);
        let e = &list(&d.0)[0];
        assert_eq!((e.bytes as usize, e.info.track, e.info.cars[0].0.as_str()), (finished("", 3).tape.len(), 8, "Ann"));
        assert!(fs::read_dir(&d.0).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
        assert!(path(&d.0, &c).is_some() && path(&d.0, &a).is_none() && path(&d.0, "notes.txt").is_none());
        // the junk file is the oldest by name: the next keep removes it
        assert_eq!(prune(&d.0, 1).unwrap(), vec!["20200101-000000-junk.MHNT".to_owned(), "20261117-082348-Gold-2.MHNT".to_owned()]);
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_said() {
        let d = Dir::new("probe");
        assert_eq!(probe(&d.0.join("races")), Ok(()));
        fs::write(d.0.join("file"), "").unwrap();
        assert!(probe(&d.0.join("file").join("races")).is_err());
        assert!(keep(&d.0.join("file").join("races"), 2, &finished("x", 1), 0).is_err());
    }
}
