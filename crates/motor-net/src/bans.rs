//! The server's ban list on disk (#7 phase 6b, our design): one address per line, read when the program starts and
//! rewritten whenever a ban is added or removed (`ServerConfig::ban_file`).
//!
//! ```text
//! # comment lines and blank lines are ignored
//! 203.0.113.7
//! 2001:db8:1:2::
//! ```
//!
//! A line is an IP address, then anything (a note). An IPv6 address bans its /64 (`limit::addr_key`), which is how
//! the file lists it. The file is rewritten whole, so comments and notes in it do not survive a ban or an unban.

use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::limit::addr_key;

const HEADER: &str = "# motorhead-server ban list: one address per line (an IPv6 address bans its /64).\n# The server rewrites this file whenever it bans or unbans somebody: edit it only while the server is stopped.\n";

/// The bans a file's text lists (as `addr_key` makes them), sorted, each once. A line that is not an address is an
/// error with its number.
pub fn parse(text: &str) -> Result<Vec<IpAddr>, String> {
    let mut bans = Vec::new();
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let word = line.split_whitespace().next().unwrap_or(line);
        let ip: IpAddr = word.parse().map_err(|_| format!("line {}: \"{word}\" is not an IP address", i + 1))?;
        bans.push(addr_key(ip));
    }
    bans.sort();
    bans.dedup();
    Ok(bans)
}

/// The bans in the file at `path`. A file that is not there lists none; one that cannot be read or understood is an
/// error, because starting without its bans would lose them at the next save.
pub fn load(path: &Path) -> Result<Vec<IpAddr>, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Write the list to `path`: first to a file beside it, then moved over it, so a crash in between leaves the old
/// list whole.
pub fn save(path: &Path, bans: &[IpAddr]) -> io::Result<()> {
    let mut sorted: Vec<IpAddr> = bans.iter().map(|ip| addr_key(*ip)).collect();
    sorted.sort();
    sorted.dedup();
    let mut text = String::from(HEADER);
    for ip in sorted {
        text.push_str(&format!("{ip}\n"));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    /// A folder of this test's own, gone with it.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("motor-net-bans-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parse_takes_addresses_and_skips_comments() {
        let text = "\u{feff}# the list\n\n  203.0.113.7  # a note\n// another\n2001:db8:1:2:aaaa:bbbb:cccc:dddd\n::ffff:198.51.100.9\r\n203.0.113.7\n";
        // the BOM and CRLF are fine, an IPv6 address is its /64, a mapped IPv4 address is the IPv4 one, repeats go
        assert_eq!(parse(text).unwrap(), [ip("198.51.100.9"), ip("203.0.113.7"), ip("2001:db8:1:2::")]);
        assert!(parse("").unwrap().is_empty());
    }

    #[test]
    fn a_bad_line_is_an_error_with_its_number() {
        let e = parse("# x\n203.0.113.7\nnot-an-address\n").unwrap_err();
        assert_eq!(e, "line 3: \"not-an-address\" is not an IP address");
    }

    #[test]
    fn save_then_load_is_the_same_list() {
        let d = Dir::new("roundtrip");
        let path = d.0.join("bans.txt");
        assert!(load(&path).unwrap().is_empty(), "no file, no bans");
        let bans = [ip("2001:db8::1"), ip("203.0.113.7"), ip("203.0.113.7"), ip("10.0.0.2")];
        save(&path, &bans).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# motorhead-server ban list"), "{text}");
        assert_eq!(load(&path).unwrap(), [ip("10.0.0.2"), ip("203.0.113.7"), ip("2001:db8::")]);
        // saving again replaces the file; no temporary file is left behind
        save(&path, &[]).unwrap();
        assert!(load(&path).unwrap().is_empty());
        let left: Vec<_> = fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["bans.txt"]);
    }

    #[test]
    fn an_unreadable_list_is_an_error_not_an_empty_one() {
        let d = Dir::new("bad");
        let path = d.0.join("bans.txt");
        fs::write(&path, "203.0.113.7\nnonsense\n").unwrap();
        let e = load(&path).unwrap_err();
        assert!(e.ends_with("bans.txt: line 2: \"nonsense\" is not an IP address"), "{e}");
        // a folder where the file should be
        assert!(load(&d.0).is_err());
    }

    #[test]
    fn saving_where_nothing_can_be_written_is_an_error() {
        let d = Dir::new("nowhere");
        assert!(save(&d.0.join("no-such-folder").join("bans.txt"), &[ip("10.0.0.1")]).is_err());
    }
}
