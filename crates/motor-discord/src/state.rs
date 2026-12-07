//! `StateFile` (#784): how far the feed has been read and the keys of what was posted, so that a restart of the poster
//! posts nothing twice. A small text file, replaced whole (written beside it, then renamed).

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Keys kept: as many as the server keeps (`motor-net`'s `feed::KEEP`).
pub const KEEP: usize = 500;
const HEADER: &str = "# motorhead-discord state (#784): how far FeedFile was read, and what was posted. Delete it only to start over.\n";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// bytes of the feed that are done with: always the end of a line
    pub offset: u64,
    pub keys: VecDeque<String>,
}

impl State {
    pub fn knows(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }

    pub fn remember(&mut self, key: &str) {
        if self.keys.len() >= KEEP {
            self.keys.pop_front();
        }
        self.keys.push_back(key.to_owned());
    }

    fn render(&self) -> String {
        let mut s = format!("{HEADER}offset {}\n", self.offset);
        for k in &self.keys {
            s.push_str("key ");
            s.push_str(k);
            s.push('\n');
        }
        s
    }

    fn parse(text: &str) -> Result<State, String> {
        let mut state = State::default();
        let mut offset = None;
        for line in text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            match line.split_once(' ') {
                Some(("offset", v)) => offset = Some(v.parse().map_err(|_| format!("bad offset \"{v}\""))?),
                Some(("key", k)) => state.remember(k),
                _ => return Err(format!("bad line \"{line}\"")),
            }
        }
        state.offset = offset.ok_or("no offset")?;
        Ok(state)
    }

    /// `None`: no state yet (the poster's first start). A file that cannot be read is an error: to go on without it
    /// would post old news again.
    pub fn load(path: &Path) -> Result<Option<State>, String> {
        match fs::read_to_string(path) {
            Ok(text) => State::parse(&text).map(Some).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = beside(path);
        let mut f = fs::File::create(&tmp)?;
        f.write_all(self.render().as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    }

    /// At the start: make the folder, and fail now rather than after a post if the state cannot be written.
    pub fn check_writable(path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(folder)?;
        }
        let probe = beside(path);
        fs::File::create(&probe)?;
        fs::remove_file(probe)
    }
}

/// The file the state is written to before it takes the place of `path`.
fn beside(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

/// The whole lines of the feed from an offset on.
#[derive(Debug, Default)]
pub struct Tail {
    /// each line with the offset just behind it
    pub lines: Vec<(u64, String)>,
    /// the file is not the one that was read before (cut short or replaced): this is read from its start
    pub rewound: bool,
}

/// What the feed holds from `offset` on. A last line without its line break is still being written: it waits.
pub fn tail(path: &Path, offset: u64) -> io::Result<Tail> {
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut rewound = offset > len;
    if !rewound && offset > 0 {
        // an offset is always behind a line break; anything else there means another file
        f.seek(SeekFrom::Start(offset - 1))?;
        let mut b = [0];
        f.read_exact(&mut b)?;
        rewound = b[0] != b'\n';
    }
    let mut at = if rewound { 0 } else { offset };
    f.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let mut lines = Vec::new();
    for l in bytes.split_inclusive(|&b| b == b'\n') {
        let Some(whole) = l.strip_suffix(b"\n") else { break };
        at += l.len() as u64;
        lines.push((at, String::from_utf8_lossy(whole).trim_end_matches('\r').to_owned()));
    }
    Ok(Tail { lines, rewound })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir;

    #[test]
    fn the_state_is_read_back_and_bounded() {
        let dir = testdir("state");
        let path = dir.join("sub").join("p.state");
        State::check_writable(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), None);
        let mut s = State { offset: 42, ..State::default() };
        for i in 0..KEEP + 3 {
            s.remember(&format!("k{i}"));
        }
        s.save(&path).unwrap();
        let back = State::load(&path).unwrap().unwrap();
        assert_eq!(back, s);
        assert!(back.keys.len() == KEEP && !back.knows("k2") && back.knows("k3"));
        fs::write(&path, "key a\n").unwrap();
        assert!(State::load(&path).unwrap_err().ends_with("no offset"));
        fs::write(&path, "offset x\n").unwrap();
        assert!(State::load(&path).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_whole_lines_and_a_replaced_file_is_read_again() {
        let dir = testdir("tail");
        let path = dir.join("feed");
        fs::write(&path, "one\ntwo\nthr").unwrap();
        let t = tail(&path, 0).unwrap();
        assert_eq!((t.lines, t.rewound), (vec![(4, "one".to_owned()), (8, "two".to_owned())], false));
        assert!(tail(&path, 8).unwrap().lines.is_empty());
        fs::write(&path, "one\ntwo\nthree\n").unwrap();
        assert_eq!(tail(&path, 8).unwrap().lines, vec![(14, "three".to_owned())]);
        // cut short
        fs::write(&path, "new\n").unwrap();
        let t = tail(&path, 14).unwrap();
        assert_eq!((t.lines, t.rewound), (vec![(4, "new".to_owned())], true));
        // replaced by a longer file
        fs::write(&path, "another file\n").unwrap();
        assert!(tail(&path, 4).unwrap().rewound);
        assert!(tail(&dir.join("none"), 0).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
