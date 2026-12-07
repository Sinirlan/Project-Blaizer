//! The weekly challenge's feed (#784, our design): what happened this week, one JSON line each, appended to `FeedFile`.
//! `motorhead-discord` (a program of its own, on the server's host) follows the file and posts to a Discord webhook. The
//! server does no HTTP for it and never holds the webhook's secret.
//!
//! - **What is told:** a new week (`WeekRolled`), a lap that takes a place in the top 10 or improves the leader's time
//!   (`Lap`), blind Sunday starting, the week's final top 10 with the tier promotions, a season's podium.
//! - **Names only:** a line holds the players' names, never their key hashes, and no address.
//! - **Nothing blind Sunday hides:** a lap that is hidden from the public (`Daily::hidden`) is not told, nor is a time
//!   that is hidden told as somebody's old time or the gap to it.
//! - **Once:** each line has a `key` that is the same for the same event. The server remembers the last `KEEP` keys of the
//!   file across a restart (`open`) and tells an event with a known key no more; the poster also drops a key it has posted.
//!
//! `Daily` does no I/O: `Feed::drain` gives the lines and the server's feed writer appends them (`append`).

use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::records::{CAR_NAMES, TRACK_NAMES};
use crate::weather::Weather;
use crate::web::q;

/// Keys kept in memory (and read back from the file's end at the start).
pub const KEEP: usize = 500;
/// How much of the file's end `open` reads for them.
const TAIL_BYTES: u64 = 512 * 1024;
/// Format version of a line (`"v"`).
pub const VERSION: u32 = 1;

/// The week an event belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekInfo {
    /// `2026-W49`
    pub week: String,
    pub track: u8,
    pub car: u8,
    pub weather: Weather,
}

impl WeekInfo {
    fn json(&self) -> String {
        fn name<'a>(names: &[&'a str], n: u8) -> &'a str {
            names.get(usize::from(n).wrapping_sub(1)).copied().unwrap_or("?")
        }
        format!("\"week\":{},\"track\":{},\"track_name\":{},\"car\":{},\"car_name\":{},\"weather\":{}", q(&self.week), self.track, q(name(&TRACK_NAMES, self.track)), self.car, q(name(&CAR_NAMES, self.car)), q(self.weather.name()))
    }
}

/// A row of a top-10 table as the public sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub place: u32,
    pub name: String,
    pub ms: u32,
    pub official: bool,
    /// the week's points for this place (the final table only)
    pub points: Option<u32>,
    /// the reputation tier's name (the final table only)
    pub tier: Option<&'static str>,
}

impl Place {
    fn json(&self) -> String {
        let mut s = format!("{{\"place\":{},\"name\":{},\"ms\":{},\"official\":{}", self.place, q(&self.name), self.ms, self.official);
        if let Some(p) = self.points {
            s.push_str(&format!(",\"points\":{p}"));
        }
        if let Some(t) = self.tier {
            s.push_str(&format!(",\"tier\":{}", q(t)));
        }
        s.push('}');
        s
    }
}

/// Something worth telling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// a week was rolled (also an admin's `daily reroll`)
    WeekRolled { info: WeekInfo, attempts: u32, ends_ms: u64, blind: bool },
    /// a driver's week best got better and took a place in the top 10, or improved the leader's time
    Lap {
        info: WeekInfo,
        name: String,
        ms: u32,
        official: bool,
        /// the place before (`None`: first lap of the week) and now
        from: Option<u32>,
        to: u32,
        /// the driver's own best before, when it was public
        prev_ms: Option<u32>,
        /// the leader's time before this lap, when it was public (`ms - leader_ms` is the gap)
        leader_ms: Option<u32>,
        /// who this lap passed: up to 3 drivers, the ones that were just ahead of the driver's old place
        passed: Vec<String>,
        /// the public top 10 after the lap
        top: Vec<Place>,
        drivers: u32,
        at_ms: u64,
    },
    /// the last 24 hours of the week have started: the top 10 hides new times
    BlindStarted { info: WeekInfo, ends_ms: u64, hidden: u32 },
    /// the week is over: the final top 10, and who reached a higher tier
    WeekFinal { info: WeekInfo, drivers: u32, top: Vec<Place>, ups: Vec<TierUp> },
    /// a season ended: its podium
    SeasonOver { season: String, podium: Vec<String> },
}

/// A driver who reached a higher tier when the week was awarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierUp {
    pub name: String,
    pub from: &'static str,
    pub to: &'static str,
}

