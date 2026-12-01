//! REMASTER (#94, design choice [I], not in the original): the numbers the modern Results screen
//! shows, collected from a finished race: lap and sector times, position at the end of every lap,
//! start place, laps led. The Classic results screen does not use it.
//!
//! Split indices (`Progress::splits`, 04-track-car-data 4.6): lap L (1-based) starts at
//! `splits[L*4]` (lap 1: race time 0, the slot is never written), checkpoint 1 / 2 is stored at
//! `L*4 + 2` / `L*4 + 3`, and the lap ends where the next one starts, `splits[(L+1)*4]`. The
//! sectors are start -> checkpoint 1 -> checkpoint 2 -> line, the bounds of `TrackProfile::sectors`.

use crate::race::{Centreline, Progress};
use crate::Race;

/// One car's laps. The vectors hold the laps it completed: a car out of the race (Knockout, DNF)
/// has fewer than the race has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CarSheet {
    /// lap time (ms) of each completed lap
    pub lap_ms: Vec<u32>,
    /// the three sector times of each completed lap (the third is the rest of the lap, so they sum
    /// to the lap exactly); `None` when a bound has no time (a respawn jumped over a checkpoint
    /// and the key times cannot tell either)
    pub sector_ms: Vec<Option<[u32; 3]>>,
    /// start place, 1-based (the grid slot)
    pub grid: u8,
    /// place at the end of each lap, `[0]` = the grid: the order the cars crossed the line in
    /// (equal times: grid order), so the last entry of a finisher is its finishing place
    pub pos_at: Vec<u8>,
    /// laps whose end this car crossed first
    pub led: u8,
    pub best_lap: Option<u32>,
    /// owns the race's fastest lap (the first to set it on a tie)
    pub fastest: bool,
    /// race time if it finished
    pub race_ms: Option<u32>,
    /// Knockout: the lap it was knocked out on
    pub out_lap: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct RaceSheet {
    pub laps: u32,
    /// slots in finishing order (`Race::standings`)
    pub order: Vec<usize>,
    /// by slot
    pub cars: Vec<CarSheet>,
}

/// Race time (ms) at which the car completed `lap` (1-based).
fn lap_end(p: &Progress, lap: u32) -> Option<u32> {
    p.splits.get((lap as usize + 1) * 4).copied().flatten()
}

/// The three sector times of `lap`, which ran from `start` to `end`.
fn sectors(line: &Centreline, p: &Progress, lap: u32, start: u32, end: u32) -> Option<[u32; 3]> {
    let arcs = line.sector_arcs();
    // the checkpoint splits are the bounds only when the track has both checkpoints; otherwise
    // (OkkunSpeedway) or when a respawn skipped one, the time the car passed that arc
    let from_cp = line.sector_checkpoints().is_some();
    let bound = |i: usize| {
        let split = if from_cp { p.splits.get(lap as usize * 4 + i + 2).copied().flatten() } else { None };
        split.or_else(|| p.time_at_arc(line, lap, arcs[i]).map(|t| t.round().max(0.0) as u32))
    };
    let (t1, t2) = (bound(0)?.clamp(start, end), bound(1)?);
    let t2 = t2.clamp(t1, end);
    Some([t1 - start, t2 - t1, end - t2])
}

/// REMASTER (#553): the lap end times the server reported for a car of a network race (`LapDone` /
/// `CarFinished`, 0 = the lap start). The other players' cars of a network race are proxies here with no laps
/// of their own, so their sheet comes from these.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LapEnds {
    /// race time (ms) at the end of lap 1, 2, ...
    pub ends: Vec<u32>,
    pub finished_ms: Option<u32>,
}

impl LapEnds {
    /// The server's `LapDone`: taken only as the next lap (they come in order, once).
    pub fn lap_done(&mut self, lap: u8, ms: u32) {
        if usize::from(lap) == self.ends.len() + 1 {
            self.ends.push(ms);
        }
    }

