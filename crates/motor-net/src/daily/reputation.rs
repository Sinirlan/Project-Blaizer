//! The weekly challenge's reputation (#578 phase 2b, our design): points for places, added up per season and for all
//! time, and the tier they give. Kept in `DailyDir/reputation.txt`:
//!
//! ```text
//! Season 2026-Q4
//! Done 2026-11-19
//! Past 2026-Q3 HASH HASH HASH
//! Rep HASH season=12 total=140
//! ```
//!
//! - **Awarding**: a day is awarded once it is final (`Daily::tick`: over, and no run of it left or its grace over):
//!   its podium and lap points, and on a Sunday the week's places as well (`standings`). `Done` is the last day
//!   awarded, so a restart never awards a day twice and catches up the days it missed, as far as their weeks are still
//!   kept (`store::WEEKS_KEPT`). The file is written when points change; a `Done` that lags behind only covers days
//!   that gave nothing, which give nothing again.
//! - **Seasons**: a quarter of 13 ISO weeks (weeks 1-13, 14-26, 27-39 and 40 to the year's end, so week 53 is in Q4).
//!   The season is the one of the first day not yet awarded, so a season's last Sunday counts for it. When it turns,
//!   its top 3 are kept (`Past`) and everybody's season points start again; the total stays.
//! - **Tiers** (`Tier`) come from the all-time total and change nothing in the game.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;

use super::book::Book;
use super::calendar::{Day, Week};
use super::standings::{day_awards, week_awards};
use super::store::KeyHash;

pub const REPUTATION_FILE: &str = "reputation.txt";
/// Weeks in a season (the last one of a year takes the 53rd week too).
pub const SEASON_WEEKS: u32 = 13;
/// A season that ends keeps this many names.
pub const PAST_TOP: usize = 3;

const HEADER: &str = "# motorhead-server weekly challenge reputation: Season YYYY-Qn (the season counted), Done DAY (the last day awarded),\n# Past SEASON HASH.. (an ended season's top 3), Rep HASH season=N total=N.\n# The server rewrites this file when points change: edit it only while the server is stopped.\n";

/// A season: a quarter of an ISO year (see the module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Season {
    pub year: i64,
    /// 1 to 4
    pub quarter: u8,
}

impl Season {
    pub fn of(week: Week) -> Season {
        Season { year: week.year, quarter: ((week.week - 1) / SEASON_WEEKS + 1).min(4) as u8 }
    }

    pub fn of_day(day: Day) -> Season {
        Season::of(Week::of(day))
    }

    /// Its first week.
    pub fn first_week(self) -> Week {
        Week { year: self.year, week: (u32::from(self.quarter) - 1) * SEASON_WEEKS + 1 }
    }

    /// `YYYY-Qn`.
    pub fn parse(s: &str) -> Option<Season> {
        let (y, q) = s.split_once("-Q")?;
        if y.len() != 4 || q.len() != 1 || !y.bytes().chain(q.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let quarter: u8 = q.parse().ok()?;
        (1..=4).contains(&quarter).then_some(Season { year: y.parse().ok()?, quarter })
    }
}

impl fmt::Display for Season {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-Q{}", self.year, self.quarter)
    }
}

/// A player's standing by all-time reputation; it changes nothing in the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Rookie,
    Club,
    Pro,
    Ace,
    Legend,
}

impl Tier {
    pub const ALL: [Tier; 5] = [Tier::Rookie, Tier::Club, Tier::Pro, Tier::Ace, Tier::Legend];

    /// The all-time reputation it starts at.
    pub fn min_points(self) -> u32 {
        [0, 15, 50, 150, 400][self as usize]
    }

    pub fn of(total: u32) -> Tier {
        Tier::ALL.into_iter().rev().find(|t| total >= t.min_points()).unwrap_or(Tier::Rookie)
    }

    pub fn name(self) -> &'static str {
        ["Rookie", "Club", "Pro", "Ace", "Legend"][self as usize]
    }
}

/// A player's reputation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rep {
    /// this season's (`Reputation::season`)
    pub season: u32,
    pub total: u32,
}