impl Notice {
    /// The line's `kind`.
    pub fn kind(&self) -> &'static str {
        match self {
            Notice::WeekRolled { .. } => "week_rolled",
            Notice::Lap { .. } => "lap",
            Notice::BlindStarted { .. } => "blind_started",
            Notice::WeekFinal { .. } => "week_final",
            Notice::SeasonOver { .. } => "season_over",
        }
    }

    /// The same for the same event, also after a restart; no key hash and no name in it.
    pub fn key(&self) -> String {
        match self {
            Notice::WeekRolled { info, .. } => format!("roll-{}-t{}c{}", info.week, info.track, info.car),
            Notice::Lap { info, at_ms, ms, to, .. } => format!("lap-{}-{at_ms}-{ms}-{to}", info.week),
            Notice::BlindStarted { info, .. } => format!("blind-{}", info.week),
            Notice::WeekFinal { info, .. } => format!("final-{}", info.week),
            Notice::SeasonOver { season, .. } => format!("season-{season}"),
        }
    }

    /// One line of the file (no line break in it), told at `at_ms` (ms since 1970, UTC).
    pub fn to_json(&self, at_ms: u64) -> String {
        let head = format!("{{\"v\":{VERSION},\"key\":{},\"kind\":\"{}\",\"at_ms\":{at_ms}", q(&self.key()), self.kind());
        let rows = |v: &[Place]| v.iter().map(Place::json).collect::<Vec<_>>().join(",");
        let names = |v: &[String]| v.iter().map(|n| q(n)).collect::<Vec<_>>().join(",");
        let opt = |v: Option<u32>| v.map_or_else(|| "null".to_owned(), |v| v.to_string());
        let body = match self {
            Notice::WeekRolled { info, attempts, ends_ms, blind } => format!("{},\"attempts\":{attempts},\"ends_ms\":{ends_ms},\"blind\":{blind}", info.json()),
            Notice::Lap { info, name, ms, official, from, to, prev_ms, leader_ms, passed, top, drivers, at_ms } => format!(
                "{},\"name\":{},\"ms\":{ms},\"official\":{official},\"from\":{},\"to\":{to},\"prev_ms\":{},\"leader_ms\":{},\"lap_at_ms\":{at_ms},\"passed\":[{}],\"drivers\":{drivers},\"top\":[{}]",
                info.json(),
                q(name),
                opt(*from),
                opt(*prev_ms),
                opt(*leader_ms),
                names(passed),
                rows(top)
            ),
            Notice::BlindStarted { info, ends_ms, hidden } => format!("{},\"ends_ms\":{ends_ms},\"hidden\":{hidden}", info.json()),
            Notice::WeekFinal { info, drivers, top, ups } => {
                let ups = ups.iter().map(|u| format!("{{\"name\":{},\"from\":{},\"to\":{}}}", q(&u.name), q(u.from), q(u.to))).collect::<Vec<_>>().join(",");
                format!("{},\"drivers\":{drivers},\"top\":[{}],\"tier_ups\":[{ups}]", info.json(), rows(top))
            }
            Notice::SeasonOver { season, podium } => format!("\"season\":{},\"podium\":[{}]", q(season), names(podium)),
        };
        format!("{head},{body}}}")
    }
}

/// The notices of a server: those not told yet, and the keys of those told (also by an earlier run of the server).
#[derive(Debug, Clone, Default)]
pub struct Feed {
    on: bool,
    seen: VecDeque<String>,
    lines: Vec<String>,
}

impl Feed {
    /// A feed that is on (`FeedFile` is set), that knows the keys `open` read.
    pub fn new(on: bool, seen: Vec<String>) -> Feed {
        let skip = seen.len().saturating_sub(KEEP);
        Feed { on, seen: seen.into_iter().skip(skip).collect(), lines: Vec::new() }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Tell `n` at `at_ms`, unless the feed is off or its key is known. Whether it was told.
    pub fn push(&mut self, n: &Notice, at_ms: u64) -> bool {
        if !self.on {
            return false;
        }
        let key = n.key();
        if self.seen.contains(&key) {
            return false;
        }
        if self.seen.len() == KEEP {
            self.seen.pop_front();
        }
        self.seen.push_back(key);
        self.lines.push(n.to_json(at_ms / 1000 * 1000));
        true
    }

    /// The lines told since the last call, oldest first.
    pub fn drain(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }
}

/// The keys in the last `KEEP` lines of `text` (a line that is not one of ours, or cut off, has none).
pub fn keys(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = text.lines().filter_map(key_of).collect();
    let skip = keys.len().saturating_sub(KEEP);
    keys.drain(..skip);
    keys
}

/// The `key` of a line `to_json` made.
fn key_of(line: &str) -> Option<String> {
    let rest = line.strip_prefix("{\"v\":")?;
    let rest = rest[rest.find("\"key\":\"")? + 7..].to_owned();
    let end = rest.find('"')?;
    // a key has only letters, digits and dashes: nothing in it is escaped
    Some(rest[..end].to_owned())
}

/// The start: make the file's folder and the file if they are not there, check that it can be appended to, and read the
/// keys of its end. A file or folder that cannot be used is an error (it stops the server's start, like the records').
pub fn open(path: &Path) -> io::Result<Vec<String>> {
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder)?;
    }
    let mut f = OpenOptions::new().create(true).read(true).append(true).open(path)?;
    let len = f.metadata()?.len();
    let from = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut tail)?;
    let text = String::from_utf8_lossy(&tail);
    // a cut at the start of the window may be in the middle of a line
    let text = if from > 0 { text.split_once('\n').map_or("", |(_, rest)| rest) } else { &text };
    Ok(keys(text))
}

