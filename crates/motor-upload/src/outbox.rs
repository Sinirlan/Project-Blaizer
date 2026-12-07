//! The outbox folder (#835): the server's `UploadDir`. `<raceId>.json` files wait there; a sent one moves to `sent/`
//! (the newest `SentKeep` stay), one the site will not take to `rejected/`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const SENT: &str = "sent";
pub const REJECTED: &str = "rejected";

/// The `*.json` files of `dir`, oldest first (by modification time, then name). The server writes a file as `.tmp` and
/// renames it, so none of these is half written. `NotFound`: there is no folder (yet).
pub fn pending(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        if path.extension().is_some_and(|x| x == "json") && e.file_type().is_ok_and(|t| t.is_file()) {
            files.push((e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), path));
        }
    }
    files.sort();
    Ok(files.into_iter().map(|(_, p)| p).collect())
}

/// `file` goes to `<its folder>/<to>/`.
pub fn settle(file: &Path, to: &str) -> io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("")).join(to);
    fs::create_dir_all(&dir)?;
    fs::rename(file, dir.join(file.file_name().unwrap_or_default()))
}

/// A sent `file`: moved to `sent/`, and `sent/` cut down to the newest `keep` files (0: the file is deleted).
pub fn sent(file: &Path, keep: usize) -> io::Result<()> {
    if keep == 0 {
        return fs::remove_file(file);
    }
    settle(file, SENT)?;
    let dir = file.parent().unwrap_or(Path::new("")).join(SENT);
    let mut kept = pending(&dir)?;
    if kept.len() > keep {
        let old = kept.len() - keep;
        for f in kept.drain(..old) {
            let _ = fs::remove_file(f);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(path: &Path, secs: u64) {
        let f = fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + secs)).unwrap();
    }

    #[test]
    fn the_oldest_first_and_only_finished_files() {
        let dir = crate::testdir("outbox");
        for (name, t) in [("b.json", 20), ("a.json", 30), ("c.json", 10), ("d.tmp", 5), ("note.txt", 1)] {
            fs::write(dir.join(name), "{}").unwrap();
            stamp(&dir.join(name), t);
        }
        fs::create_dir(dir.join("sent")).unwrap();
        let names: Vec<_> = pending(&dir).unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["c.json", "b.json", "a.json"]);
        assert_eq!(pending(&dir.join("nope")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn sent_files_are_kept_to_a_number() {
        let dir = crate::testdir("sentkeep");
        for i in 0..4u64 {
            let f = dir.join(format!("{i}.json"));
            fs::write(&f, "{}").unwrap();
            stamp(&f, i);
            sent(&f, 2).unwrap();
        }
        let left: Vec<_> = pending(&dir.join(SENT)).unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["2.json", "3.json"]);
        let f = dir.join("x.json");
        fs::write(&f, "{}").unwrap();
        sent(&f, 0).unwrap();
        assert!(!f.exists() && !dir.join(SENT).join("x.json").exists());
        let g = dir.join("y.json");
        fs::write(&g, "{}").unwrap();
        settle(&g, REJECTED).unwrap();
        assert!(dir.join(REJECTED).join("y.json").exists());
    }
}