/// Everybody's reputation and how far it has been awarded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reputation {
    /// the season `Rep::season` counts; `None` before the first day was awarded
    pub season: Option<Season>,
    /// the last day awarded
    pub done: Option<Day>,
    /// the seasons that ended with points, oldest first, each with its top 3
    pub past: Vec<(Season, Vec<KeyHash>)>,
    by_hash: BTreeMap<KeyHash, Rep>,
}

impl Reputation {
    pub fn get(&self, hash: &KeyHash) -> Rep {
        self.by_hash.get(hash).copied().unwrap_or_default()
    }

    fn add(&mut self, hash: KeyHash, points: u32) -> bool {
        if points == 0 {
            return false;
        }
        let r = self.by_hash.entry(hash).or_default();
        r.season = r.season.saturating_add(points);
        r.total = r.total.saturating_add(points);
        true
    }

    /// Change `hash`'s points by `delta` for a day of season `of` (an admin's `daily strike` takes a final day's points
    /// back and gives them to whoever moves up): the all-time total always, the season's while `of` is this season.
    /// Never below 0. Whether points changed.
    pub fn adjust(&mut self, hash: KeyHash, delta: i64, of: Season) -> bool {
        if delta == 0 {
            return false;
        }
        let this = self.season == Some(of);
        let r = self.by_hash.entry(hash).or_default();
        let moved = |v: u32| (i64::from(v) + delta).clamp(0, i64::from(u32::MAX)) as u32;
        r.total = moved(r.total);
        if this {
            r.season = moved(r.season);
        }
        true
    }

    /// The players with points, best first: by this season's (or all-time) points, then the other, then key hash.
    pub fn ranking(&self, all_time: bool) -> Vec<(KeyHash, Rep)> {
        let mut rows: Vec<(KeyHash, Rep)> = self.by_hash.iter().map(|(h, r)| (*h, *r)).filter(|(_, r)| if all_time { r.total > 0 } else { r.season > 0 }).collect();
        rows.sort_by_key(|(h, r)| if all_time { (Reverse(r.total), Reverse(r.season), *h) } else { (Reverse(r.season), Reverse(r.total), *h) });
        rows
    }

    /// The last season that ended with points, and its top 3.
    pub fn last_season(&self) -> Option<&(Season, Vec<KeyHash>)> {
        self.past.last()
    }

    /// The season becomes `s` if that is a later one: the one before ends (its top 3 kept when it had points) and the
    /// season's points start again. Whether points changed.
    pub fn turn(&mut self, s: Season) -> bool {
        match self.season {
            None => {
                self.season = Some(s);
                false
            }
            Some(now) if s > now => {
                let top: Vec<KeyHash> = self.ranking(false).into_iter().take(PAST_TOP).map(|(h, _)| h).collect();
                self.season = Some(s);
                if top.is_empty() {
                    return false;
                }
                self.past.push((now, top));
                for r in self.by_hash.values_mut() {
                    r.season = 0;
                }
                true
            }
            Some(_) => false,
        }
    }

    /// Award `day` (the day after `done`) from `book`, its week's results (`None`: not kept, nothing to award): its
    /// podium and lap points, and on a Sunday the week's places. The season turns first when `day` is in a new one.
    /// Whether points changed.
    pub fn award(&mut self, day: Day, book: Option<&Book>) -> bool {
        let mut changed = self.turn(Season::of_day(day));
        if let Some(b) = book {
            let mut points = day_awards(b, day);
            if day.weekday() == 6 {
                for (h, p) in week_awards(b) {
                    *points.entry(h).or_default() += p;
                }
            }
            for (h, p) in points {
                changed |= self.add(h, p);
            }
        }
        self.done = Some(day);
        changed
    }

    pub fn render(&self) -> String {
        let mut text = String::from(HEADER);
        if let Some(s) = self.season {
            text.push_str(&format!("Season {s}\n"));
        }
        if let Some(d) = self.done {
            text.push_str(&format!("Done {d}\n"));
        }
        for (s, top) in &self.past {
            text.push_str(&format!("Past {s}"));
            for h in top {
                text.push_str(&format!(" {h}"));
            }
            text.push('\n');
        }
        for (h, r) in &self.by_hash {
            text.push_str(&format!("Rep {h} season={} total={}\n", r.season, r.total));
        }
        text
    }

