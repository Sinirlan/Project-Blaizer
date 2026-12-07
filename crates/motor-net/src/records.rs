//! The leaderboard (#816, our design): every official finisher of a race room and every official weekly lap, kept
//! in `RecordsDir/records.txt` for the web interface's `/api/records` (`web.rs`; the contract is
//! `docs/records-api.md`, motorhead.cc's Highscores page reads it).
//!
//! - **What counts:** a finisher whose game passes the weekly challenge's pinned reference
//!   (`daily::store::Reference::official`: the pinned track and car files and the default tuning). Without a pinned
//!   reference (no `daily pin` yet, or `Daily off`) nothing is official and nothing is kept.
//! - **Who:** the player's hashed key when it has one (`k:` + hex, the weekly challenge's hash), else its name in lower
//!   case (`n:` + name). The newest name of a player is the one shown; the hash is never published.
//! - **The file** is append-only, one `Record` a line (`render` / `parse`), read whole at the start (`open`; a line
//!   that cannot be read is skipped and counted). `strike` rewrites it without a player's lines. The server's
//!   `records_writer` thread does the writing, never the relay.
//! - **The Board** (memory) holds only each player's best per track and car (laps) and per track, laps and car
//!   (races), so it stays as small as players × tracks × cars whatever the file's length. No I/O.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;

use crate::daily::store::{parse_stamp, stamp, KeyHash};
use crate::proto::{CAR_MAX, NAME_CHARS, TRACK_MAX};
use crate::wire::clean;

pub const FILE: &str = "records.txt";
/// The places a table gives (`RecordsTop`), and the most it may be set to.
pub const TOP_DEFAULT: usize = 10;
pub const TOP_MAX: usize = 100;
/// The game's names of tracks 1.. (`TrackName`, `Game/TrackN.trk`) and cars 1.. (`CarName`, `Game/carNN.car`; 11 to
/// 14 are patch 3.0's), as `web/app.js` has them: motor-net reads no game data.
pub const TRACK_NAMES: [&str; TRACK_MAX as usize] = ["RedRock", "NolbyHills", "NeoCity", "Atlantika", "OkkunSpeedway", "Olympos", "RuhrStadt", "Goldbridge"];
pub const CAR_NAMES: [&str; CAR_MAX as usize] = ["Kobra X3", "Adder Mk2", "Python V12", "Serpent", "ASC II", "Avalanche", "ASC", "Resonic", "R-Build 2", "Titan", "Dominator", "Python Menace", "Venom", "SuperBee"];
const HEADER: &str = "# motorhead-server records (#816): TIME SOURCE TRACK CAR LAPS RACE_MS LAP_MS dry|wet WHO NAME\n# One official finisher or weekly lap a line; the server appends. Edit only while the server is stopped.\n";

/// Where a time was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Src {
    /// a race room's race: a race time and its best lap
    Room,
    /// a weekly challenge lap: a best lap only
    Weekly,
}

impl Src {
    pub fn word(self) -> &'static str {
        match self {
            Src::Room => "room",
            Src::Weekly => "weekly",
        }
    }

    fn parse(s: &str) -> Option<Src> {
        match s {
            "room" => Some(Src::Room),
            "weekly" => Some(Src::Weekly),
            _ => None,
        }
    }
}

/// Who a time belongs to: the key's hash, or the name in lower case (spaces as `_`) for a player without a key.
pub fn who(key: Option<&KeyHash>, name: &str) -> String {
    match key {
        Some(k) => format!("k:{k}"),
        // one word in the file: a space in a name becomes `_`
        None => format!("n:{}", name.to_lowercase().replace(char::is_whitespace, "_")),
    }
}

fn who_ok(w: &str) -> bool {
    match w.split_once(':') {
        Some(("k", h)) => KeyHash::parse(h).is_some(),
        Some(("n", n)) => !n.is_empty() && !n.contains(char::is_whitespace),
        _ => false,
    }
}