    /// The server's `CarFinished`: a finish the server booked without its last `LapDone` (`session.rs`
    /// `finished`) is that last lap's end.
    pub fn finished(&mut self, laps: u8, ms: u32) {
        if self.ends.len() + 1 == usize::from(laps) {
            self.ends.push(ms);
        }
        self.finished_ms = Some(ms);
    }
}

/// A car's sheet before the places are worked out, with the race time at the end of each of its laps.
type Part = (CarSheet, Vec<u32>);

impl RaceSheet {
    pub fn build(race: &Race) -> RaceSheet {
        let progress: Vec<&Progress> = race.racers.iter().map(|r| &r.progress).collect();
        RaceSheet::from_progress(&race.line, race.laps, &progress, race.standings())
    }

    /// `progress[slot]`; `order` = the finishing order of the slots.
    pub fn from_progress(line: &Centreline, laps: u32, progress: &[&Progress], order: Vec<usize>) -> RaceSheet {
        let parts = progress.iter().enumerate().map(|(slot, p)| Self::part_of_progress(line, laps, slot, p)).collect();
        RaceSheet::assemble(laps, order, parts)
    }

    /// REMASTER (#553): the sheet of a network race. The own car (`own`) and any slot without server laps come
    /// from the local `Progress` (with sector times); the others from the server's `net[slot]` laps, whose
    /// sectors are unknown. `order` = the server's finishing order.
    pub fn with_net_laps(race: &Race, order: Vec<usize>, net: &[LapEnds], own: Option<usize>) -> RaceSheet {
        let parts = race
            .racers
            .iter()
            .enumerate()
            .map(|(slot, r)| match net.get(slot) {
                Some(n) if Some(slot) != own => Self::part_of_ends(race.laps, slot, n),
                _ => Self::part_of_progress(&race.line, race.laps, slot, &r.progress),
            })
            .collect();
        RaceSheet::assemble(race.laps, order, parts)
    }

    fn part_of_progress(line: &Centreline, laps: u32, slot: usize, p: &Progress) -> Part {
        let mut c = CarSheet { grid: slot as u8 + 1, race_ms: p.finished_ms, out_lap: p.eliminated_ms.map(|_| p.lap), ..CarSheet::default() };
        let mut ends = Vec::new();
        let mut start = 0;
        for lap in 1..=laps {
            let Some(end) = lap_end(p, lap).filter(|&e| e >= start) else { break };
            c.lap_ms.push(end - start);
            c.sector_ms.push(sectors(line, p, lap, start, end));
            ends.push(end);
            start = end;
        }
        (c, ends)
    }

    fn part_of_ends(laps: u32, slot: usize, n: &LapEnds) -> Part {
        let mut c = CarSheet { grid: slot as u8 + 1, race_ms: n.finished_ms, ..CarSheet::default() };
        let mut ends = Vec::new();
        let mut start = 0;
        for &end in n.ends.iter().take(laps as usize) {
            if end < start {
                break;
            }
            c.lap_ms.push(end - start);
            c.sector_ms.push(None);
            ends.push(end);
            start = end;
        }
        (c, ends)
    }