    /// The file's text. A line that is none of the keys, a key that is there twice (`Past` of one season, `Rep` of one
    /// player) or a bad value is an error with its number.
    pub fn parse(text: &str) -> Result<Reputation, String> {
        let mut rep = Reputation::default();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |why: String| format!("line {}: {why}", i + 1);
            let (key, value) = line.split_once(' ').map_or((line, ""), |(k, v)| (k, v.trim()));
            let parts: Vec<&str> = value.split_whitespace().collect();
            let hash = |s: &str| KeyHash::parse(s).ok_or_else(|| at(format!("\"{s}\" is not a key hash (32 hex digits)")));
            let season = |s: &str| Season::parse(s).ok_or_else(|| at(format!("\"{s}\" is not a season (2026-Q4)")));
            match key.to_ascii_lowercase().as_str() {
                "season" => {
                    if rep.season.replace(season(value)?).is_some() {
                        return Err(at("Season is there twice".into()));
                    }
                }
                "done" => {
                    let d = Day::parse(value).ok_or_else(|| at(format!("Done: \"{value}\" is not a date (YYYY-MM-DD)")))?;
                    if rep.done.replace(d).is_some() {
                        return Err(at("Done is there twice".into()));
                    }
                }
                "past" => {
                    let [s, top @ ..] = parts.as_slice() else { return Err(at("not Past SEASON HASH..".into())) };
                    let s = season(s)?;
                    if top.is_empty() || top.len() > PAST_TOP {
                        return Err(at(format!("Past {s}: 1 to {PAST_TOP} key hashes")));
                    }
                    if rep.past.iter().any(|(p, _)| *p == s) {
                        return Err(at(format!("Past {s} is there twice")));
                    }
                    let top = top.iter().map(|h| hash(h)).collect::<Result<Vec<_>, _>>()?;
                    rep.past.push((s, top));
                }
                "rep" => {
                    let [h, season_pts, total] = parts.as_slice() else { return Err(at("not Rep HASH season=N total=N".into())) };
                    let h = hash(h)?;
                    let num = |part: &str, key: &str| {
                        part.strip_prefix(key).and_then(|v| v.strip_prefix('=')).filter(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit())).and_then(|v| v.parse::<u32>().ok()).ok_or_else(|| at(format!("\"{part}\" is not {key}=N")))
                    };
                    let r = Rep { season: num(season_pts, "season")?, total: num(total, "total")? };
                    if rep.by_hash.insert(h, r).is_some() {
                        return Err(at(format!("Rep {h} is there twice")));
                    }
                }
                _ => return Err(at(format!("unknown key \"{key}\"; the keys are Season, Done, Past, Rep"))),
            }
        }
        rep.past.sort_by_key(|(s, _)| *s);
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u8) -> KeyHash {
        KeyHash([n; 16])
    }

    fn day(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    fn week(s: &str) -> Week {
        Week::parse(s).unwrap()
    }

    #[test]
    fn seasons_are_quarters_of_13_weeks() {
        let q = |w: &str| Season::of(week(w)).to_string();
        assert_eq!((q("2026-W01"), q("2026-W13"), q("2026-W14"), q("2026-W26"), q("2026-W27")), ("2026-Q1".into(), "2026-Q1".into(), "2026-Q2".into(), "2026-Q2".into(), "2026-Q3".into()));
        assert_eq!((q("2026-W39"), q("2026-W40"), q("2026-W52"), q("2026-W53")), ("2026-Q3".into(), "2026-Q4".into(), "2026-Q4".into(), "2026-Q4".into()));
        // 2027-01-03 is in 2026-W53, so in 2026's last season
        assert_eq!(Season::of_day(day("2027-01-03")).to_string(), "2026-Q4");
        assert_eq!(Season::of_day(day("2027-01-04")).to_string(), "2027-Q1");
        assert_eq!(Season::parse("2026-Q2").unwrap().first_week(), week("2026-W14"));
        for bad in ["2026-Q0", "2026-Q5", "2026Q1", "26-Q1", "2026-q1", "2026-Q12"] {
            assert_eq!(Season::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn tiers_by_all_time_points() {
        let t = |p: u32| Tier::of(p).name();
        assert_eq!([t(0), t(14), t(15), t(49), t(50), t(149), t(150), t(399), t(400), t(u32::MAX)], ["Rookie", "Rookie", "Club", "Club", "Pro", "Pro", "Ace", "Ace", "Legend", "Legend"]);
    }

    #[test]
    fn a_season_turns_once_and_keeps_its_top_three() {
        let mut r = Reputation::default();
        let q3 = Season::parse("2026-Q3").unwrap();
        assert!(!r.turn(q3), "the first season: nothing to keep");
        for (n, p) in [(1, 10), (2, 30), (3, 20), (4, 20), (5, 1)] {
            r.add(h(n), p);
        }
        // 3 and 4 are level on season and total points: the smaller hash first
        let top: Vec<u8> = r.ranking(false).iter().map(|(h, _)| h.0[0]).collect();
        assert_eq!(top, [2, 3, 4, 1, 5]);
        assert!(!r.turn(q3) && !r.turn(Season::parse("2026-Q2").unwrap()), "the same or an older season changes nothing");
        assert!(r.turn(Season::parse("2026-Q4").unwrap()));
        assert_eq!(r.last_season(), Some(&(q3, vec![h(2), h(3), h(4)])));
        assert_eq!((r.get(&h(2)), r.ranking(false).len(), r.ranking(true).len()), (Rep { season: 0, total: 30 }, 0, 5));
        // a season without points leaves no Past line
        assert!(!r.turn(Season::parse("2027-Q1").unwrap()));
        assert_eq!((r.past.len(), r.season.unwrap().to_string()), (1, "2027-Q1".into()));
    }

    #[test]
    fn the_file_round_trips_and_is_strict() {
        let mut r = Reputation::default();
        r.turn(Season::parse("2026-Q3").unwrap());
        r.add(h(1), 50);
        r.add(h(2), 3);
        r.turn(Season::parse("2026-Q4").unwrap());
        r.add(h(2), 7);
        r.done = Some(day("2026-11-19"));
        let text = r.render();
        assert!(text.contains(&format!("Season 2026-Q4\nDone 2026-11-19\nPast 2026-Q3 {} {}\n", h(1), h(2))), "{text}");
        assert!(text.contains(&format!("Rep {} season=7 total=10\n", h(2))), "{text}");
        assert_eq!(Reputation::parse(&text), Ok(r.clone()));
        assert_eq!(Reputation::parse(&text.replace('\n', "\r\n")), Ok(r));
        assert_eq!(Reputation::parse(""), Ok(Reputation::default()));
        let rep = format!("Rep {} season=1 total=2", h(1));
        for (bad, why) in [
            ("Season 2026-Q4\nSeason 2026-Q4".into(), "line 2: Season is there twice"),
            ("Done 2026-02-30".into(), "line 1: Done"),
            (format!("{rep}\n{rep}"), "line 2: Rep"),
            (rep.replace("season=1", "season=-1"), "line 1:"),
            (rep.replace("total=2", "total="), "line 1:"),
            (rep.replace(" total=2", ""), "line 1: not Rep"),
            ("Past 2026-Q3".into(), "line 1: Past 2026-Q3: 1 to 3"),
            (format!("Past 2026-Q3 {0} {0} {0} {0}", h(1)), "line 1: Past 2026-Q3: 1 to 3"),
            (format!("Past 2026-Q3 {0}\nPast 2026-Q3 {0}", h(1)), "line 2: Past 2026-Q3 is there twice"),
            ("Past 2026-Q9 x".into(), "line 1: \"2026-Q9\""),
            ("Medal 1".into(), "line 1: unknown key"),
        ] {
            let e = Reputation::parse(&bad).unwrap_err();
            assert!(e.starts_with(why), "{bad}: {e}");
        }
    }
}
