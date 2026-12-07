//! `motorhead-discord.cfg` (#784, our design): `Key value` per line like the server's file (`Key = value` works too),
//! `#` and `//` comments, keys in any case, values may be in double quotes. An unknown key, a bad value or a key given
//! twice is an error that names the line. No error ever repeats the value of `WebhookUrl`: it is the channel's secret.

use std::path::{Path, PathBuf};

/// The file the program looks for, in the working folder and then next to itself.
pub const FILE_NAME: &str = "motorhead-discord.cfg";
/// `StateFile` when it is not set, in the config file's folder.
pub const STATE_DEFAULT: &str = "motorhead-discord.state";
/// `PlacesTop` when it is not set.
pub const PLACES_TOP_DEFAULT: u32 = 5;

/// The webhook's address. It never shows itself: `Debug` hides it (shared with the uploader, `motor-https`).
pub use motor_https::Secret;

/// The kinds of post, as `Posts` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// a new week
    Weekly,
    /// a new fastest lap of the week
    Leader,
    /// a climb that ends in the top `PlacesTop`
    Places,
    /// blind Sunday has started
    Blind,
    /// the week's final table
    Final,
    /// a season's podium
    Season,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Weekly, Kind::Leader, Kind::Places, Kind::Blind, Kind::Final, Kind::Season];

    pub fn word(self) -> &'static str {
        match self {
            Kind::Weekly => "weekly",
            Kind::Leader => "leader",
            Kind::Places => "places",
            Kind::Blind => "blind",
            Kind::Final => "final",
            Kind::Season => "season",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `None` is enough for a dry run only
    pub webhook: Option<Secret>,
    pub feed_file: PathBuf,
    pub state_file: PathBuf,
    pub posts: Vec<Kind>,
    pub places_top: u32,
    /// the art pack (`motorhead GAME --card-art DIR`); `None` = cards without car and map
    pub art_dir: Option<PathBuf>,
    /// a new leader as a card (`LeaderStyle card`, the default) or as text
    pub leader_card: bool,
    /// a climb as a card (`PlacesStyle card`) or as text (the default)
    pub places_card: bool,
}

impl Config {
    /// A post of `kind` is a picture card: the week roll always, a lap as `LeaderStyle` / `PlacesStyle` say.
    pub fn card(&self, kind: Kind) -> bool {
        match kind {
            Kind::Weekly => true,
            Kind::Leader => self.leader_card,
            Kind::Places => self.places_card,
            _ => false,
        }
    }
}

impl Config {
    /// The settings of `text`; a path that is not absolute is meant from `base` (the file's folder).
    pub fn parse(text: &str, base: &Path) -> Result<Config, String> {
        let (mut webhook, mut feed, mut state, mut posts, mut top) = (None, None, None, None, None);
        let (mut art, mut leader_card, mut places_card) = (None, true, false);
        let mut seen: Vec<String> = Vec::new();
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let at = |m: String| format!("line {}: {m}", i + 1);
            let cut = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
            let (key, rest) = line.split_at(cut);
            let rest = rest.trim_start();
            let v = rest.strip_prefix('=').unwrap_or(rest).trim();
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            let low = key.to_ascii_lowercase();
            if seen.contains(&low) {
                return Err(at(format!("{key} is given twice")));
            }
            // an empty value leaves the default
            match low.as_str() {
                "webhookurl" if v.is_empty() => {}
                "webhookurl" => webhook = Some(Secret::url(v).map_err(|e| at(format!("WebhookUrl: {e}")))?),
                "feedfile" => feed = (!v.is_empty()).then(|| base.join(v)),
                "statefile" => state = (!v.is_empty()).then(|| base.join(v)),
                "posts" if v.is_empty() => {}
                "posts" => posts = Some(kinds(v).map_err(|e| at(format!("Posts: {e}")))?),
                "placestop" if v.is_empty() => {}
                "placestop" => match v.parse::<u32>() {
                    Ok(n) if (1..=10).contains(&n) => top = Some(n),
                    _ => return Err(at(format!("PlacesTop: \"{v}\" is not a whole number from 1 to 10"))),
                },
                "artdir" => art = (!v.is_empty()).then(|| base.join(v)),
                "leaderstyle" if v.is_empty() => {}
                "leaderstyle" => leader_card = style(v).map_err(|e| at(format!("LeaderStyle: {e}")))?,
                "placesstyle" if v.is_empty() => {}
                "placesstyle" => places_card = style(v).map_err(|e| at(format!("PlacesStyle: {e}")))?,
                // a line that lost its key may be the address: show no more than a short word
                _ if key.len() > 24 || key.contains('/') => return Err(at("unknown key".to_owned())),
                _ => return Err(at(format!("unknown key {key}"))),
            }
            seen.push(low);
        }
        let feed_file = feed.ok_or("FeedFile is not set (the server's FeedFile)")?;
        let state_file = state.unwrap_or_else(|| base.join(STATE_DEFAULT));
        if state_file == feed_file {
            return Err("StateFile and FeedFile are the same file".to_owned());
        }
        Ok(Config { webhook, feed_file, state_file, posts: posts.unwrap_or_else(|| Kind::ALL.to_vec()), places_top: top.unwrap_or(PLACES_TOP_DEFAULT), art_dir: art, leader_card, places_card })
    }

    /// Read the file at `path`.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new(""));
        Config::parse(&text, base).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// `card` or `text`: is it a card?