    /// Best laps, the place at the end of each lap, laps led and the fastest lap from the cars' lap end times.
    fn assemble(laps: u32, order: Vec<usize>, parts: Vec<Part>) -> RaceSheet {
        let (mut cars, ends): (Vec<CarSheet>, Vec<Vec<u32>>) = parts.into_iter().unzip();
        let end_of = |slot: usize, lap: u32| ends[slot].get(lap as usize - 1).copied();
        for c in &mut cars {
            c.best_lap = c.lap_ms.iter().copied().min();
        }
        // positions: the order the line was crossed in at the end of each lap
        for slot in 0..cars.len() {
            cars[slot].pos_at.push(slot as u8 + 1);
            for lap in 1..=cars[slot].lap_ms.len() as u32 {
                let mine = end_of(slot, lap).unwrap_or(u32::MAX);
                let ahead = (0..cars.len()).filter(|&j| j != slot && end_of(j, lap).is_some_and(|t| t < mine || t == mine && j < slot)).count();
                cars[slot].pos_at.push(ahead as u8 + 1);
            }
            cars[slot].led = cars[slot].pos_at[1..].iter().filter(|&&p| p == 1).count() as u8;
        }
        // the fastest lap: the lowest time, the earlier crossing on a tie
        let fastest = (0..cars.len())
            .filter_map(|slot| {
                let best = cars[slot].best_lap?;
                let lap = cars[slot].lap_ms.iter().position(|&l| l == best)? as u32 + 1;
                Some((best, end_of(slot, lap)?, slot))
            })
            .min();
        if let Some((_, _, slot)) = fastest {
            cars[slot].fastest = true;
        }
        RaceSheet { laps, order, cars }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::tests::{drive, ring};

    /// `p` with every time scaled by `num / den` (a slower or faster car on the same laps).
    fn scaled(p: &Progress, num: u64, den: u64) -> Progress {
        let mut q = p.clone();
        let f = |t: u32| (t as u64 * num / den) as u32;
        q.splits.iter_mut().for_each(|s| *s = s.map(f));
        q.finished_ms = q.finished_ms.map(f);
        q.best_lap_ms = q.best_lap_ms.map(f);
        q
    }

    fn with_checkpoints() -> Centreline {
        let mut line = ring(24);
        line.checkpoints = vec![(line.length * 0.3, 1), (line.length * 0.6, 2)];
        line
    }

    #[test]
    fn laps_and_sectors_add_up() {
        let line = with_checkpoints();
        let p = drive(&line, 3, false, false);
        let s = RaceSheet::from_progress(&line, 3, &[&p], vec![0]);
        let c = &s.cars[0];
        assert_eq!(c.lap_ms.len(), 3);
        assert_eq!(c.lap_ms.iter().sum::<u32>(), p.finished_ms.unwrap());
        for (lap, sec) in c.lap_ms.iter().zip(&c.sector_ms) {
            let sec = sec.expect("sectors");
            assert_eq!(sec.iter().sum::<u32>(), *lap);
        }
        // the checkpoints sit at 30 % and 60 % of the lap, at a constant speed
        let sec = c.sector_ms[1].unwrap();
        let lap = c.lap_ms[1] as f32;
        assert!((sec[0] as f32 / lap - 0.3).abs() < 0.02 && (sec[1] as f32 / lap - 0.3).abs() < 0.02, "{sec:?} of {lap}");
        assert_eq!((c.grid, c.pos_at.clone(), c.led, c.fastest), (1, vec![1, 1, 1, 1], 3, true));
        assert_eq!(c.best_lap, p.best_lap_ms);
        assert_eq!(c.race_ms, p.finished_ms);
        assert_eq!(c.out_lap, None);
    }

    /// A track without checkpoints (or with one) takes the sector bounds from the key pass times: thirds of the lap.
    #[test]
    fn sectors_without_checkpoints_use_the_key_times() {
        let line = ring(24);
        let p = drive(&line, 3, false, false);
        let s = RaceSheet::from_progress(&line, 3, &[&p], vec![0]);
        let c = &s.cars[0];
        for (lap, sec) in c.lap_ms.iter().zip(&c.sector_ms) {
            let sec = sec.expect("sectors from the key times");
            assert_eq!(sec.iter().sum::<u32>(), *lap);
            for x in sec {
                assert!((x as f32 - *lap as f32 / 3.0).abs() < *lap as f32 * 0.05, "{sec:?} of {lap}");
            }
        }
    }

    /// Order, grid, positions per lap and laps led for a field; equal times keep the grid order.
    #[test]
    fn positions_follow_the_crossings() {
        let line = with_checkpoints();
        let base = drive(&line, 3, false, false);
        // slot 0 and 2 are equally slow, slot 1 is fastest, slot 3 is the slowest
        let ps = [scaled(&base, 11, 10), base.clone(), scaled(&base, 11, 10), scaled(&base, 12, 10)];
        let refs: Vec<&Progress> = ps.iter().collect();
        let order = vec![1, 0, 2, 3];
        let s = RaceSheet::from_progress(&line, 3, &refs, order.clone());
        for lap in 0..=3 {
            let places: Vec<u8> = s.cars.iter().map(|c| c.pos_at[lap]).collect();
            assert_eq!(places, if lap == 0 { vec![1, 2, 3, 4] } else { vec![2, 1, 3, 4] }, "end of lap {lap}");
        }
        for (place, &slot) in order.iter().enumerate() {
            assert_eq!(*s.cars[slot].pos_at.last().unwrap() as usize, place + 1);
            assert_eq!(s.cars[slot].grid as usize, slot + 1);
        }
        assert_eq!(s.cars.iter().map(|c| c.led).collect::<Vec<_>>(), vec![0, 3, 0, 0]);
        assert_eq!(s.cars.iter().map(|c| c.fastest).collect::<Vec<_>>(), vec![false, true, false, false]);
    }

    /// Knockout: a car out on lap 3 has two laps, the positions up to there, and the lap it was knocked out on.
    #[test]
    fn a_knocked_out_car_stops_at_its_lap() {
        let line = with_checkpoints();
        let base = drive(&line, 3, false, false);
        let mut out = scaled(&base, 12, 10);
        out.splits[16..].iter_mut().for_each(|s| *s = None);
        out.finished_ms = None;
        out.eliminated_ms = Some(out.splits[12].unwrap() + 500);
        out.lap = 3;
        let ps = [base, out];
        let refs: Vec<&Progress> = ps.iter().collect();
        let s = RaceSheet::from_progress(&line, 3, &refs, vec![0, 1]);
        let c = &s.cars[1];
        assert_eq!((c.lap_ms.len(), c.sector_ms.len(), c.pos_at.clone()), (2, 2, vec![2, 2, 2]));
        assert_eq!((c.out_lap, c.race_ms, c.led), (Some(3), None, 0));
        assert_eq!(s.cars[0].pos_at, vec![1, 1, 1, 1]);
    }

    /// REMASTER (#553): a car from the server's lap ends sits in the same places as one from `Progress`, without sectors.
    #[test]
    fn net_laps_give_the_same_places_without_sectors() {
        let line = with_checkpoints();
        let base = drive(&line, 3, false, false);
        let slow = scaled(&base, 12, 10);
        let ends: Vec<u32> = (1..=3).map(|l| lap_end(&slow, l).unwrap()).collect();
        let net = LapEnds { ends: ends.clone(), finished_ms: slow.finished_ms };
        let full = RaceSheet::from_progress(&line, 3, &[&base, &slow], vec![0, 1]);
        let parts = vec![RaceSheet::part_of_progress(&line, 3, 0, &base), RaceSheet::part_of_ends(3, 1, &net)];
        let s = RaceSheet::assemble(3, vec![0, 1], parts);
        assert_eq!(s.cars[0], full.cars[0]);
        let (a, b) = (&s.cars[1], &full.cars[1]);
        assert_eq!((&a.lap_ms, &a.pos_at, a.led, a.best_lap, a.fastest, a.race_ms), (&b.lap_ms, &b.pos_at, b.led, b.best_lap, b.fastest, b.race_ms));
        assert_eq!(a.sector_ms, vec![None; 3]);
        // the laps come in order, once; a finish without its last lap is that lap
        let mut n = LapEnds::default();
        for (lap, ms) in [(1, 10), (1, 11), (3, 30), (2, 20)] {
            n.lap_done(lap, ms);
        }
        assert_eq!(n.ends, vec![10, 20]);
        n.finished(3, 31);
        assert_eq!((n.ends, n.finished_ms), (vec![10, 20, 31], Some(31)));
    }
}
