//! The weekly challenge's lap results of one week (#578 phase 2a, our design): for every day and player, the attempts
//! used and the best official and unofficial lap. They are kept in the week's file (`weeks/YYYY-Www.txt`) below the
//! roll, one line per player and day:
//!
//! ```text
//! Lap 2026-11-18 HASH used=4 official=83456@2026-11-18T12:34:56Z unofficial=-
//! ```
//!
//! `official` / `unofficial` are a lap time in ms and when it was set (UTC, whole seconds); `-` = none. An unofficial
//! lap is one driven with changed physics tuning or files (`Daily::official`): it is listed and earns nothing (decided
//! with the user 2026-11-20; the tables and points are `standings`). Of two equal times the one set first is the better.
//!
//! Phase 2b adds a player's last look at the week (`Daily::seen`), so the next visit can say how the rank changed:
//!
//! ```text
//! Seen HASH rank=12 at=2026-11-18T12:34:56Z
//! ```

use std::collections::BTreeMap;

use super::calendar::{Day, Week};
use super::store::{parse_stamp, stamp, KeyHash};

const LAP_HEADER: &str = "# Lap DAY HASH used=N official=MS@TIME|- unofficial=MS@TIME|-: a player's attempts used and best laps (ms) of a day\n";
const SEEN_HEADER: &str = "# Seen HASH rank=N|- at=TIME: the player's week rank at the last visit\n";

/// One lap: its time and when it was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LapRec {
    pub ms: u32,
    /// ms since 1970, UTC, whole seconds
    pub at_ms: u64,
}

impl LapRec {
    /// The faster one; of equal times the one set first.
    pub(super) fn better(a: Option<LapRec>, b: LapRec) -> LapRec {
        match a {
            Some(a) if (a.ms, a.at_ms) <= (b.ms, b.at_ms) => a,
            _ => b,
        }
    }

    fn render(r: Option<LapRec>) -> String {
        r.map_or_else(|| "-".into(), |r| format!("{}@{}", r.ms, stamp(r.at_ms)))
    }

    fn parse(v: &str) -> Option<Option<LapRec>> {
        if v == "-" {
            return Some(None);
        }
        let (ms, at) = v.split_once('@')?;
        let ms = ms.parse::<u32>().ok().filter(|_| ms.bytes().all(|c| c.is_ascii_digit()))?;
        Some(Some(LapRec { ms, at_ms: parse_stamp(at)? }))
    }
}

/// A player's day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entry {
    /// attempts started (an attempt counts from the start of its lap)
    pub used: u32,
    pub official: Option<LapRec>,
    pub unofficial: Option<LapRec>,
}

impl Entry {
    /// The best lap of either kind, and whether it is official.
    pub fn best(&self) -> Option<(LapRec, bool)> {
        match (self.official, self.unofficial) {
            (Some(o), Some(u)) => Some(if (u.ms, u.at_ms) < (o.ms, o.at_ms) { (u, false) } else { (o, true) }),
            (Some(o), None) => Some((o, true)),
            (None, Some(u)) => Some((u, false)),
            (None, None) => None,
        }
    }
}

/// A player's last look at the week's standings (`Daily::seen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// the place in THIS WEEK then; `None` = no time yet
    pub rank: Option<u32>,
    /// ms since 1970, UTC, whole seconds
    pub at_ms: u64,
}

/// The week's results, by day and player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub week: Week,
    entries: BTreeMap<(Day, KeyHash), Entry>,
    seen: BTreeMap<KeyHash, Seen>,
}

