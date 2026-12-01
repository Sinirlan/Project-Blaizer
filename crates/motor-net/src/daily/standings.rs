//! The weekly challenge's standings (#578 phase 2b, our design): who is where on a day and in the week, what each place
//! earns, and what a viewer may see of it. Pure functions of a week's `Book`; `Daily::table` puts names, tiers and the
//! blind rule on them.
//!
//! - **The lap that counts** [design choice]: a player's best official lap of the day (or week); a player without one
//!   is listed with the best unofficial lap, flagged. One row a player.
//! - **Order**: the lap time, then when it was set (the first to drive a time keeps the place), then the key hash, so no
//!   two rows share a place.
//! - **Points** (`reputation` adds them once a day or week is final): the week's official places 1-10 earn
//!   `WEEK_POINTS`, each day's official places 1-3 `DAY_POINTS`, and every day with an official lap `DAY_LAP_POINT`
//!   (so at most 50 + 7 x 4 = 78 a week). Unofficial rows earn nothing and take no paying place: the next official row
//!   gets it (decided with the user 2026-11-20).
//! - **Blind Sunday** (`DailyBlind`): until the week is final, a row in the top `BLIND_TOP` whose lap was set in the
//!   week's last 24 hours shows its place without the time, in the week's and the day's table; its own player and the
//!   admins see everything (`See`).

use std::collections::BTreeMap;

use super::book::{Book, Entry, LapRec};
use super::calendar::{Day, Week, DAY_MS};
use super::reputation::{Season, Tier};
use super::store::KeyHash;

/// Rows on one page of a table.
pub const PAGE_ROWS: usize = 10;
/// The week's official places 1 to 10.
pub const WEEK_POINTS: [u32; 10] = [50, 36, 30, 24, 20, 16, 12, 8, 4, 2];
/// A day's official places 1 to 3.
pub const DAY_POINTS: [u32; 3] = [3, 2, 1];
/// A day with an official lap.
pub const DAY_LAP_POINT: u32 = 1;
/// Blind Sunday hides the new times of this many places.
pub const BLIND_TOP: u32 = 10;

/// A player's place on a day or in the week: the lap that counts and whether it is official.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub hash: KeyHash,
    pub lap: LapRec,
    pub official: bool,
}

impl Standing {
    fn order(&self) -> (u32, u64, KeyHash) {
        (self.lap.ms, self.lap.at_ms, self.hash)
    }
}

/// The lap of a day that counts (see the module notes).
pub fn counted(e: &Entry) -> Option<(LapRec, bool)> {
    e.official.map(|r| (r, true)).or(e.unofficial.map(|r| (r, false)))
}

fn sorted(mut rows: Vec<Standing>) -> Vec<Standing> {
    rows.sort_by_key(Standing::order);
    rows
}

/// Day `d`'s standings, first place first.
pub fn day(book: &Book, d: Day) -> Vec<Standing> {
    sorted(book.day_entries(d).filter_map(|(h, e)| counted(e).map(|(lap, official)| Standing { hash: *h, lap, official })).collect())
}

/// The week's standings, first place first.
pub fn week(book: &Book) -> Vec<Standing> {
    let (mut official, mut other) = (BTreeMap::new(), BTreeMap::new());
    for (_, h, e) in book.entries() {
        for (map, lap) in [(&mut official, e.official), (&mut other, e.unofficial)] {
            if let Some(lap) = lap {
                let best: &mut Option<LapRec> = map.entry(*h).or_default();
                *best = Some(LapRec::better(*best, lap));
            }
        }
    }
    let rows = official.iter().filter_map(|(h, l)| l.map(|lap| Standing { hash: *h, lap, official: true }));
    let unofficial = other.iter().filter(|(h, _)| !official.contains_key(*h)).filter_map(|(h, l)| l.map(|lap| Standing { hash: *h, lap, official: false }));
    sorted(rows.chain(unofficial).collect())
}

/// What each row earns from a table that pays `points` to its official places (in order), row by row.
pub fn place_points(rows: &[Standing], points: &[u32]) -> Vec<u32> {
    let mut paid = 0;
    rows.iter()
        .map(|s| {
            if !s.official {
                return 0;
            }
            paid += 1;
            points.get(paid - 1).copied().unwrap_or(0)
        })
        .collect()
}