/// Append `lines` (each ends with a line break here) to the file and sync it.
pub fn append(path: &Path, lines: &[String]) -> io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    let mut text = String::new();
    for l in lines {
        text.push_str(l);
        text.push('\n');
    }
    f.write_all(text.as_bytes())?;
    f.sync_data()
}

// ---- Daily's side: what it tells, and when ----

use std::collections::BTreeMap;

use super::calendar::Week;
use super::reputation::{Season, Tier};
use super::standings::{self, See, Standing, BLIND_TOP};
use super::store::KeyHash;
use super::Daily;

impl Daily {
    /// The lines the feed has to append since the last call (empty while `FeedFile` is not set).
    pub fn drain_feed(&mut self) -> Vec<String> {
        self.feed.drain()
    }

    fn week_info(&self, week: Week) -> Option<WeekInfo> {
        self.weeks.iter().find(|w| w.week == week).map(|w| WeekInfo { week: week.to_string(), track: w.track, car: w.car, weather: w.weather })
    }

    /// The newest week was rolled (also by `reroll`).
    pub(super) fn feed_roll(&mut self, unix_ms: u64) {
        let Some(w) = self.weeks.last() else { return };
        let (week, attempts) = (w.week, w.attempts);
        let Some(info) = self.week_info(week) else { return };
        self.feed.push(&Notice::WeekRolled { info, attempts, ends_ms: week.ends_at_ms(), blind: self.cfg.blind }, unix_ms);
    }

    /// Blind Sunday has started (once a week; a restart does not tell it again, see `Feed`).
    pub(super) fn feed_blind(&mut self, unix_ms: u64) {
        let Some(week) = self.weeks.last().map(|w| w.week) else { return };
        if !self.feed.on() || !self.cfg.blind || self.blind_sent == Some(week) || week != Week::of_unix_ms(unix_ms) || unix_ms < standings::blind_from_ms(week) {
            return;
        }
        self.blind_sent = Some(week);
        if let Some(info) = self.week_info(week) {
            self.feed.push(&Notice::BlindStarted { info, ends_ms: week.ends_at_ms(), hidden: BLIND_TOP }, unix_ms);
        }
    }

    /// A lap of `hash` was booked: tell it when the driver's week best got better and it took a place in the top 10 or
    /// improved the leader's time. `before` is the week's standings from before the lap.
    pub(super) fn feed_lap(&mut self, week: Week, hash: KeyHash, before: &[Standing], unix_ms: u64) {
        let Some(info) = self.week_info(week) else { return };
        let after = self.books.get(&week).map(standings::week).unwrap_or_default();
        let Some(i) = after.iter().position(|s| s.hash == hash) else { return };
        let me = after[i];
        let old = before.iter().position(|s| s.hash == hash);
        if !old.map(|o| before[o]).is_none_or(|w| me.lap.ms < w.lap.ms || (me.official && !w.official)) {
            return;
        }
        let (to, from) = (i as u32 + 1, old.map(|o| o as u32 + 1));
        // a place gained or the lead; nothing blind Sunday hides
        if to > BLIND_TOP || !(to == 1 || from.is_none_or(|f| to < f)) || self.hidden(week, &me, to, See::Public) {
            return;
        }
        let public = |rows: &[Standing], k: usize| !self.hidden(week, &rows[k], k as u32 + 1, See::Public);
        let prev_ms = old.filter(|&o| public(before, o)).map(|o| before[o].lap.ms);
        let leader_ms = (!before.is_empty() && public(before, 0)).then(|| before[0].lap.ms);
        let passed: Vec<String> = (i..old.unwrap_or(before.len())).filter(|&k| k < before.len() && public(before, k)).take(3).map(|k| self.name(&before[k].hash)).collect();
        let top: Vec<Place> = after
            .iter()
            .enumerate()
            .take(BLIND_TOP as usize)
            .filter(|(k, s)| !self.hidden(week, s, *k as u32 + 1, See::Public))
            .map(|(k, s)| Place { place: k as u32 + 1, name: self.name(&s.hash), ms: s.lap.ms, official: s.official, points: None, tier: None })
            .collect();
        let notice = Notice::Lap { info, name: self.name(&hash), ms: me.lap.ms, official: me.official, from, to, prev_ms, leader_ms, passed, top, drivers: after.len() as u32, at_ms: me.lap.at_ms };
        self.feed.push(&notice, unix_ms);
    }