impl Book {
    pub fn new(week: Week) -> Book {
        Book { week, entries: BTreeMap::new(), seen: BTreeMap::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.seen.is_empty()
    }

    pub fn entry(&self, day: Day, hash: &KeyHash) -> Option<&Entry> {
        self.entries.get(&(day, *hash))
    }

    /// The players' entries of `day`, by key hash.
    pub fn day_entries(&self, day: Day) -> impl Iterator<Item = (&KeyHash, &Entry)> {
        self.entries.range((day, KeyHash([0; 16]))..=(day, KeyHash([0xff; 16]))).map(|((_, h), e)| (h, e))
    }

    /// Every player's days, by day and then key hash.
    pub fn entries(&self) -> impl Iterator<Item = (Day, &KeyHash, &Entry)> {
        self.entries.iter().map(|((d, h), e)| (*d, h, e))
    }

    /// Player `hash` started an attempt on `day`.
    pub fn spend(&mut self, day: Day, hash: KeyHash) {
        self.entries.entry((day, hash)).or_default().used += 1;
    }

    /// Player `hash` drove a valid lap of `ms` on `day` at `unix_ms`. Whether it is that day's new best of its kind.
    pub fn lap(&mut self, day: Day, hash: KeyHash, ms: u32, official: bool, unix_ms: u64) -> bool {
        let e = self.entries.entry((day, hash)).or_default();
        let slot = if official { &mut e.official } else { &mut e.unofficial };
        let rec = LapRec { ms, at_ms: unix_ms / 1000 * 1000 };
        let best = LapRec::better(*slot, rec);
        let new = best == rec && *slot != Some(rec);
        *slot = Some(best);
        new
    }

    /// Player `hash`'s laps no longer count (an admin's `daily strike`); the attempts stay used. The days that had one.
    pub fn strike(&mut self, hash: &KeyHash) -> Vec<Day> {
        let mut days = Vec::new();
        for ((d, _), e) in self.entries.iter_mut().filter(|((_, h), _)| h == hash) {
            if e.official.take().is_some() | e.unofficial.take().is_some() {
                days.push(*d);
            }
        }
        days
    }

    /// The player's best lap of the week, and whether it is official.
    pub fn best(&self, hash: &KeyHash) -> Option<(LapRec, bool)> {
        self.entries.iter().filter(|((_, h), _)| h == hash).filter_map(|(_, e)| e.best()).min_by_key(|(r, _)| (r.ms, r.at_ms))
    }

    /// Attempts the player used this week.
    pub fn used(&self, hash: &KeyHash) -> u32 {
        self.entries.iter().filter(|((_, h), _)| h == hash).map(|(_, e)| e.used).sum()
    }

    /// Player `hash`'s last look at the week.
    pub fn seen(&self, hash: &KeyHash) -> Option<&Seen> {
        self.seen.get(hash)
    }

    /// Player `hash` looked at the week at `unix_ms`, at `rank`. Whether that changed anything.
    pub fn set_seen(&mut self, hash: KeyHash, rank: Option<u32>, unix_ms: u64) -> bool {
        let new = Seen { rank, at_ms: unix_ms / 1000 * 1000 };
        self.seen.insert(hash, new) != Some(new)
    }

    /// The `Lap` and `Seen` lines (none for an empty book), to go below the roll in the week's file.
    pub fn render(&self) -> String {
        let mut text = String::new();
        if !self.entries.is_empty() {
            text.push_str(LAP_HEADER);
        }
        for ((day, hash), e) in &self.entries {
            text.push_str(&format!("Lap {day} {hash} used={} official={} unofficial={}\n", e.used, LapRec::render(e.official), LapRec::render(e.unofficial)));
        }
        if !self.seen.is_empty() {
            text.push_str(SEEN_HEADER);
        }
        for (hash, s) in &self.seen {
            text.push_str(&format!("Seen {hash} rank={} at={}\n", s.rank.map_or_else(|| "-".into(), |r| r.to_string()), stamp(s.at_ms)));
        }
        text
    }

    /// The `Lap` and `Seen` lines of a week file's text (the roll's lines are `WeekRoll::parse`'s). A bad line, a day
    /// outside the week or a line that is there twice is an error with its number.
    pub fn parse(week: Week, text: &str) -> Result<Book, String> {
        let mut book = Book::new(week);
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            let Some((key, rest)) = line.split_once(' ') else { continue };
            let at = |why: String| format!("line {}: {why}", i + 1);
            if key.eq_ignore_ascii_case("seen") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let [hash, rank, when] = parts.as_slice() else {
                    return Err(at("not Seen HASH rank=N|- at=TIME".into()));
                };
                let hash = KeyHash::parse(hash).ok_or_else(|| at(format!("\"{hash}\" is not a key hash (32 hex digits)")))?;
                let rank = match rank.strip_prefix("rank=") {
                    Some("-") => None,
                    Some(n) => Some(n.parse::<u32>().ok().filter(|v| *v >= 1 && n.bytes().all(|c| c.is_ascii_digit())).ok_or_else(|| at(format!("rank: \"{n}\" is not a place from 1 or -")))?),
                    None => return Err(at(format!("\"{rank}\" is not rank=..."))),
                };
                let at_ms = when.strip_prefix("at=").and_then(parse_stamp).ok_or_else(|| at(format!("\"{when}\" is not at=TIME (2026-11-18T12:34:56Z)")))?;
                if book.seen.insert(hash, Seen { rank, at_ms }).is_some() {
                    return Err(at(format!("Seen {hash} is there twice")));
                }
                continue;
            }
            if !key.eq_ignore_ascii_case("lap") {
                continue;
            }
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let [day, hash, used, official, unofficial] = parts.as_slice() else {
                return Err(at("not Lap DAY HASH used=N official=MS@TIME|- unofficial=MS@TIME|-".into()));
            };
            let day = Day::parse(day).filter(|d| Week::of(*d) == week).ok_or_else(|| at(format!("\"{day}\" is not a day of {week}")))?;
            let hash = KeyHash::parse(hash).ok_or_else(|| at(format!("\"{hash}\" is not a key hash (32 hex digits)")))?;
            let field = |part: &str, key: &str| part.strip_prefix(key).and_then(|v| v.strip_prefix('=')).map(str::to_owned).ok_or_else(|| at(format!("\"{part}\" is not {key}=...")));
            let used = field(used, "used")?;
            let used = used.parse::<u32>().ok().filter(|_| used.bytes().all(|c| c.is_ascii_digit())).ok_or_else(|| at(format!("used: \"{used}\" is not a whole number")))?;
            let lap = |part: &str, key: &str| -> Result<Option<LapRec>, String> {
                let v = field(part, key)?;
                LapRec::parse(&v).ok_or_else(|| at(format!("{key}: \"{v}\" is not MS@TIME (83456@2026-11-18T12:34:56Z) or -")))
            };
            let e = Entry { used, official: lap(official, "official")?, unofficial: lap(unofficial, "unofficial")? };
            if book.entries.insert((day, hash), e).is_some() {
                return Err(at(format!("{day} {hash} is there twice")));
            }
        }
        Ok(book)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    fn h(n: u8) -> KeyHash {
        KeyHash([n; 16])
    }