/// One official result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// ms since 1970, UTC, whole seconds
    pub at_ms: u64,
    pub src: Src,
    pub track: u8,
    pub car: u8,
    /// the race's laps; 0 for a weekly lap
    pub laps: u8,
    /// the race time; 0 for a weekly lap
    pub race_ms: u32,
    /// the best lap
    pub lap_ms: u32,
    /// driven in the rain (light or heavy)
    pub wet: bool,
    /// `who`
    pub who: String,
    pub name: String,
}

impl Record {
    pub fn render(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {} {}\n",
            stamp(self.at_ms),
            self.src.word(),
            self.track,
            self.car,
            self.laps,
            self.race_ms,
            self.lap_ms,
            if self.wet { "wet" } else { "dry" },
            self.who,
            self.name
        )
    }

    /// One line of the file (its end trimmed).
    pub fn parse(line: &str) -> Result<Record, String> {
        let mut f = line.splitn(10, ' ');
        let mut next = |what: &str| f.next().filter(|s| !s.is_empty()).ok_or_else(|| format!("no {what}"));
        let at_ms = parse_stamp(next("time")?).ok_or("bad time")?;
        let src = Src::parse(next("source")?).ok_or("bad source")?;
        let num = |s: &str, what: &str| s.parse::<u32>().map_err(|_| format!("bad {what} \"{s}\""));
        let track = num(next("track")?, "track")?;
        let car = num(next("car")?, "car")?;
        let laps = num(next("laps")?, "laps")?;
        let race_ms = num(next("race time")?, "race time")?;
        let lap_ms = num(next("lap time")?, "lap time")?;
        let wet = match next("weather")? {
            "dry" => false,
            "wet" => true,
            w => return Err(format!("bad weather \"{w}\"")),
        };
        let who = next("player")?.to_owned();
        let name = clean(next("name")?, NAME_CHARS);
        if !(1..=u32::from(TRACK_MAX)).contains(&track) || !(1..=u32::from(CAR_MAX)).contains(&car) || laps > 255 || lap_ms == 0 || !who_ok(&who) || name.is_empty() {
            return Err("a value out of range".into());
        }
        if (src == Src::Room) != (laps > 0 && race_ms > 0) {
            return Err("a room's race needs laps and a race time, a weekly lap neither".into());
        }
        Ok(Record { at_ms, src, track: track as u8, car: car as u8, laps: laps as u8, race_ms, lap_ms, wet, who, name })
    }
}

/// What a table ranks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// the best lap (races and weekly laps)
    Lap,
    /// the race time over this many laps
    Race(u8),
}

/// A player's best of one kind on one track and car.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Best {
    ms: u32,
    at_ms: u64,
    src: Src,
    wet: bool,
    laps: u8,
}

impl Best {
    fn beats(&self, other: &Best) -> bool {
        (self.ms, self.at_ms) < (other.ms, other.at_ms)
    }
}

/// Keep `new` under `k` when it is the first or beats what is there; whether it did.
fn keep<K: std::hash::Hash + Eq>(map: &mut HashMap<K, Best>, k: K, new: Best) -> bool {
    match map.get_mut(&k) {
        Some(old) if !new.beats(old) => false,
        Some(old) => {
            *old = new;
            true
        }
        None => {
            map.insert(k, new);
            true
        }
    }
}

/// One row of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub car: u8,
    pub ms: u32,
    pub at_ms: u64,
    pub src: Src,
    pub wet: bool,
    /// the laps of the race it was set in; 0 for a weekly lap
    pub laps: u8,
}

/// The best times in memory.
#[derive(Debug, Clone, Default)]
pub struct Board {
    /// (track, car, who) -> the best lap
    laps: HashMap<(u8, u8, String), Best>,
    /// (track, laps, car, who) -> the best race
    races: HashMap<(u8, u8, u8, String), Best>,
    /// who -> the newest name and when it was seen
    names: HashMap<String, (String, u64)>,
    /// counts every change: the web's `ETag`
    version: u64,
}