    /// The tiers of the players with a lap in `week`, before the week is awarded.
    pub(super) fn feed_tiers(&self, week: Week) -> BTreeMap<KeyHash, Tier> {
        if !self.feed.on() {
            return BTreeMap::new();
        }
        self.books.get(&week).map(standings::week).unwrap_or_default().iter().map(|s| (s.hash, Tier::of(self.rep.get(&s.hash).total))).collect()
    }

    /// `week` is final (its Sunday is awarded): its top 10 and the tier promotions, given the tiers from before.
    pub(super) fn feed_final(&mut self, week: Week, before: &BTreeMap<KeyHash, Tier>, unix_ms: u64) {
        let (Some(info), Some(book)) = (self.week_info(week), self.books.get(&week)) else { return };
        let rows = standings::week(book);
        if rows.is_empty() {
            return;
        }
        let points = standings::place_points(&rows, &standings::WEEK_POINTS);
        let tier = |h: &KeyHash| Tier::of(self.rep.get(h).total);
        let top = rows
            .iter()
            .zip(&points)
            .enumerate()
            .take(BLIND_TOP as usize)
            .map(|(k, (s, p))| Place { place: k as u32 + 1, name: self.name(&s.hash), ms: s.lap.ms, official: s.official, points: Some(*p), tier: Some(tier(&s.hash).name()) })
            .collect();
        let ups = rows
            .iter()
            .filter_map(|s| {
                let (was, now) = (before.get(&s.hash).copied()?, tier(&s.hash));
                (now > was).then(|| TierUp { name: self.name(&s.hash), from: was.name(), to: now.name() })
            })
            .collect();
        let notice = Notice::WeekFinal { info, drivers: rows.len() as u32, top, ups };
        self.feed.push(&notice, unix_ms);
    }