    #[test]
    fn the_best_of_each_kind_per_day_and_the_week() {
        let week = Week::of(day("2026-11-18"));
        let mut b = Book::new(week);
        let (wed, thu) = (day("2026-11-18"), day("2026-11-19"));
        let t = |d: Day, s: u64| d.start_ms() + s * 1000 + 999;
        b.spend(wed, h(1));
        b.spend(wed, h(1));
        assert!(b.lap(wed, h(1), 90_000, true, t(wed, 10)));
        assert!(!b.lap(wed, h(1), 91_000, true, t(wed, 20)), "slower");
        assert!(!b.lap(wed, h(1), 90_000, true, t(wed, 30)), "equal and later: the first stays");
        assert!(b.lap(wed, h(1), 85_000, false, t(wed, 40)), "unofficial is kept apart");
        let e = *b.entry(wed, &h(1)).unwrap();
        assert_eq!((e.used, e.official, e.unofficial.map(|r| r.ms)), (2, Some(LapRec { ms: 90_000, at_ms: wed.start_ms() + 10_000 }), Some(85_000)));
        assert_eq!(e.best().map(|(r, o)| (r.ms, o)), Some((85_000, false)));
        b.spend(thu, h(1));
        b.lap(thu, h(1), 84_000, true, t(thu, 5));
        assert_eq!(b.best(&h(1)).map(|(r, o)| (r.ms, o)), Some((84_000, true)));
        assert_eq!((b.used(&h(1)), b.used(&h(2)), b.best(&h(2))), (3, 0, None));
        // equal official and unofficial times: the one set first
        let mut c = Book::new(week);
        c.lap(wed, h(3), 80_000, false, t(wed, 1));
        c.lap(wed, h(3), 80_000, true, t(wed, 2));
        assert_eq!(c.best(&h(3)).map(|(_, o)| o), Some(false));
    }