/// What day `d` gives each player: its podium points and the point for an official lap.
pub fn day_awards(book: &Book, d: Day) -> BTreeMap<KeyHash, u32> {
    let rows = day(book, d);
    rows.iter().zip(place_points(&rows, &DAY_POINTS)).filter(|(s, _)| s.official).map(|(s, p)| (s.hash, p + DAY_LAP_POINT)).collect()
}

/// What the week's places give (its days apart).
pub fn week_awards(book: &Book) -> BTreeMap<KeyHash, u32> {
    let rows = week(book);
    rows.iter().zip(place_points(&rows, &WEEK_POINTS)).filter(|(_, p)| *p > 0).map(|(s, p)| (s.hash, p)).collect()
}

/// Everything the week gives each player: its 7 days and its place.
pub fn week_total(book: &Book) -> BTreeMap<KeyHash, u32> {
    let mut total = week_awards(book);
    let monday = book.week.monday();
    for i in 0..7 {
        for (h, p) in day_awards(book, Day(monday.0 + i)) {
            *total.entry(h).or_default() += p;
        }
    }
    total
}

/// When blind Sunday starts: the week's last 24 hours, ms since 1970.
pub fn blind_from_ms(week: Week) -> u64 {
    week.ends_at_ms() - DAY_MS
}

/// The tables a player can ask for: the protocol's `TableKind`.
pub use crate::proto::TableKind as Kind;

/// Who looks at a table: a player sees its own row whole, an admin every row, the public (the web page) no hidden one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum See {
    Public,
    Player(KeyHash),
    Admin,
}

impl See {
    /// Whether this viewer sees `hash`'s row whole, also on blind Sunday.
    pub fn sees(&self, hash: &KeyHash) -> bool {
        match self {
            See::Public => false,
            See::Player(me) => me == hash,
            See::Admin => true,
        }
    }
}

/// One row of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// from 1
    pub place: u32,
    pub hash: KeyHash,
    pub name: String,
    /// the lap time; `None` in a reputation table, or a time blind Sunday hides from this viewer
    pub ms: Option<u32>,
    pub official: bool,
    /// the reputation this row earns from the table (THIS WEEK: its place; TODAY: its podium place and the lap point;
    /// LAST WEEK: all it got that week) or has (SEASON, ALL-TIME)
    pub points: u32,
    /// of all-time reputation
    pub tier: Tier,
}

/// One page of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub kind: Kind,
    /// the week (THIS WEEK, TODAY, LAST WEEK), the day (TODAY), the season (SEASON)
    pub week: Option<Week>,
    pub day: Option<Day>,
    pub season: Option<Season>,
    /// the results can no longer change: the day or the week is final
    pub closed: bool,
    /// this page (from 0), the pages and the rows in all; an empty table has one empty page
    pub page: u32,
    pub pages: u32,
    pub total: u32,
    pub rows: Vec<Row>,
}

