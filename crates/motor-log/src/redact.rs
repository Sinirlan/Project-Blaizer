//! The log's second privacy layer (#637): whatever reaches a line, ours or a foreign crate's, leaves without the home
//! folder, the OS user, the computer's name, the player's name and network addresses. The first layer is at the call
//! sites: they never pass those in the first place.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Redact {
    /// home folders, both slash styles, longest first -> `~`
    homes: Vec<String>,
    /// (name, replacement): the OS user -> `<user>`, the computer -> `<host>`
    words: Vec<(String, &'static str)>,
    /// the player's name -> `<player>`
    player: Option<String>,
}

/// A name shorter than this is not looked for (one letter would eat half the text).
const WORD_MIN: usize = 2;

impl Redact {
    /// From this process' environment: `HOME`/`USERPROFILE`, `USER`/`USERNAME`/`LOGNAME`, the host name
    /// (`HOSTNAME`/`COMPUTERNAME`, `/etc/hostname`).
    pub fn from_env() -> Redact {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let homes = ["HOME", "USERPROFILE"].iter().filter_map(|k| var(k)).collect::<Vec<_>>();
        let users = ["USER", "USERNAME", "LOGNAME"].iter().filter_map(|k| var(k)).collect::<Vec<_>>();
        let mut hosts = ["HOSTNAME", "COMPUTERNAME"].iter().filter_map(|k| var(k)).collect::<Vec<_>>();
        if let Ok(h) = std::fs::read_to_string("/etc/hostname") {
            hosts.extend(h.lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()));
        }
        Redact::new(&homes, &users, &hosts)
    }

    pub fn new(homes: &[String], users: &[String], hosts: &[String]) -> Redact {
        let mut h = Vec::new();
        for home in homes {
            let t = home.trim_end_matches(['/', '\\']);
            // `/` or `C:` as a home would turn every path into `~`
            if t.len() >= 3 {
                h.extend([t.to_string(), t.replace('\\', "/"), t.replace('/', "\\")]);
            }
        }
        h.sort_by_key(|s| std::cmp::Reverse(s.len()));
        h.dedup();
        let mut words: Vec<(String, &'static str)> = Vec::new();
        let names = users.iter().map(|u| (u, "<user>")).chain(hosts.iter().filter(|x| !x.eq_ignore_ascii_case("localhost")).map(|x| (x, "<host>")));
        for (n, r) in names {
            let n = n.trim();
            if n.chars().count() >= WORD_MIN && !words.iter().any(|(w, _)| w.eq_ignore_ascii_case(n)) {
                words.push((n.to_string(), r));
            }
        }
        words.sort_by_key(|(w, _)| std::cmp::Reverse(w.len()));
        Redact { homes: h, words, player: None }
    }

    /// The player's name (settings.cfg `PlayerName`); empty = none.
    pub fn set_player(&mut self, name: &str) {
        let n = name.trim();
        self.player = (n.chars().count() >= WORD_MIN).then(|| n.to_string());
    }

    pub fn apply(&self, s: &str) -> String {
        let mut out = s.to_string();
        for h in &self.homes {
            out = replace_ci(&out, h, "~", false, |c| !c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')));
        }
        // the longer name first: a player "kimberly" goes before a user "kim"
        let mut words: Vec<(&str, &str)> = self.words.iter().map(|(w, r)| (w.as_str(), *r)).collect();
        words.extend(self.player.as_deref().map(|p| (p, "<player>")));
        words.sort_by_key(|(w, _)| std::cmp::Reverse(w.len()));
        for (w, r) in words {
            out = replace_ci(&out, w, r, true, |c| !c.is_some_and(char::is_alphanumeric));
        }
        replace_addrs(&out)
    }
}

/// `s` with every `needle` (ASCII letters in any case) replaced; `word`: only where it does not follow a letter or digit;
/// `end_ok` is asked about the character after it.
fn replace_ci(s: &str, needle: &str, repl: &str, word: bool, end_ok: impl Fn(Option<char>) -> bool) -> String {
    let (sb, nb) = (s.as_bytes(), needle.as_bytes());
    if nb.is_empty() || nb.len() > sb.len() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let (mut last, mut i) = (0, 0);
    while i + nb.len() <= sb.len() {
        let j = i + nb.len();
        if s.is_char_boundary(i)
            && s.is_char_boundary(j)
            && sb[i..j].eq_ignore_ascii_case(nb)
            && (!word || !s[..i].chars().next_back().is_some_and(char::is_alphanumeric))
            && end_ok(s[j..].chars().next())
        {
            out.push_str(&s[last..i]);
            out.push_str(repl);
            (last, i) = (j, j);
        } else {
            i += 1;
        }
    }
    out.push_str(&s[last..]);
    out
}

fn addr_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '[' | ']' | '%')
}

