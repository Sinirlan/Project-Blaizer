//! `motorhead-upload.cfg` (#835, our design): `Key value` per line like the server's file (`Key = value` works too),
//! `#` and `//` comments, keys in any case, values may be in double quotes. An unknown key, a bad value or a key given
//! twice is an error that names the line. No error ever repeats the value of `ApiKey`.

use std::path::{Path, PathBuf};

use motor_https::Secret;

/// The file the program looks for, in the working folder and then next to itself.
pub const FILE_NAME: &str = "motorhead-upload.cfg";
/// `SentKeep` when it is not set.
pub const SENT_KEEP_DEFAULT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// the site's address; `None` is enough for a dry run only
    pub url: Option<String>,
    /// `None` is enough for a dry run only
    pub key: Option<Secret>,
    /// the server's `UploadDir`
    pub outbox: PathBuf,
    /// how many sent files stay in `sent/` (0 = none: a sent file is deleted)
    pub sent_keep: usize,
}

impl Config {
    /// The settings of `text`; a path that is not absolute is meant from `base` (the file's folder).
    pub fn parse(text: &str, base: &Path) -> Result<Config, String> {
        let (mut url, mut key, mut outbox, mut keep) = (None, None, None, None);
        let mut seen: Vec<String> = Vec::new();
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let at = |m: String| format!("line {}: {m}", i + 1);
            let cut = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
            let (k, rest) = line.split_at(cut);
            let rest = rest.trim_start();
            let v = rest.strip_prefix('=').unwrap_or(rest).trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            let low = k.to_ascii_lowercase();
            if seen.contains(&low) {
                return Err(at(format!("{k} is given twice")));
            }
            // an empty value leaves the default
            match low.as_str() {
                "uploadurl" if v.is_empty() => {}
                "uploadurl" => url = Some(motor_https::https_url(v).map_err(|e| at(format!("UploadUrl: {e}")))?),
                "apikey" if v.is_empty() => {}
                "apikey" => key = Some(Secret::key(v).map_err(|e| at(format!("ApiKey: {e}")))?),
                "outboxdir" => outbox = (!v.is_empty()).then(|| base.join(v)),
                "sentkeep" if v.is_empty() => {}
                "sentkeep" => keep = Some(v.parse::<usize>().ok().filter(|n| *n <= 100_000).ok_or_else(|| at(format!("SentKeep: \"{v}\" is not a whole number from 0 to 100000")))?),
                // a line that lost its name may be the API key itself: only a plain word is shown
                _ if k.len() > 24 || !k.chars().all(|c| c.is_ascii_alphabetic()) => return Err(at("unknown key".to_owned())),
                _ => return Err(at(format!("unknown key {k}"))),
            }
            seen.push(low);
        }
        let outbox = outbox.ok_or("OutboxDir is not set (the server's UploadDir)")?;
        Ok(Config { url, key, outbox, sent_keep: keep.unwrap_or(SENT_KEEP_DEFAULT) })
    }

    /// Read the file at `path`. A settings file that everyone can read holds the key for everyone: `warn` says so.
    pub fn load(path: &Path, warn: &mut dyn FnMut(&str)) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o004 != 0) {
                warn(&format!("{} can be read by every user and holds the API key: chmod 640 (or 600)", path.display()));
            }
        }
        #[cfg(not(unix))]
        let _ = warn;
        let base = path.parent().unwrap_or(Path::new(""));
        Config::parse(&text, base).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://site.example/uploadracelog.php";
    const KEY: &str = "TestKey-NotReal-0123";

    #[test]
    fn a_file_with_every_key_and_the_defaults() {
        let c = Config::parse(&format!("# uploader\nUploadUrl {URL}\napikey = \"{KEY}\"\nOutboxDir outbox\nSentKeep 7\n"), Path::new("/etc/mh")).unwrap();
        assert_eq!((c.url.as_deref(), c.key.as_ref().map(|k| k.expose()), c.outbox.as_path(), c.sent_keep), (Some(URL), Some(KEY), Path::new("/etc/mh/outbox"), 7));
        let d = Config::parse("UploadUrl\nApiKey\nOutboxDir /o\n", Path::new("")).unwrap();
        assert_eq!((d.url, d.key, d.outbox.as_path(), d.sent_keep), (None, None, Path::new("/o"), SENT_KEEP_DEFAULT));
    }

    #[test]
    fn what_is_wrong_names_the_line() {
        let err = |t: &str| Config::parse(t, Path::new("")).unwrap_err();
        assert!(err("SentKeep 3").starts_with("OutboxDir is not set"));
        assert!(err("OutboxDir o\noutboxdir p").starts_with("line 2: outboxdir is given twice"));
        assert!(err("Colour red").starts_with("line 1: unknown key Colour"));
        assert!(err("OutboxDir o\nSentKeep many").contains("not a whole number"));
        assert!(err("OutboxDir o\nUploadUrl http://site.example/x").contains("not an address"));
    }

    #[test]
    fn the_key_is_never_shown() {
        for bad in ["ApiKey two words", "ApiKey a\u{7}b"] {
            let e = Config::parse(&format!("OutboxDir o\n{bad}"), Path::new("")).unwrap_err();
            assert!(e.starts_with("line 2: ApiKey:") && !e.contains("words"), "{e}");
        }
        // a line with only the key
        let e = Config::parse(KEY, Path::new("")).unwrap_err();
        assert!(!e.contains(KEY), "{e}");
        let c = Config::parse(&format!("OutboxDir o\nApiKey {KEY}"), Path::new("")).unwrap();
        assert!(!format!("{c:?}").contains(KEY));
    }

    /// The sample the server's guide ships is a valid file.
    #[test]
    fn the_sample_file_parses() {
        let text = include_str!("../../../docs/server/motorhead-upload.cfg");
        let c = Config::parse(text, Path::new("/etc/x")).unwrap();
        assert_eq!((c.sent_keep, c.url, c.key), (SENT_KEEP_DEFAULT, None, None));
        assert!(c.outbox.starts_with("/"));
    }
}