impl Table {
    /// Page `page` of `rows` (a page past the end is the last).
    pub fn paged(kind: Kind, rows: Vec<Row>, page: u32) -> Table {
        let total = rows.len() as u32;
        let pages = total.div_ceil(PAGE_ROWS as u32).max(1);
        let page = page.min(pages - 1);
        let rows = rows.into_iter().skip(page as usize * PAGE_ROWS).take(PAGE_ROWS).collect();
        Table { kind, week: None, day: None, season: None, closed: false, page, pages, total, rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u8) -> KeyHash {
        KeyHash([n; 16])
    }

    fn day_of(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    /// A lap of `ms` set `s` seconds into day `d`.
    fn lap(b: &mut Book, d: Day, n: u8, ms: u32, official: bool, s: u64) {
        b.spend(d, h(n));
        b.lap(d, h(n), ms, official, d.start_ms() + s * 1000);
    }

    #[test]
    fn standings_order_by_time_then_when_then_hash() {
        let wed = day_of("2026-11-18");
        let mut b = Book::new(Week::of(wed));
        lap(&mut b, wed, 1, 80_000, true, 50);
        lap(&mut b, wed, 2, 80_000, true, 40);
        lap(&mut b, wed, 3, 79_000, true, 60);
        lap(&mut b, wed, 5, 80_000, true, 40);
        lap(&mut b, wed, 4, 81_000, true, 1);
        let order: Vec<u8> = day(&b, wed).iter().map(|s| s.hash.0[0]).collect();
        assert_eq!(order, [3, 2, 5, 1, 4], "79 s first; of the 80 s laps the first set, then the smaller hash");
        assert!(day(&b, Day(wed.0 + 1)).is_empty());
    }

    #[test]
    fn the_official_lap_counts_and_the_unofficial_only_without_one() {
        let (wed, thu) = (day_of("2026-11-18"), day_of("2026-11-19"));
        let mut b = Book::new(Week::of(wed));
        // 1: tuned 70 s on Wednesday, plain 76 s on Thursday; 2: only tuned; 3: plain 75 s
        lap(&mut b, wed, 1, 70_000, false, 10);
        lap(&mut b, thu, 1, 76_000, true, 10);
        lap(&mut b, wed, 2, 72_000, false, 10);
        lap(&mut b, wed, 3, 75_000, true, 10);
        let week_rows: Vec<(u8, u32, bool)> = week(&b).iter().map(|s| (s.hash.0[0], s.lap.ms, s.official)).collect();
        assert_eq!(week_rows, [(2, 72_000, false), (3, 75_000, true), (1, 76_000, true)]);
        let wed_rows: Vec<(u8, bool)> = day(&b, wed).iter().map(|s| (s.hash.0[0], s.official)).collect();
        assert_eq!(wed_rows, [(1, false), (2, false), (3, true)]);
    }

    #[test]
    fn points_skip_unofficial_rows_and_stop_after_the_paid_places() {
        let wed = day_of("2026-11-18");
        let mut b = Book::new(Week::of(wed));
        // 12 drivers, 2 of them unofficial (places 1 and 4)
        for n in 1..=12u8 {
            lap(&mut b, wed, n, 60_000 + u32::from(n) * 100, n != 1 && n != 4, 5);
        }
        let rows = week(&b);
        assert_eq!(place_points(&rows, &WEEK_POINTS), [0, 50, 36, 0, 30, 24, 20, 16, 12, 8, 4, 2]);
        let w = week_awards(&b);
        assert_eq!((w.len(), w.get(&h(2)), w.get(&h(1)), w.get(&h(12))), (10, Some(&50), None, Some(&2)));
        let d = day_awards(&b, wed);
        assert_eq!((d.get(&h(2)), d.get(&h(3)), d.get(&h(5)), d.get(&h(6)), d.get(&h(1))), (Some(&4), Some(&3), Some(&2), Some(&1), None));
        assert_eq!(d.len(), 10, "every official lap earns its point");
    }

    #[test]
    fn a_week_gives_at_most_78() {
        let mon = day_of("2026-11-16");
        let mut b = Book::new(Week::of(mon));
        for i in 0..7 {
            let d = Day(mon.0 + i);
            lap(&mut b, d, 1, 60_000, true, 5);
            lap(&mut b, d, 2, 61_000, true, 5);
            // an unofficial lap faster than both changes nothing for them
            lap(&mut b, d, 3, 59_000, false, 5);
        }
        let total = week_total(&b);
        assert_eq!((total.get(&h(1)), total.get(&h(2)), total.get(&h(3))), (Some(&78), Some(&(36 + 7 * 3)), None));
    }

    #[test]
    fn pages_of_ten() {
        let row = |place: u32| Row { place, hash: h(place as u8), name: format!("P{place}"), ms: None, official: true, points: 0, tier: Tier::Rookie };
        let rows: Vec<Row> = (1..=23).map(row).collect();
        let t = Table::paged(Kind::Week, rows.clone(), 2);
        assert_eq!((t.page, t.pages, t.total, t.rows.len(), t.rows[0].place), (2, 3, 23, 3, 21));
        let t = Table::paged(Kind::Week, rows, 9);
        assert_eq!((t.page, t.rows[0].place), (2, 21), "past the end: the last page");
        let t = Table::paged(Kind::Today, Vec::new(), 4);
        assert_eq!((t.page, t.pages, t.total, t.rows.len()), (0, 1, 0, 0));
    }

    #[test]
    fn see_and_blind_from() {
        assert!(See::Admin.sees(&h(1)) && See::Player(h(1)).sees(&h(1)));
        assert!(!See::Player(h(2)).sees(&h(1)) && !See::Public.sees(&h(1)));
        let w = Week::of(day_of("2026-11-18"));
        assert_eq!(blind_from_ms(w), day_of("2026-11-22").start_ms(), "Sunday 00:00 UTC");
    }
}
