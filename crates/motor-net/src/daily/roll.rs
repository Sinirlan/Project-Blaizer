//! The week's track, car and weather (#578, #638, our design): the track and car drawn from the admin's pools
//! (`DailyTracks`, `DailyCars`) by a seeded draw, the weather from `DailyRain` by a draw of its own, so the same
//! server, week and history give the same answer. The server keeps what it drew (`store::WeekRoll`), so a restart or
//! an edited setting never changes the week that runs.
//!
//! The track avoids the tracks of the last 3 weeks while the pool has others: with 8 tracks a track comes back
//! after 3 weeks at the soonest; a smaller pool avoids as many weeks as it can and a pool of one repeats. The car
//! avoids last week's car while the pool has another [design choice].

use super::calendar::Week;
use crate::weather::Weather;
use crate::wire::Rng;

/// Weeks whose track the roll avoids.
pub const AVOID_WEEKS: usize = 3;
/// Sets the weather's draw apart from the track's and car's: any constant does.
const WEATHER_STREAM: u64 = 0x5745_4154_4845_5231;

/// The track and car of `week`. `recent` are the tracks of the weeks before it, newest first (the last
/// `AVOID_WEEKS` count); `last_car` is last week's car. `seed` is the server's own (`store::Loaded::seed`), so
/// the players cannot work the next weeks out. An empty pool gives 1 (the config never lets one through).
pub fn roll(week: Week, tracks: &[u8], cars: &[u8], recent: &[u8], last_car: Option<u8>, seed: u64) -> (u8, u8) {
    let mut rng = Rng::new(seed ^ (week.index() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut pick = |pool: &[u8]| pool[rng.below(pool.len() as u64) as usize];
    let track = (0..=recent.len().min(AVOID_WEEKS))
        .rev()
        .map(|n| tracks.iter().copied().filter(|t| !recent[..n].contains(t)).collect::<Vec<u8>>())
        .find(|c| !c.is_empty())
        .map_or(1, |c| pick(&c));
    let cars_left: Vec<u8> = cars.iter().copied().filter(|c| Some(*c) != last_car).collect();
    let car = match (cars_left.is_empty(), cars.is_empty()) {
        (false, _) => pick(&cars_left),
        (true, false) => pick(cars),
        (true, true) => 1,
    };
    (track, car)
}

/// The weather of `week` on `track` (#638): wet in `rain_pct` weeks of 100 (`DailyRain`; 0 = always dry), never on
/// RedRock, a wet week light or heavy, half each (`Weather::roll`). It is drawn apart from `roll`, whose tracks and
/// cars stay as they were without it; each track of a week has its own draw, so a reroll to another track draws anew.
pub fn weather(week: Week, track: u8, rain_pct: u8, seed: u64) -> Weather {
    let at = (week.index() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(track).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    let mut rng = Rng::new(seed ^ WEATHER_STREAM ^ at);
    Weather::roll(track, u64::from(rain_pct.min(100)) * 10, &mut rng)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const CARS: [u8; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

    /// Roll `n` weeks in a row from `first`, each with the history the server would have.
    fn season(tracks: &[u8], cars: &[u8], first: i64, n: i64, seed: u64) -> Vec<(u8, u8)> {
        let mut out: Vec<(u8, u8)> = Vec::new();
        for i in 0..n {
            let recent: Vec<u8> = out.iter().rev().take(AVOID_WEEKS).map(|r| r.0).collect();
            out.push(roll(Week::from_index(first + i), tracks, cars, &recent, out.last().map(|r| r.1), seed));
        }
        out
    }

    #[test]
    fn the_same_week_history_and_seed_give_the_same_roll() {
        let w = Week { year: 2026, week: 47 };
        assert_eq!(roll(w, &ALL, &CARS, &[3, 1], Some(4), 99), roll(w, &ALL, &CARS, &[3, 1], Some(4), 99));
        // over many weeks the seed matters
        assert_ne!(season(&ALL, &CARS, 2900, 20, 1), season(&ALL, &CARS, 2900, 20, 2));
    }

    #[test]
    fn a_track_is_not_back_within_three_weeks() {
        for seed in 0..20 {
            let s = season(&ALL, &CARS, 2890, 60, seed);
            for (i, r) in s.iter().enumerate() {
                assert!(ALL.contains(&r.0) && CARS.contains(&r.1));
                assert!(!s[i.saturating_sub(AVOID_WEEKS)..i].iter().any(|p| p.0 == r.0), "seed {seed} week {i}: {s:?}");
                assert!(i == 0 || s[i - 1].1 != r.1, "the car changes");
            }
            // and every track comes up
            assert!(ALL.iter().all(|t| s.iter().any(|r| r.0 == *t)), "{s:?}");
        }
    }

    /// #638: the week's weather is the same for the same seed, never wet on RedRock, wet about as often as `DailyRain`
    /// says, half of it light.
    #[test]
    fn a_week_is_wet_as_often_as_asked_and_never_on_redrock() {
        let weeks = |track, pct| (0..4000).map(move |i| weather(Week::from_index(2900 + i), track, pct, 99));
        assert!(weeks(2, 25).eq(weeks(2, 25)));
        assert!(weeks(1, 100).all(|w| w == Weather::Dry));
        assert!(weeks(2, 0).all(|w| w == Weather::Dry));
        assert!(weeks(2, 100).all(Weather::wet));
        let wet: Vec<Weather> = weeks(2, 25).filter(|w| w.wet()).collect();
        let light = wet.iter().filter(|&&w| w == Weather::Light).count();
        assert!((850..1150).contains(&wet.len()), "{} wet of 4000", wet.len());
        assert!(light * 10 > wet.len() * 4 && light * 10 < wet.len() * 6, "{light} light of {} wet", wet.len());
        // another track of the same week, and another server, draw for themselves
        assert!(!weeks(2, 25).eq(weeks(3, 25)));
        assert!(!weeks(2, 25).eq((0..4000).map(|i| weather(Week::from_index(2900 + i), 2, 25, 100))));
    }

    #[test]
    fn small_pools_avoid_what_they_can() {
        for seed in 0..10 {
            // three tracks: a strict rotation
            let s = season(&[2, 5, 7], &[1], 2900, 12, seed);
            for i in 2..s.len() {
                assert!(s[i].0 != s[i - 1].0 && s[i].0 != s[i - 2].0, "{s:?}");
            }
            // two alternate, one repeats; a pool of one car keeps it
            let s = season(&[4, 6], &[9], 2900, 6, seed);
            assert!(s.windows(2).all(|p| p[0].0 != p[1].0 && p[1].1 == 9), "{s:?}");
            assert!(season(&[8], &[3, 4], 2900, 5, seed).iter().all(|r| r.0 == 8));
        }
        assert_eq!(roll(Week { year: 2026, week: 1 }, &[], &[], &[], None, 1), (1, 1));
    }
}