impl Board {
    /// Take a record in; whether the board changed.
    pub fn add(&mut self, r: &Record) -> bool {
        let mut changed = false;
        let name = self.names.entry(r.who.clone()).or_insert_with(|| (String::new(), 0));
        if name.0.is_empty() || r.at_ms >= name.1 {
            changed |= name.0 != r.name;
            *name = (r.name.clone(), r.at_ms);
        }
        let lap = Best { ms: r.lap_ms, at_ms: r.at_ms, src: r.src, wet: r.wet, laps: r.laps };
        changed |= keep(&mut self.laps, (r.track, r.car, r.who.clone()), lap);
        if r.src == Src::Room {
            let race = Best { ms: r.race_ms, at_ms: r.at_ms, src: r.src, wet: r.wet, laps: r.laps };
            changed |= keep(&mut self.races, (r.track, r.laps, r.car, r.who.clone()), race);
        }
        if changed {
            self.version += 1;
        }
        changed
    }

    /// The board of a file's text, and how many lines it could not read.
    pub fn parse(text: &str) -> (Board, usize) {
        let (mut b, mut bad) = (Board::default(), 0);
        for line in text.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            match Record::parse(line) {
                Ok(r) => {
                    b.add(&r);
                }
                Err(_) => bad += 1,
            }
        }
        (b, bad)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// When the newest time on the board was set, ms since 1970; 0 on an empty board.
    pub fn newest_ms(&self) -> u64 {
        self.laps.values().chain(self.races.values()).map(|b| b.at_ms).max().unwrap_or(0)
    }

    /// The fastest `n` players on `track`, one row each (its best over `cars`; every car when `cars` is empty): by
    /// time, then the earlier, then who.
    pub fn top(&self, kind: Kind, track: u8, cars: &[u8], n: usize) -> Vec<Row> {
        let car_ok = |c: u8| cars.is_empty() || cars.contains(&c);
        let mut best: HashMap<&str, (u8, &Best)> = HashMap::new();
        let entries: Vec<(&str, u8, &Best)> = match kind {
            Kind::Lap => self.laps.iter().filter(|((t, c, _), _)| *t == track && car_ok(*c)).map(|((_, c, w), b)| (w.as_str(), *c, b)).collect(),
            Kind::Race(l) => self.races.iter().filter(|((t, ls, c, _), _)| *t == track && *ls == l && car_ok(*c)).map(|((_, _, c, w), b)| (w.as_str(), *c, b)).collect(),
        };
        for (w, c, b) in entries {
            match best.get(w) {
                Some((_, old)) if !b.beats(old) => {}
                _ => {
                    best.insert(w, (c, b));
                }
            }
        }
        let mut rows: Vec<(&str, u8, &Best)> = best.into_iter().map(|(w, (c, b))| (w, c, b)).collect();
        rows.sort_by(|a, b| (a.2.ms, a.2.at_ms, a.0).cmp(&(b.2.ms, b.2.at_ms, b.0)));
        rows.into_iter()
            .take(n)
            .map(|(w, car, b)| Row { name: self.names.get(w).map_or_else(String::new, |n| n.0.clone()), car, ms: b.ms, at_ms: b.at_ms, src: b.src, wet: b.wet, laps: b.laps })
            .collect()
    }

    /// The lap counts that have a race on the board, smallest first.
    pub fn lap_counts(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self.races.keys().map(|k| k.1).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Take out every time of the players now called `name` (any case); who they were, for the file.
    pub fn strike(&mut self, name: &str) -> Vec<String> {
        let gone: Vec<String> = self.names.iter().filter(|(_, (n, _))| n.eq_ignore_ascii_case(name)).map(|(w, _)| w.clone()).collect();
        if gone.is_empty() {
            return gone;
        }
        self.laps.retain(|k, _| !gone.contains(&k.2));
        self.races.retain(|k, _| !gone.contains(&k.3));
        for w in &gone {
            self.names.remove(w);
        }
        self.version += 1;
        gone
    }
}

/// What the writer does with the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Append(Vec<Record>),
    /// rewrite the file without these players' lines
    Strike(Vec<String>),
}