    /// `season` ended: its podium.
    pub(super) fn feed_season(&mut self, season: Season, unix_ms: u64) {
        let Some((s, top)) = self.rep.last_season().filter(|(s, _)| *s == season) else { return };
        let notice = Notice::SeasonOver { season: s.to_string(), podium: top.iter().map(|h| self.name(h)).collect() };
        self.feed.push(&notice, unix_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> WeekInfo {
        WeekInfo { week: "2026-W49".into(), track: 8, car: 3, weather: Weather::Light }
    }

    fn lap(name: &str) -> Notice {
        Notice::Lap {
            info: info(),
            name: name.into(),
            ms: 83_450,
            official: true,
            from: Some(3),
            to: 1,
            prev_ms: Some(84_000),
            leader_ms: None,
            passed: vec!["Bob \"B\"".into()],
            top: vec![Place { place: 1, name: name.into(), ms: 83_450, official: true, points: None, tier: None }],
            drivers: 12,
            at_ms: 1_764_900_000_000,
        }
    }

    #[test]
    fn a_line_is_one_json_object_with_names_and_no_markup() {
        let line = lap("<b>Ann</b>").to_json(1_764_900_001_999);
        assert!(!line.contains('\n') && !line.contains('<'), "{line}");
        assert!(line.starts_with("{\"v\":1,\"key\":\"lap-2026-W49-1764900000000-83450-1\",\"kind\":\"lap\",\"at_ms\":1764900001999,\"week\":\"2026-W49\",\"track\":8,\"track_name\":\"Goldbridge\",\"car\":3,\"car_name\":\"Python V12\",\"weather\":\"light\","), "{line}");
        assert!(line.contains("\"from\":3,\"to\":1,\"prev_ms\":84000,\"leader_ms\":null,"), "{line}");
        assert!(line.contains("\"passed\":[\"Bob \\\"B\\\"\"]") && line.contains("\\u003cb\\u003eAnn"), "{line}");
        assert!(line.ends_with("\"drivers\":12,\"top\":[{\"place\":1,\"name\":\"\\u003cb\\u003eAnn\\u003c/b\\u003e\",\"ms\":83450,\"official\":true}]}"), "{line}");
        assert_eq!(key_of(&line).as_deref(), Some("lap-2026-W49-1764900000000-83450-1"));
    }

    #[test]
    fn every_kind_has_its_own_key_and_no_key_hash() {
        let all = [
            Notice::WeekRolled { info: info(), attempts: 10, ends_ms: 1_765_152_000_000, blind: true },
            lap("Ann"),
            Notice::BlindStarted { info: info(), ends_ms: 1_765_152_000_000, hidden: 10 },
            Notice::WeekFinal { info: info(), drivers: 3, top: vec![Place { place: 1, name: "Ann".into(), ms: 80_000, official: true, points: Some(50), tier: Some("Pro") }], ups: vec![TierUp { name: "Ann".into(), from: "Club", to: "Pro" }] },
            Notice::SeasonOver { season: "2026-Q4".into(), podium: vec!["Ann".into(), "Bob".into()] },
        ];
        let keys: Vec<String> = all.iter().map(Notice::key).collect();
        assert_eq!(keys, ["roll-2026-W49-t8c3", "lap-2026-W49-1764900000000-83450-1", "blind-2026-W49", "final-2026-W49", "season-2026-Q4"]);
        for n in &all {
            let line = n.to_json(1_000);
            assert!(line.starts_with('{') && line.ends_with('}') && !line.contains('\n'), "{line}");
            assert_eq!(key_of(&line), Some(n.key()));
        }
        assert!(all[3].to_json(0).contains("\"points\":50,\"tier\":\"Pro\"}],\"tier_ups\":[{\"name\":\"Ann\",\"from\":\"Club\",\"to\":\"Pro\"}]"));
        assert!(all[4].to_json(0).ends_with("\"season\":\"2026-Q4\",\"podium\":[\"Ann\",\"Bob\"]}"));
    }

    #[test]
    fn an_event_is_told_once_and_a_feed_that_is_off_tells_nothing() {
        let n = Notice::BlindStarted { info: info(), ends_ms: 5, hidden: 10 };
        let mut off = Feed::new(false, Vec::new());
        assert!(!off.push(&n, 1) && off.drain().is_empty());
        let mut f = Feed::new(true, Vec::new());
        assert!(f.push(&n, 1_234_567) && !f.push(&n, 2_000_000));
        let lines = f.drain();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("\"at_ms\":1234000,"), "whole seconds: {}", lines[0]);
        assert!(f.drain().is_empty());
        // after a restart the keys of the file are known
        let mut again = Feed::new(true, keys(&lines.join("\n")));
        assert!(!again.push(&n, 3_000_000) && again.drain().is_empty());
    }

    #[test]
    fn only_the_newest_keys_are_kept() {
        let mut f = Feed::new(true, Vec::new());
        for i in 0..KEEP as u32 + 5 {
            f.push(&Notice::SeasonOver { season: format!("s{i}"), podium: Vec::new() }, 0);
        }
        // the oldest was forgotten (told again), the newest is known
        assert!(f.push(&Notice::SeasonOver { season: "s0".into(), podium: Vec::new() }, 0));
        assert!(!f.push(&Notice::SeasonOver { season: format!("s{}", KEEP + 4), podium: Vec::new() }, 0));
        assert_eq!(f.seen.len(), KEEP);
        // a restart reads back the newest KEEP keys of a longer file
        let text = f.drain().join("\n");
        assert_eq!(keys(&text).len(), KEEP);
        // a line that is not ours, or cut off, has no key
        assert!(keys("# hello\n{\"v\":1,\"ke").is_empty());
    }

    #[test]
    fn the_file_is_made_appended_and_read_back() {
        let dir = std::env::temp_dir().join(format!("motor-net-feed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub").join("feed.txt");
        assert_eq!(open(&path).unwrap(), Vec::<String>::new());
        let n = Notice::BlindStarted { info: info(), ends_ms: 5, hidden: 10 };
        append(&path, &[n.to_json(1_000), lap("Ann").to_json(2_000)]).unwrap();
        assert_eq!(open(&path).unwrap(), vec![n.key(), lap("Ann").key()]);
        // a file that is not there and cannot be made (its folder is a file) stops the start
        assert!(open(&path.join("x")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