    #[test]
    fn lap_lines_round_trip_and_are_strict() {
        let week = Week::of(day("2026-11-18"));
        let mut b = Book::new(week);
        assert_eq!(b.render(), "", "an empty book adds nothing to the week file");
        b.spend(day("2026-11-22"), h(2));
        b.spend(day("2026-11-16"), h(1));
        b.lap(day("2026-11-16"), h(1), 83_456, true, day("2026-11-16").start_ms() + 45_296_000);
        let text = b.render();
        assert!(text.contains(&format!("Lap 2026-11-16 {} used=1 official=83456@2026-11-16T12:34:56Z unofficial=-\n", h(1))), "{text}");
        assert!(text.contains(&format!("Lap 2026-11-22 {} used=1 official=- unofficial=-\n", h(2))), "{text}");
        // between the roll's lines, with CRLF
        let file = format!("Track 1\n{}Car 2\n", text.replace('\n', "\r\n"));
        assert_eq!(Book::parse(week, &file), Ok(b));
        let line = format!("Lap 2026-11-18 {} used=1 official=- unofficial=-", h(1));
        assert!(Book::parse(week, &format!("# x\n{line}\n{line}\n")).unwrap_err().starts_with("line 3:"));
        // Seen lines
        let mut b = Book::new(week);
        assert!(b.set_seen(h(1), Some(3), day("2026-11-18").start_ms() + 45_296_500));
        assert!(!b.set_seen(h(1), Some(3), day("2026-11-18").start_ms() + 45_296_000), "the same rank in the same second");
        b.set_seen(h(2), None, day("2026-11-19").start_ms());
        let text = b.render();
        assert!(text.contains(&format!("Seen {} rank=3 at=2026-11-18T12:34:56Z\nSeen {} rank=- at=2026-11-19T00:00:00Z\n", h(1), h(2))), "{text}");
        assert_eq!(Book::parse(week, &text), Ok(b));
        let seen = format!("Seen {} rank=1 at=2026-11-18T00:00:00Z", h(1));
        for bad in [format!("{seen}\n{seen}"), seen.replace("rank=1", "rank=0"), seen.replace("rank=1", "rnak=1"), seen.replace("at=", "at=x"), seen.replace(" at=2026-11-18T00:00:00Z", "")] {
            assert!(Book::parse(week, &bad).is_err(), "{bad}");
        }
        for bad in [
            line.replace("2026-11-18", "2026-11-23"),
            line.replace("used=1", "used=-1"),
            line.replace("used=", "usde="),
            line.replace("official=- ", "official=12@2026-11-18 "),
            line.replace("official=- ", "official=x@2026-11-18T00:00:00Z "),
            line.replace(" unofficial=-", ""),
            line.replace(&h(1).to_string(), "nothex"),
        ] {
            assert!(Book::parse(week, &bad).unwrap_err().starts_with("line 1:"), "{bad}");
        }
    }
}