impl Job {
    pub fn run(&self, dir: &Path) -> io::Result<()> {
        let path = dir.join(FILE);
        match self {
            Job::Append(rows) => {
                let fresh = !path.exists();
                let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
                let mut text = if fresh { HEADER.to_owned() } else { String::new() };
                text.extend(rows.iter().map(Record::render));
                f.write_all(text.as_bytes())?;
                f.sync_data()
            }
            Job::Strike(gone) => {
                let text = match fs::read_to_string(&path) {
                    Ok(t) => t,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e),
                };
                let kept: String = text
                    .lines()
                    .filter(|l| Record::parse(l.trim_end()).map_or(true, |r| !gone.contains(&r.who)))
                    .flat_map(|l| [l, "\n"])
                    .collect();
                let tmp = dir.join(format!("{FILE}.tmp"));
                let mut f = fs::File::create(&tmp)?;
                f.write_all(kept.as_bytes())?;
                f.sync_all()?;
                fs::rename(&tmp, &path)
            }
        }
    }
}

/// Open the records at the server's start: make the folder if it is not there and read the file. A folder that
/// cannot be used is an error; lines that cannot be read are skipped (their count is the second value).
pub fn open(dir: &Path) -> Result<(Board, usize), String> {
    crate::archive::probe(dir)?;
    let path = dir.join(FILE);
    match fs::read_to_string(&path) {
        Ok(t) => Ok(Board::parse(&t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((Board::default(), 0)),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn rec(who: &str, name: &str, track: u8, car: u8, laps: u8, race_ms: u32, lap_ms: u32, at_s: u64) -> Record {
        let src = if laps == 0 { Src::Weekly } else { Src::Room };
        Record { at_ms: at_s * 1000, src, track, car, laps, race_ms, lap_ms, wet: false, who: who.into(), name: name.into() }
    }

    #[test]
    fn a_record_line_round_trips() {
        let mut r = rec(&who(None, "Capelle the GT"), "Capelle the GT", 8, 13, 5, 180_000, 34_980, 1_764_936_000);
        r.wet = true;
        let line = r.render();
        assert!(line.starts_with("2025-12-05T12:00:00Z room 8 13 5 180000 34980 wet n:capelle_the_gt Capelle the GT"), "{line}");
        assert_eq!(Record::parse(line.trim_end()), Ok(r));
        let w = rec(&format!("k:{}", "ab".repeat(16)), "Raptor", 2, 1, 0, 0, 58_860, 1_000);
        assert_eq!(Record::parse(w.render().trim_end()), Ok(w));
        for bad in ["", "2025-12-05T12:00:00Z room 9 13 5 1 1 dry n:a A", "2025-12-05T12:00:00Z room 8 13 0 0 1 dry n:a A", "2025-12-05T12:00:00Z weekly 8 13 3 9 1 dry n:a A", "2025-12-05T12:00:00Z room 8 13 5 1 1 damp n:a A", "2025-12-05T12:00:00Z room 8 13 5 1 1 dry x:a A", "2025-12-05T12:00:00Z room 8 13 5 1 1 dry n:a"] {
            assert!(Record::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_table_has_each_players_best_once() {
        let mut b = Board::default();
        assert!(b.add(&rec("n:a", "A", 8, 13, 5, 180_000, 35_000, 10)));
        assert!(!b.add(&rec("n:a", "A", 8, 13, 5, 181_000, 35_500, 11)), "slower: nothing changes");
        assert!(b.add(&rec("n:a", "A", 8, 1, 5, 190_000, 34_000, 12)), "another car");
        assert!(b.add(&rec("n:b", "B", 8, 13, 3, 110_000, 35_000, 9)));
        assert!(b.add(&rec("n:c", "C", 8, 13, 0, 0, 36_000, 9)), "a weekly lap");
        assert!(b.add(&rec("n:d", "D", 7, 13, 5, 100_000, 30_000, 9)), "another track");
        let lap = b.top(Kind::Lap, 8, &[], 10);
        let got: Vec<_> = lap.iter().map(|r| (r.name.as_str(), r.car, r.ms, r.src)).collect();
        // A's best over all cars; B before A's 35.000 on car 13 by date would matter only with the same car filter
        assert_eq!(got, [("A", 1, 34_000, Src::Room), ("B", 13, 35_000, Src::Room), ("C", 13, 36_000, Src::Weekly)]);
        let car13: Vec<_> = b.top(Kind::Lap, 8, &[13], 10).iter().map(|r| (r.name.clone(), r.ms)).collect();
        assert_eq!(car13, [("B".to_owned(), 35_000), ("A".to_owned(), 35_000), ("C".to_owned(), 36_000)], "equal times: the earlier first");
        let race5: Vec<_> = b.top(Kind::Race(5), 8, &[], 10).iter().map(|r| (r.name.clone(), r.ms)).collect();
        assert_eq!(race5, [("A".to_owned(), 180_000)]);
        // a lap row says in which race it was set; a weekly lap in none
        assert_eq!(lap.iter().map(|r| r.laps).collect::<Vec<_>>(), [5, 3, 0]);
        assert_eq!((b.newest_ms(), Board::default().newest_ms()), (12_000, 0));
        assert_eq!(b.top(Kind::Lap, 8, &[], 2).len(), 2);
        assert_eq!(b.lap_counts(), [3, 5]);
    }

    #[test]
    fn the_newest_name_is_shown_and_strike_takes_a_player_out() {
        let mut b = Board::default();
        b.add(&rec("k:1", "Old", 8, 13, 5, 180_000, 35_000, 10));
        b.add(&rec("k:1", "New", 8, 13, 5, 190_000, 36_000, 20));
        b.add(&rec("n:b", "B", 8, 13, 5, 185_000, 35_500, 10));
        assert_eq!(b.top(Kind::Race(5), 8, &[], 10)[0].name, "New");
        let v = b.version();
        assert_eq!(b.strike("new"), ["k:1"]);
        assert!(b.version() > v);
        assert_eq!(b.top(Kind::Lap, 8, &[], 10).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["B"]);
        assert!(b.strike("nobody").is_empty());
    }

    #[test]
    fn the_file_is_appended_read_back_and_struck() {
        let dir = std::env::temp_dir().join(format!("motor-net-records-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(open(&dir).map(|(b, bad)| (b.version(), bad)), Ok((0, 0)));
        Job::Append(vec![rec("n:a", "A", 8, 13, 5, 180_000, 35_000, 10), rec("n:b", "B", 8, 13, 5, 185_000, 35_500, 10)]).run(&dir).unwrap();
        Job::Append(vec![rec("n:a", "A", 8, 13, 5, 170_000, 34_000, 20)]).run(&dir).unwrap();
        fs::OpenOptions::new().append(true).open(dir.join(FILE)).unwrap().write_all(b"garbage line\n").unwrap();
        let (b, bad) = open(&dir).unwrap();
        assert_eq!((b.top(Kind::Race(5), 8, &[], 10).iter().map(|r| r.ms).collect::<Vec<_>>(), bad), (vec![170_000, 185_000], 1));
        Job::Strike(vec!["n:a".into()]).run(&dir).unwrap();
        let (b, bad) = open(&dir).unwrap();
        assert_eq!((b.top(Kind::Lap, 8, &[], 10).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), bad), (vec!["B"], 1), "a line it cannot read is kept");
        let _ = fs::remove_dir_all(&dir);
    }
}
