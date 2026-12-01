//! UTC days and ISO 8601 weeks for the weekly challenge (#578, our design): a week runs from Monday 00:00 UTC to the
//! next Monday, a day from 00:00 UTC. Only the server's clock counts (`Server::set_unix_ms`); the game shows times
//! against it, never against its own.
//!
//! An ISO week belongs to the year of its Thursday, so 2026-12-31 (a Thursday) is 2026-W53 and so are 2027-01-01
//! to 2027-01-03; 2027-W01 starts on Monday 2027-01-04. Dates are Howard Hinnant's civil-from-days and
//! days-from-civil (`archive::utc` is the first for unsigned seconds).

use std::fmt;

/// Milliseconds in a day.
pub const DAY_MS: u64 = 86_400_000;

/// A UTC day: days since 1970-01-01 (a Thursday).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i64);

impl Day {
    /// The day `ms` (ms since 1970, UTC) falls in.
    pub fn from_unix_ms(ms: u64) -> Day {
        Day((ms / DAY_MS) as i64)
    }

    /// Its 00:00 UTC, ms since 1970 (0 for a day before 1970).
    pub fn start_ms(self) -> u64 {
        self.0.max(0) as u64 * DAY_MS
    }

    pub fn from_civil(y: i64, m: u32, d: u32) -> Day {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (i64::from(m) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Day(era * 146_097 + doe - 719_468)
    }

    /// Year, month, day.
    pub fn civil(self) -> (i64, u32, u32) {
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
        (yoe + era * 400 + i64::from(m <= 2), m as u32, d as u32)
    }

    /// Monday 0 .. Sunday 6.
    pub fn weekday(self) -> u32 {
        (self.0 + 3).rem_euclid(7) as u32
    }

    /// `YYYY-MM-DD`, a real date only.
    pub fn parse(s: &str) -> Option<Day> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) {
            return None;
        }
        let (y, m, d) = (s[..4].parse().ok()?, s[5..7].parse().ok()?, s[8..].parse().ok()?);
        let day = Day::from_civil(y, m, d);
        (day.civil() == (y, m, d)).then_some(day)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = self.civil();
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

/// An ISO 8601 week: its year (the year of its Thursday) and number, 1 to 52 or 53. Ordered in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Week {
    pub year: i64,
    pub week: u32,
}

impl Week {
    pub fn of(day: Day) -> Week {
        let thursday = Day(day.0 - i64::from(day.weekday()) + 3);
        let (year, _, _) = thursday.civil();
        Week { year, week: ((thursday.0 - Day::from_civil(year, 1, 1).0) / 7 + 1) as u32 }
    }

    /// The week of `ms` since 1970, UTC.
    pub fn of_unix_ms(ms: u64) -> Week {
        Week::of(Day::from_unix_ms(ms))
    }

    /// Its first day. Week 1 is the week of 4 January.
    pub fn monday(self) -> Day {
        let jan4 = Day::from_civil(self.year, 1, 4);
        Day(jan4.0 - i64::from(jan4.weekday()) + 7 * (i64::from(self.week) - 1))
    }

    /// Weeks since the week of 1970-01-01 (Monday 1969-12-29 is week 0): one more for each week, across years.
    pub fn index(self) -> i64 {
        (self.monday().0 + 3).div_euclid(7)
    }

    pub fn from_index(i: i64) -> Week {
        Week::of(Day(i * 7 - 3))
    }

    /// When it ends: the next Monday 00:00 UTC, ms since 1970.
    pub fn ends_at_ms(self) -> u64 {
        Day(self.monday().0 + 7).start_ms()
    }

    /// `YYYY-Www`, a week that exists only.
    pub fn parse(s: &str) -> Option<Week> {
        let (y, w) = s.split_once("-W")?;
        if y.len() != 4 || w.len() != 2 || !y.bytes().chain(w.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let week = Week { year: y.parse().ok()?, week: w.parse().ok()? };
        (week.week >= 1 && Week::of(week.monday()) == week).then_some(week)
    }
}

impl fmt::Display for Week {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-W{:02}", self.year, self.week)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Day {
        Day::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn days_are_utc_dates() {
        assert_eq!(Day(0).to_string(), "1970-01-01");
        assert_eq!(Day(0).weekday(), 3, "a Thursday");
        assert_eq!(day("2000-02-29").start_ms(), 951_782_400_000, "a leap day (archive::utc agrees)");
        assert_eq!(Day::from_unix_ms(1_794_903_828_000).to_string(), "2026-11-17");
        assert_eq!(day("2026-11-16").weekday(), 0, "a Monday");
        assert_eq!(Day(-1).to_string(), "1969-12-31");
        for d in (-800..30_000).step_by(7) {
            assert_eq!(Day::parse(&Day(d).to_string()), Some(Day(d)));
        }
        for bad in ["2026-02-29", "2026-13-01", "2026-00-10", "2026-1-01", "26-01-01", "2026/01/01", "2026-01-32", "+026-01-01", ""] {
            assert_eq!(Day::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn iso_weeks_and_the_year_end() {
        let wk = |s: &str| Week::of(day(s)).to_string();
        assert_eq!(wk("1970-01-01"), "1970-W01");
        assert_eq!(wk("2026-11-16"), "2026-W47");
        assert_eq!(wk("2026-11-22"), "2026-W47", "Sunday is the week's last day");
        assert_eq!(wk("2026-11-23"), "2026-W48");
        // 2026 has 53 weeks (it starts on a Thursday); its last week ends in 2027
        assert_eq!(wk("2026-12-31"), "2026-W53");
        assert_eq!(wk("2027-01-03"), "2026-W53");
        assert_eq!(wk("2027-01-04"), "2027-W01");
        // and a week can start in the year before
        assert_eq!(wk("2024-12-30"), "2025-W01");
        assert_eq!(wk("2021-01-03"), "2020-W53");
        assert_eq!(Week::parse("2026-W53").unwrap().monday(), day("2026-12-28"));
        assert_eq!(Week::parse("2027-W01").unwrap().ends_at_ms(), day("2027-01-11").start_ms());
        assert_eq!(Week::parse("2027-W53"), None, "2027 has 52 weeks");
        for bad in ["2026-W00", "2026-W5", "2026W05", "2026-w05", "x-W01"] {
            assert_eq!(Week::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_week_index_counts_weeks_across_years() {
        assert_eq!(Week::of(Day(0)).index(), 0);
        let mut last = Week::of(day("2019-12-01"));
        for d in day("2019-12-02").0..day("2027-02-01").0 {
            let w = Week::of(Day(d));
            match Day(d).weekday() {
                0 => assert_eq!(w.index(), last.index() + 1, "{w}"),
                _ => assert_eq!(w, last, "{}", Day(d)),
            }
            assert!(w >= last, "ordered in time");
            assert_eq!(Week::from_index(w.index()), w);
            assert_eq!(Week::parse(&w.to_string()), Some(w));
            last = w;
        }
    }
}