fn style(v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "card" => Ok(true),
        "text" => Ok(false),
        _ => Err(format!("\"{v}\" is not card or text")),
    }
}

/// `Posts`: kinds separated by spaces or commas.
fn kinds(v: &str) -> Result<Vec<Kind>, String> {
    let mut list = Vec::new();
    for w in v.split([' ', ',', '\t']).filter(|w| !w.is_empty()) {
        let k = Kind::ALL.into_iter().find(|k| k.word().eq_ignore_ascii_case(w)).ok_or_else(|| format!("\"{w}\" is not one of weekly leader places blind final season"))?;
        if !list.contains(&k) {
            list.push(k);
        }
    }
    if list.is_empty() {
        return Err("no kind of post named".to_owned());
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://discord.com/api/webhooks/123/SeCrEtToKeN-abc_def";

    #[test]
    fn a_file_with_every_key_and_the_defaults() {
        let c = Config::parse(&format!("# poster\nWebhookUrl {URL}\nfeedfile = \"weekly feed.txt\"\nStateFile /var/lib/p.state\nPosts weekly, Leader final\nPlacesTop 3\nArtDir art\nLeaderStyle text\nPlacesStyle Card\n"), Path::new("/etc/mh")).unwrap();
        assert_eq!(c.webhook.as_ref().unwrap().expose(), URL);
        assert_eq!(c.feed_file, Path::new("/etc/mh/weekly feed.txt"));
        assert_eq!(c.state_file, Path::new("/var/lib/p.state"));
        assert_eq!(c.posts, [Kind::Weekly, Kind::Leader, Kind::Final]);
        assert_eq!(c.places_top, 3);
        assert_eq!(c.art_dir.as_deref(), Some(Path::new("/etc/mh/art")));
        assert_eq!([Kind::Weekly, Kind::Leader, Kind::Places, Kind::Final].map(|k| c.card(k)), [true, false, true, false]);
        let d = Config::parse("WebhookUrl\nFeedFile f.txt\nPosts\n", Path::new("")).unwrap();
        assert_eq!(([Kind::Weekly, Kind::Leader, Kind::Places].map(|k| d.card(k)), d.art_dir.as_deref()), ([true, true, false], None));
        assert_eq!((d.webhook, d.state_file.as_path(), d.posts.len(), d.places_top), (None, Path::new(STATE_DEFAULT), 6, 5));
    }

    #[test]
    fn what_is_wrong_names_the_line() {
        let err = |t: &str| Config::parse(t, Path::new("")).unwrap_err();
        assert!(err("Posts weekly").starts_with("FeedFile is not set"));
        assert!(err("FeedFile f\nfeedfile g").starts_with("line 2: feedfile is given twice"));
        assert!(err("Colour red").starts_with("line 1: unknown key Colour"));
        assert!(err("FeedFile f\nPosts weekly news").contains("\"news\" is not one of"));
        assert!(err("FeedFile f\nPlacesTop 11").contains("from 1 to 10"));
        assert!(err("FeedFile f\nStateFile f").contains("same file"));
        assert!(err("FeedFile f\nLeaderStyle picture").contains("\"picture\" is not card or text"));
    }

    #[test]
    fn the_address_is_never_shown() {
        for bad in ["http://discord.com/api/webhooks/1/SeCrEtToKeN", "https://", "ftp://x/SeCrEtToKeN", "http://localhost.evil.example/SeCrEtToKeN", "https://a b/SeCrEtToKeN"] {
            let e = Config::parse(&format!("FeedFile f\nWebhookUrl {bad}"), Path::new("")).unwrap_err();
            assert!(e.starts_with("line 2: WebhookUrl:") && !e.contains("SeCrEt"), "{e}");
        }
        // a line with only the address, or a mistyped separator
        for line in [URL.to_owned(), format!("WebhookUrl:{URL}")] {
            let e = Config::parse(&line, Path::new("")).unwrap_err();
            assert!(!e.contains("SeCrEt"), "{e}");
        }
        for ok in ["http://127.0.0.1:8099/hook", "http://localhost/hook", URL] {
            assert!(Secret::url(ok).is_ok(), "{ok}");
        }
        let s = Secret::url(URL).unwrap();
        assert_eq!(format!("{s:?}"), "<webhook>");
        assert_eq!(s.redact(&format!("bad uri {URL}?wait=true and SeCrEtToKeN-abc_def")), "bad uri <webhook>?wait=true and <token>");
    }
}