/// IPv4 and IPv6 literals (with a port: `<addr>:PORT`) -> `<addr>`, MAC addresses -> `<mac>`. A candidate is a whole run
/// of hex digits, `:`, `.` and brackets, checked with the std parsers, so times (`12:34:56`), versions (`0.9.3`) and
/// Rust paths (`wgpu_core::device`) stay.
fn replace_addrs(s: &str) -> String {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(s.len());
    let (mut last, mut k) = (0, 0);
    while k < chars.len() {
        let (i, c) = chars[k];
        let prev = k.checked_sub(1).map(|p| chars[p].1);
        if !addr_char(c) || c == '.' || prev.is_some_and(|p| word(p) || matches!(p, '.' | ':')) {
            k += 1;
            continue;
        }
        let mut e = k;
        let mut zone = false;
        while e < chars.len() && (addr_char(chars[e].1) || zone && chars[e].1.is_ascii_alphanumeric()) {
            zone |= chars[e].1 == '%';
            e += 1;
        }
        // a sentence's full stop or colon is not part of it
        let mut end = e;
        while end > k && matches!(chars[end - 1].1, '.' | ':') {
            end -= 1;
        }
        let j = chars.get(end).map_or(s.len(), |x| x.0);
        let bounded = !chars.get(e).is_some_and(|x| word(x.1));
        if let Some(r) = addr_label(&s[i..j]).filter(|_| bounded) {
            out.push_str(&s[last..i]);
            out.push_str(&r);
            last = j;
        }
        k = e.max(k + 1);
    }
    out.push_str(&s[last..]);
    out
}

fn addr_label(t: &str) -> Option<String> {
    if let Ok(a) = t.parse::<SocketAddr>() {
        return Some(format!("<addr>:{}", a.port()));
    }
    if t.parse::<Ipv4Addr>().is_ok() {
        return Some("<addr>".into());
    }
    let bare = t.strip_prefix('[').and_then(|b| b.strip_suffix(']')).unwrap_or(t);
    let bare = bare.split('%').next().unwrap_or(bare);
    // `::` alone (and Rust-path-like `abc::def`) carries no digit and says nothing about anyone
    if bare.parse::<Ipv6Addr>().is_ok() && bare.contains(|c: char| c.is_ascii_digit()) {
        return Some("<addr>".into());
    }
    let g: Vec<&str> = t.split(':').collect();
    (g.len() == 6 && g.iter().all(|x| x.len() == 2 && x.chars().all(|c| c.is_ascii_hexdigit()))).then(|| "<mac>".into())
}

/// A folder as the game shows it to the player: under the home folder as `~/…` (moved here from the Lap Analysis
/// requester, #637).
pub fn home_label(dir: &Path) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    match home.as_ref().and_then(|h| dir.strip_prefix(h).ok()) {
        Some(r) => std::iter::once("~".to_string()).chain(r.components().map(|c| c.as_os_str().to_string_lossy().into_owned())).collect::<Vec<_>>().join("/"),
        None => dir.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r() -> Redact {
        let mut r = Redact::new(&["/u/kim/".into(), r"C:\Users\Kim".into()], &["kim".into()], &["test-box".into(), "localhost".into()]);
        r.set_player("Kimberly");
        r
    }

    #[test]
    fn paths_and_names() {
        let r = r();
        assert_eq!(r.apply("settings: /u/kim/.config/motorhead/settings.cfg"), "settings: ~/.config/motorhead/settings.cfg");
        assert_eq!(r.apply(r"at c:\users\kim\AppData\x.rs:4"), r"at ~\AppData\x.rs:4");
        assert_eq!(r.apply("file C:/Users/Kim/a"), "file ~/a");
        assert_eq!(r.apply("/u/kimmy/x and /u/kim"), "/u/kimmy/x and ~");
        assert_eq!(r.apply("Kimberly won, kim@test-box kimono using KIM"), "<player> won, <user>@<host> kimono using <user>");
        assert_eq!(r.apply("Kimberly's car"), "<player>'s car");
        assert_eq!(r.apply("connect to localhost"), "connect to localhost");
        let mut p = r.clone();
        p.set_player("X");
        assert_eq!(p.apply("X wins"), "X wins", "a one-letter name is not looked for");
    }

    #[test]
    fn addresses() {
        let r = Redact::default();
        assert_eq!(r.apply("server 192.168.1.20 up"), "server <addr> up");
        assert_eq!(r.apply("to 10.0.0.5:27015."), "to <addr>:27015.");
        assert_eq!(r.apply("lan [fe80::1%2]:9000 and fe80::abcd:12%eth0, ::1"), "lan <addr>:9000 and <addr>, <addr>");
        assert_eq!(r.apply("v6 2001:db8::ff00:42:8329"), "v6 <addr>");
        assert_eq!(r.apply("mapped ::ffff:1.2.3.4"), "mapped <addr>");
        assert_eq!(r.apply("mac aa:bb:cc:dd:ee:0f"), "mac <mac>");
    }

    #[test]
    fn not_addresses() {
        let r = Redact::default();
        for s in [
            "[    12.345s] INFO  net: up",
            "Motorhead 0.9.3 (8ff8530)",
            "driver 31.0.15.5222, mesa 24.2.1",
            "started 2026-11-23 07:15:36 UTC",
            "wgpu_core::device::resource: x",
            "std::fmt and add::beef",
            "vendor 0x10de device 0x2684",
            "at src/main.rs:2024:9",
            "3.5 GHz, 16.0 GiB",
        ] {
            assert_eq!(r.apply(s), s);
        }
    }

    #[test]
    fn home_label_strips_home() {
        let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else { return };
        assert_eq!(home_label(&PathBuf::from(h).join("a").join("b")), "~/a/b");
        assert_eq!(home_label(Path::new("/opt/x")), "/opt/x");
    }
}
