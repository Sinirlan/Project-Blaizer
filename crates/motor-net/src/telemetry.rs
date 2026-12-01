//! Car-state telemetry (#715 phase 2, our design; re-notes/23 "Telemetry"): what the server can tell from the states it
//! relays, without track data. A diagnosis for the log, never a verdict: nothing is refused or changed.
//!
//! - Per car (`CarWatch`, races and weekly runs): a **teleport** (the position jumps further than the velocity explains,
//!   without a respawn), an **impossible speed** (or spin), an **endless fall** (no wheel down, far below the last ground).
//! - Per pair of cars (`RaceWatch`, races only: the weekly room's cars never touch): two cars **inside each other** for a
//!   while, and a **one-sided hit** (a car knocked away from another that felt nothing). Each game applies only its own
//!   car's half of a contact (re-notes/08 "Network cars"), so either one is a contact that only one game had.
//! - **Clock alignment:** the pair checks compare the cars at the same race clock (the owners' clocks, ms since GO), not
//!   as their states arrive. A check clock runs `BEHIND_MS` behind the newest states, and every car is interpolated to it.
//! - **Ghost rules:** a pair is left out while a game would let the two pass through each other (the game's
//!   `netplay::update_ghosts` and `NetCar::ghosted`): a player out, away or on a slow link, a car just after its respawn,
//!   a car not heard from. Finished cars and the grid (before GO) are left out too.
//! - One line per episode, at most `LINES_PER_KIND` of each kind per race (`Book`); the summary counts them all.
//!
//! No I/O and no clock of its own: the caller passes the states and the lag it measured.

use std::collections::VecDeque;

use crate::proto::StateBody;

/// design choice: a state's position this much off where the velocity says it should be, without a respawn, is a
/// teleport. The game's own snap distance for a network car (`netcar.rs`, "5 m or more snaps").
pub const TELEPORT_M: f32 = 5.0;
/// Two states further apart than this (ms of race clock) are not compared for a teleport: the velocity says little
/// about a longer gap.
pub const TELEPORT_GAP_MS: f64 = 250.0;
/// design choice: faster than this (m/s, the reported velocity or the distance between two states) is no driving.
/// About 1.3 x the fastest car seen in `netsim --telemetry` (96.9 m/s, car04 on RedRock; re-notes/23 "Telemetry").
pub const SPEED_MAX: f32 = 125.0;
/// design choice: an angular velocity over this (rad/s) is no driving either (same calibration: 19.1 rad/s at most).
pub const SPIN_MAX: f32 = 30.0;
/// design choice: a car with no wheel down this far (m) below the last state with one is falling out of the world.
pub const FALL_DROP_M: f32 = 150.0;
/// ... and one with no wheel down this long (ms) and at least `FALL_LONG_DROP_M` below (a car on its roof is not falling).
pub const FALL_MS: f64 = 8000.0;
pub const FALL_LONG_DROP_M: f32 = 20.0;
/// Lines of one kind in one race (or weekly run); the rest are only counted.
pub const LINES_PER_KIND: u32 = 10;

/// The pair checks step the check clock by this much (ms).
pub const STEP_MS: f64 = 50.0;
/// The check clock stays this far behind the newest state of the slowest car that is still heard from.
pub const BEHIND_MS: f64 = 100.0;
/// A car is not interpolated across two states further apart than this (no position at that clock).
pub const BRACKET_MS: f64 = 250.0;
/// States kept per car for the pair checks.
pub const HISTORY_MS: f64 = 1500.0;
/// The check clock never runs more than this behind its limit: after a stall it jumps (and stays inside the history).
pub const CATCH_UP_MS: f64 = 1000.0;
/// The game's ghost rules, copied (motor-net does not depend on motor-sim): `NET_GHOST_PING` (motor-sim netcar.rs),
/// `GHOST_OFF` (motorview netplay.rs), `NET_GHOST_AFTER_RESPAWN` and `NET_MAX_PREDICT` (netcar.rs).
pub const GHOST_PING_MS: f32 = 250.0;
pub const GHOST_OFF: f32 = 0.8;
pub const RESPAWN_GHOST_MS: f64 = 2000.0;
pub const STALE_MS: f64 = 500.0;
/// APPROX (the server has no hulls): the footprint two cars are checked with, half width and half length (m): the
/// smallest of the 14 cars' hull corners (`CarParams::corners`, printed by `netsim --telemetry`: half width 0.90 m of
/// car14, half length 1.92 m of car08), shrunk by a quarter, so that only cars well inside each other count.
pub const INNER_HALF: [f32; 2] = [0.68, 1.44];
/// Cars further apart in height than this (m) do not overlap (a bridge over a road).
pub const OVERLAP_HEIGHT_M: f32 = 1.5;
/// design choice: inside each other this long (ms) is an episode; a contact is over in a step or two.
pub const OVERLAP_MS: f64 = 300.0;
/// An impulse: a step of the flat velocity between two states (at most `HIT_GAP_MS` apart) that differs from the car's
/// own trend (its step before, the last one that was no impulse) by at least `HIT_DV` (m/s). Measured against the
/// trend because a fast corner alone changes the velocity by up to 1.4 m/s a step (42 m/s², `netsim --telemetry`).
pub const HIT_DV: f32 = 2.0;
pub const HIT_GAP_MS: f64 = 100.0;
/// APPROX: the outline a hit is checked with, half width and half length (m): the largest of the 14 cars' hull corners
/// but car14's long nose (2.45 m). An impulse is a hit by another car when the two outlines are at most `HIT_MARGIN_M`
/// apart (each game shows the other car a little off, 0.15-0.26 m RMS at 50-100 ms, re-notes/08) ...
pub const OUTER_HALF: [f32; 2] = [1.0, 2.2];
pub const HIT_MARGIN_M: f32 = 0.5;
/// ... and the impulse points away from it (cosine at least this; a wall hit mostly does not).
pub const HIT_AWAY: f32 = 0.6;
/// The other car's own impulse is looked for this far either side (ms): the two games had the contact at about the
/// same race clock, a ping apart at most (over `GHOST_PING_MS` the pair is ghosted anyway).
pub const HIT_WINDOW_MS: f64 = 200.0;
/// design choice: the other car took less than this share of the impulse (towards the first one): one-sided. The cars'
/// shares differ by their masses, not by this much.
pub const HIT_ONE_SIDED: f32 = 0.25;
/// After a one-sided hit the pair is not judged again for this long (ms): one line per knock.
pub const HIT_QUIET_MS: f64 = 1000.0;

/// What the checks find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Overlap,
    OneSided,
    Teleport,
    Speed,
    Fall,
}

const KINDS: usize = 5;
const KIND_NAMES: [(&str, &str); KINDS] = [("overlap", "overlaps"), ("one-sided hit", "one-sided hits"), ("teleport", "teleports"), ("speed", "speeds"), ("fall", "falls")];

/// The lag histogram: `LAG_STEP_MS` buckets from `LAG_FROM_MS`.
const LAG_FROM_MS: f64 = -500.0;
const LAG_STEP_MS: f64 = 10.0;
const LAG_BUCKETS: usize = 300;

/// A state, as far as the checks need it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub clock_ms: f64,
    /// the `.MDE` block's position
    pub pos: [f32; 3],
    /// radians; forward is (sin yaw, cos yaw) in x, z (`mde::CarState::matrix`)
    pub yaw: f32,
    pub vel: [f32; 3],
    pub ang: [f32; 3],
    /// a wheel is on the ground (`.MDE` flags bits 5-8)
    pub grounded: bool,
    pub respawns: u8,
    pub finished: bool,
}

impl Sample {
    /// The fields of the 30-byte block as `mde::CarState::parse` reads them: yaw u16 / 8192 at 14, position at 18; flags
    /// bits 5-7 are byte 10's bits 5-7, flags bit 8 is byte 11's bit 4.
    pub fn of(st: &StateBody) -> Sample {
        let b = &st.block;
        let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let yaw = f32::from(u16::from_le_bytes([b[14], b[15]])) / 8192.0;
        let grounded = b[10] & 0xe0 != 0 || b[11] & 0x10 != 0;
        Sample { clock_ms: st.clock_ms, pos: [f(18), f(22), f(26)], yaw, vel: st.vel, ang: st.ang, grounded, respawns: st.respawns, finished: st.finished_ms.is_some() }
    }
}

fn len(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len2(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// `1:23.456` of a race clock.
fn at(ms: f64) -> String {
    let ms = ms.max(0.0) as u64;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// What a race (or a weekly run) found: the counts, and the lines not yet taken by the caller.
#[derive(Debug, Clone, Default)]
pub struct Book {
    counts: [u32; KINDS],
    hidden: u32,
    lines: Vec<String>,
}

impl Book {
    fn note(&mut self, kind: Kind, text: String) {
        let k = kind as usize;
        self.counts[k] += 1;
        if self.counts[k] <= LINES_PER_KIND {
            self.lines.push(text);
        } else {
            self.hidden += 1;
        }
    }

    /// The lines found since the last call.
    pub fn drain(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    pub fn count(&self, kind: Kind) -> u32 {
        self.counts[kind as usize]
    }

    /// `clean`, or every kind with its count.
    pub fn tally(&self) -> String {
        if self.counts.iter().all(|&c| c == 0) {
            return "clean".into();
        }
        let parts: Vec<String> = self.counts.iter().zip(KIND_NAMES).map(|(&c, (one, many))| format!("{c} {}", if c == 1 { one } else { many })).collect();
        let hidden = if self.hidden > 0 { format!(" ({} lines not shown)", self.hidden) } else { String::new() };
        format!("{}{hidden}", parts.join(", "))
    }
}

/// The checks of one car, state by state.
#[derive(Debug, Clone)]
pub struct CarWatch {
    pub name: String,
    last: Option<Sample>,
    /// the height of the last state with a wheel down
    ground_y: Option<f32>,
    /// no wheel down since this clock, from this height
    air: Option<(f64, f32)>,
    fall_told: bool,
    speeding: bool,
    /// finished: no more checks
    done: bool,
    /// the longest gap between two states (ms of race clock)
    pub gap_ms: f64,
    lags: Vec<u32>,
}

impl CarWatch {
    pub fn new(name: &str) -> CarWatch {
        CarWatch { name: name.to_owned(), last: None, ground_y: None, air: None, fall_told: false, speeding: false, done: false, gap_ms: 0.0, lags: vec![0; LAG_BUCKETS] }
    }

    /// A newer state of the car. `lag_ms` = the server's race clock when it came minus the state's clock: the way up
    /// and the error of the owner's clock. Before GO and after the finish nothing is checked.
    pub fn take(&mut self, s: &Sample, lag_ms: f64, book: &mut Book) {
        if s.clock_ms < 0.0 || self.done {
            return;
        }
        self.done = s.finished;
        let bucket = ((lag_ms - LAG_FROM_MS) / LAG_STEP_MS).clamp(0.0, (LAG_BUCKETS - 1) as f64) as usize;
        self.lags[bucket] += 1;
        let mut moved = 0.0f32;
        if let Some(p) = self.last {
            let dt = s.clock_ms - p.clock_ms;
            self.gap_ms = self.gap_ms.max(dt);
            if p.respawns != s.respawns {
                (self.air, self.ground_y, self.fall_told) = (None, None, false);
            } else if dt > 0.0 && dt <= TELEPORT_GAP_MS {
                let half = dt as f32 / 2000.0;
                let miss = len([0, 1, 2].map(|i| s.pos[i] - p.pos[i] - (p.vel[i] + s.vel[i]) * half));
                if miss > TELEPORT_M {
                    book.note(Kind::Teleport, format!("{} jumped {miss:.1} m at {} without a respawn", self.name, at(s.clock_ms)));
                } else if dt >= 20.0 {
                    // a jump is a teleport, not a speed as well
                    moved = len(sub(s.pos, p.pos)) / (dt as f32 / 1000.0);
                }
            }
        }
        let (speed, spin) = (len(s.vel).max(moved), len(s.ang));
        let fast = speed > SPEED_MAX || spin > SPIN_MAX;
        if fast && !self.speeding {
            let text = if speed > SPEED_MAX { format!("{} at {speed:.0} m/s ({:.0} km/h) at {}", self.name, speed * 3.6, at(s.clock_ms)) } else { format!("{} spinning at {spin:.0} rad/s at {}", self.name, at(s.clock_ms)) };
            book.note(Kind::Speed, text);
        }
        self.speeding = fast;
        if s.grounded {
            (self.air, self.ground_y, self.fall_told) = (None, Some(s.pos[1]), false);
        } else {
            let from = self.ground_y.unwrap_or(s.pos[1]);
            let (since, y0) = *self.air.get_or_insert((s.clock_ms, from));
            let (dur, drop) = (s.clock_ms - since, y0 - s.pos[1]);
            if !self.fall_told && (drop >= FALL_DROP_M || (dur >= FALL_MS && drop >= FALL_LONG_DROP_M)) {
                self.fall_told = true;
                book.note(Kind::Fall, format!("{} has been falling for {:.1} s since {} ({drop:.0} m down) without a respawn", self.name, dur / 1000.0, at(since)));
            }
        }
        self.last = Some(*s);
    }

    /// The median lag of the states taken, ms; none before the first.
    pub fn lag_median(&self) -> Option<f64> {
        median(&self.lags)
    }

    /// The line of a weekly run: the tally, the longest silence, the lag.
    pub fn summary(&self, book: &Book) -> String {
        let mut s = book.tally();
        if self.last.is_some() {
            s += &format!("; longest silence {:.0} ms", self.gap_ms);
        }
        if let Some(m) = self.lag_median() {
            s += &format!("; state lag median {m:.0} ms");
        }
        s
    }
}

fn median(h: &[u32]) -> Option<f64> {
    let total: u64 = h.iter().map(|&c| u64::from(c)).sum();
    if total == 0 {
        return None;
    }
    let mut seen = 0u64;
    for (i, &c) in h.iter().enumerate() {
        seen += u64::from(c);
        if seen * 2 >= total {
            return Some(LAG_FROM_MS + (i as f64 + 0.5) * LAG_STEP_MS);
        }
    }
    None
}

/// A car where the check clock is.
#[derive(Debug, Clone, Copy)]
struct Pose {
    pos: [f32; 3],
    yaw: f32,
}

/// A state in a race's history, with how far its velocity step left the car's trend (flat, m/s; 0 = not known).
#[derive(Debug, Clone, Copy)]
struct Entry {
    s: Sample,
    /// the clock between this state and the one before
    mid: f64,
    kick: [f32; 2],
}

/// One car of a race.
#[derive(Debug, Clone)]
struct Car {
    watch: CarWatch,
    hist: VecDeque<Entry>,
    /// the car's velocity step between states when nothing hits it (flat, m/s); none after a gap or a respawn
    trend: Option<[f32; 2]>,
    /// the last step was an impulse: the trend was kept for this step, the next one takes it on again
    kept: bool,
    /// impulses not judged yet: their `Entry::mid` and `kick`
    hits: VecDeque<(f64, [f32; 2])>,
    ghost_until: f64,
    here: bool,
    away: bool,
    slow: bool,
}

/// Two cars (the lower slot first).
#[derive(Debug, Clone, Default)]
struct Pair {
    /// inside each other since this check clock, until the last
    since: Option<f64>,
    last: f64,
    deep: f32,
    /// no one-sided hit is judged before this clock
    quiet_until: f64,
}

/// The checks of one race: every car's own and every pair's.
#[derive(Debug, Clone)]
pub struct RaceWatch {
    cars: Vec<Car>,
    pairs: Vec<Pair>,
    pub book: Book,
    /// every one-sided hit: the knocked car's slot, the other's, the race clock (for tools: `netsim --telemetry`)
    pub one_sided: Vec<(usize, usize, f64)>,
    /// the check clock: pairs are checked up to here
    t: f64,
}

impl RaceWatch {
    /// The race's cars by slot.
    pub fn new(names: &[String]) -> RaceWatch {
        let cars = names.iter().map(|n| Car { watch: CarWatch::new(n), hist: VecDeque::new(), trend: None, kept: false, hits: VecDeque::new(), ghost_until: f64::NEG_INFINITY, here: true, away: false, slow: false }).collect();
        RaceWatch { cars, pairs: vec![Pair::default(); names.len() * names.len()], book: Book::default(), one_sided: Vec::new(), t: 0.0 }
    }

    /// A newer state of the car in `slot` (`CarWatch::take` for `lag_ms`).
    pub fn state(&mut self, slot: usize, st: &StateBody, lag_ms: f64) {
        let Some(c) = self.cars.get_mut(slot) else { return };
        let s = Sample::of(st);
        c.watch.take(&s, lag_ms, &mut self.book);
        if s.clock_ms < 0.0 {
            return;
        }
        let mut e = Entry { s, mid: s.clock_ms, kick: [0.0; 2] };
        match c.hist.back().map(|e| e.s) {
            Some(p) if p.respawns != s.respawns => {
                c.ghost_until = s.clock_ms + RESPAWN_GHOST_MS;
                (c.trend, c.kept) = (None, false);
            }
            Some(p) if s.clock_ms - p.clock_ms <= HIT_GAP_MS => {
                let dv = [s.vel[0] - p.vel[0], s.vel[2] - p.vel[2]];
                e.mid = (p.clock_ms + s.clock_ms) / 2.0;
                if let Some(tr) = c.trend {
                    e.kick = [dv[0] - tr[0], dv[1] - tr[1]];
                    if len2(e.kick) >= HIT_DV {
                        c.hits.push_back((e.mid, e.kick));
                    }
                }
                // the trend stays the one from before a knock for one step (the rebound is measured against it), and
                // follows the car again after it, so that a new corner is no knock
                let kick = len2(e.kick) >= HIT_DV;
                if !kick || c.kept || c.trend.is_none() {
                    c.trend = Some(dv);
                }
                c.kept = kick && !c.kept;
            }
            _ => (c.trend, c.kept) = (None, false),
        }
        c.hist.push_back(e);
        while c.hist.front().is_some_and(|f| s.clock_ms - f.s.clock_ms > HISTORY_MS) {
            c.hist.pop_front();
        }
    }

    /// What the room says of the car's player: still in the race, away, the ping (ms).
    pub fn room(&mut self, slot: usize, here: bool, away: bool, ping_ms: f32) {
        let Some(c) = self.cars.get_mut(slot) else { return };
        c.slow = if c.slow { ping_ms >= GHOST_PING_MS * GHOST_OFF } else { ping_ms > GHOST_PING_MS };
        (c.here, c.away) = (here, away);
    }

    /// Check the pairs up to where every car that is heard from has states.
    pub fn advance(&mut self) {
        let newest: Vec<f64> = self.cars.iter().filter(|c| c.here && !c.watch.done).filter_map(|c| c.hist.back().map(|e| e.s.clock_ms)).collect();
        let Some(max) = newest.iter().copied().reduce(f64::max) else { return };
        // a car that is not heard from does not hold the others back: it is a ghost where they are
        let limit = newest.iter().copied().filter(|&c| c >= max - STALE_MS).fold(f64::INFINITY, f64::min) - BEHIND_MS;
        self.t = self.t.max(limit - CATCH_UP_MS);
        while self.t <= limit {
            self.step(self.t);
            self.t += STEP_MS;
        }
    }

    /// The race is over: the episodes still open are ended. The summary (without the race's name).
    pub fn finish(&mut self) -> String {
        let n = self.cars.len();
        for i in 0..n {
            for j in i + 1..n {
                self.end_overlap(i, j);
            }
        }
        let mut s = self.book.tally();
        let named = |f: &dyn Fn(&CarWatch) -> Option<f64>| self.cars.iter().filter_map(|c| f(&c.watch).map(|v| (v, c.watch.name.as_str()))).max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((gap, name)) = named(&|w| w.last.map(|_| w.gap_ms)) {
            s += &format!("; longest silence {name} {gap:.0} ms");
        }
        let mut all = vec![0u32; LAG_BUCKETS];
        for c in &self.cars {
            all.iter_mut().zip(&c.watch.lags).for_each(|(a, b)| *a += b);
        }
        if let (Some(m), Some((worst, name))) = (median(&all), named(&|w| w.lag_median())) {
            s += &format!("; state lag median {m:.0} ms, worst {name} {worst:.0} ms");
        }
        s
    }

    /// The car where clock `t` is, if the other cars could touch it there.
    fn solid(&self, i: usize, t: f64) -> Option<Pose> {
        let c = &self.cars[i];
        if !c.here || c.away || c.slow || t < c.ghost_until || t < 0.0 {
            return None;
        }
        let k = c.hist.partition_point(|e| e.s.clock_ms <= t);
        let a = &c.hist.get(k.checked_sub(1)?)?.s;
        if a.finished {
            return None;
        }
        let Some(b) = c.hist.get(k).map(|e| &e.s) else {
            // the newest state is exactly at `t`, or `t` is past it: a guess the game would not take as solid
            return (a.clock_ms == t).then_some(Pose { pos: a.pos, yaw: a.yaw });
        };
        if b.clock_ms - a.clock_ms > BRACKET_MS {
            return None;
        }
        let f = ((t - a.clock_ms) / (b.clock_ms - a.clock_ms)) as f32;
        let mut dyaw = (b.yaw - a.yaw).rem_euclid(std::f32::consts::TAU);
        if dyaw > std::f32::consts::PI {
            dyaw -= std::f32::consts::TAU;
        }
        Some(Pose { pos: [0, 1, 2].map(|i| a.pos[i] + (b.pos[i] - a.pos[i]) * f), yaw: a.yaw + dyaw * f })
    }

    fn step(&mut self, t: f64) {
        let n = self.cars.len();
        let poses: Vec<Option<Pose>> = (0..n).map(|i| self.solid(i, t)).collect();
        for i in 0..n {
            for j in i + 1..n {
                match poses[i].zip(poses[j]).and_then(|(a, b)| overlap(&a, &b)) {
                    Some(d) => {
                        let p = &mut self.pairs[i * n + j];
                        p.since.get_or_insert(t);
                        (p.last, p.deep) = (t, p.deep.max(d));
                    }
                    None => self.end_overlap(i, j),
                }
            }
        }
        for a in 0..n {
            while let Some(&(when, dv)) = self.cars[a].hits.front() {
                if when > t - HIT_WINDOW_MS {
                    break;
                }
                self.cars[a].hits.pop_front();
                self.judge(a, when, dv);
            }
        }
    }

    fn end_overlap(&mut self, i: usize, j: usize) {
        let n = self.cars.len();
        let p = &mut self.pairs[i * n + j];
        let Some(since) = p.since.take() else { return };
        let (dur, deep) = (p.last - since + STEP_MS, std::mem::take(&mut p.deep));
        if dur >= OVERLAP_MS {
            let text = format!("{} and {} inside each other for {:.1} s from {} ({deep:.1} m deep)", self.cars[i].watch.name, self.cars[j].watch.name, dur / 1000.0, at(since));
            self.book.note(Kind::Overlap, text);
        }
    }

    /// An impulse of car `a` at clock `when`: was it a hit by a car that did not feel it?
    fn judge(&mut self, a: usize, when: f64, dv: [f32; 2]) {
        let Some(pa) = self.solid(a, when) else { return };
        let mag = len2(dv);
        let near = (0..self.cars.len())
            .filter(|&b| b != a)
            .filter_map(|b| {
                let pb = self.solid(b, when)?;
                let off = [pa.pos[0] - pb.pos[0], pa.pos[2] - pb.pos[2]];
                let d = len2(off);
                let dir = [off[0] / d, off[1] / d];
                let close = (pa.pos[1] - pb.pos[1]).abs() <= OVERLAP_HEIGHT_M && sat(&pa, &pb, OUTER_HALF) >= -HIT_MARGIN_M;
                (close && d > 0.01 && dot2(dv, dir) >= HIT_AWAY * mag).then_some((d, b, dir))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((_, b, dir)) = near else { return };
        let n = self.cars.len();
        let pair = &mut self.pairs[a.min(b) * n + a.max(b)];
        if when < pair.quiet_until {
            return;
        }
        // the other car's largest knock towards the first one's side, around the same clock
        let felt = self.cars[b].hist.iter().filter(|e| (e.mid - when).abs() <= HIT_WINDOW_MS).map(|e| -dot2(e.kick, dir)).fold(0.0f32, f32::max) + 0.0; // never "-0.0" in the line
        if felt < HIT_ONE_SIDED * mag {
            pair.quiet_until = when + HIT_QUIET_MS;
            self.one_sided.push((a, b, when));
            let (na, nb) = (&self.cars[a].watch.name, &self.cars[b].watch.name);
            let text = format!("one-sided hit at {}: {na} knocked {mag:.1} m/s away from {nb}, {nb} felt {felt:.1} m/s", at(when));
            self.book.note(Kind::OneSided, text);
        }
    }
}

/// How deep two cars' footprints (`INNER_HALF`, turned by their yaws) are inside each other, if they are.
fn overlap(a: &Pose, b: &Pose) -> Option<f32> {
    let d = sat(a, b, INNER_HALF);
    ((a.pos[1] - b.pos[1]).abs() <= OVERLAP_HEIGHT_M && d > 0.0).then_some(d)
}

/// Two boxes of half size `half` (width, length) at the poses, flat: how deep they overlap (> 0), or at least how far
/// apart they are (< 0, the widest gap along the four separating axes).
fn sat(a: &Pose, b: &Pose, half: [f32; 2]) -> f32 {
    let axes = |yaw: f32| {
        let (s, c) = yaw.sin_cos();
        // right, forward
        [[c, -s], [s, c]]
    };
    let (aa, ba) = (axes(a.yaw), axes(b.yaw));
    let off = [b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]];
    let reach = |ax: &[[f32; 2]; 2], u: [f32; 2]| half[0] * dot2(ax[0], u).abs() + half[1] * dot2(ax[1], u).abs();
    aa.iter().chain(&ba).map(|u| reach(&aa, *u) + reach(&ba, *u) - dot2(off, *u).abs()).fold(f32::INFINITY, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::MDE_BYTES;

    /// A state at `clock` ms: position, yaw, velocity, a wheel down or not.
    fn body(clock: f64, pos: [f32; 3], yaw: f32, vel: [f32; 3], grounded: bool) -> StateBody {
        let mut block = [0u8; MDE_BYTES];
        block[14..16].copy_from_slice(&((yaw.rem_euclid(std::f32::consts::TAU) * 8192.0) as u16).to_le_bytes());
        for i in 0..3 {
            block[18 + 4 * i..22 + 4 * i].copy_from_slice(&pos[i].to_le_bytes());
        }
        if grounded {
            block[10] = 0xe0;
            block[11] = 0x10;
        }
        StateBody { clock_ms: clock, block, vel, ang: [0.0; 3], respawns: 0, lap: 1, keys: 0, finished_ms: None }
    }

    /// A car driving along z at `v` m/s from `z0`, x = `x`, states every 33 ms from `from` to `to` ms.
    fn drive(x: f32, z0: f32, v: f32, from: f64, to: f64) -> Vec<StateBody> {
        let mut out = Vec::new();
        let mut t = from;
        while t <= to {
            out.push(body(t, [x, 0.0, z0 + v * (t / 1000.0) as f32], 0.0, [0.0, 0.0, v], true));
            t += 33.0;
        }
        out
    }

    /// Move the state's position on axis `i` by `by` m.
    fn shift(s: &mut StateBody, i: usize, by: f32) {
        let o = 18 + 4 * i;
        let v = f32::from_le_bytes([s.block[o], s.block[o + 1], s.block[o + 2], s.block[o + 3]]) + by;
        s.block[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn car(states: &[StateBody]) -> (CarWatch, Book) {
        let (mut w, mut b) = (CarWatch::new("ANNA"), Book::default());
        for st in states {
            w.take(&Sample::of(st), 40.0, &mut b);
        }
        (w, b)
    }

    fn race(cars: &[Vec<StateBody>]) -> RaceWatch {
        let names: Vec<String> = (0..cars.len()).map(|i| ["ANNA", "BOB", "CLEO"][i].to_string()).collect();
        let mut w = RaceWatch::new(&names);
        let longest = cars.iter().map(Vec::len).max().unwrap_or(0);
        for k in 0..longest {
            for (slot, states) in cars.iter().enumerate() {
                if let Some(st) = states.get(k) {
                    w.state(slot, st, 40.0);
                }
            }
            w.advance();
        }
        w
    }

    #[test]
    fn the_sample_reads_the_block_as_the_mde_parser_does() {
        let s = Sample::of(&body(10.0, [1.0, -2.5, 300.0], 1.5, [0.0; 3], true));
        assert_eq!(s.pos, [1.0, -2.5, 300.0]);
        assert!((s.yaw - 1.5).abs() < 1e-3 && s.grounded);
        let mut st = body(0.0, [0.0; 3], 0.0, [0.0; 3], false);
        assert!(!Sample::of(&st).grounded);
        // flags bit 8 alone (wheel BL)
        st.block[11] = 0x10;
        assert!(Sample::of(&st).grounded);
    }

    #[test]
    fn a_clean_drive_is_clean() {
        let (w, b) = car(&drive(0.0, 0.0, 60.0, -2000.0, 20_000.0));
        assert_eq!(b.tally(), "clean");
        assert!(w.summary(&b).starts_with("clean; longest silence 33 ms; state lag median 45 ms"), "{}", w.summary(&b));
    }

    #[test]
    fn a_jump_without_a_respawn_is_a_teleport() {
        let mut st = drive(0.0, 0.0, 30.0, 0.0, 3000.0);
        for s in &mut st[50..] {
            shift(s, 2, 12.0);
        }
        let (_, mut b) = car(&st);
        assert_eq!(b.count(Kind::Teleport), 1);
        assert!(b.drain()[0].starts_with("ANNA jumped 12.0 m at 0:01.650"));
        // the same jump with a respawn is none
        for s in &mut st[50..] {
            s.respawns = 1;
        }
        assert_eq!(car(&st).1.count(Kind::Teleport), 0);
        // nor is one across a long silence
        let gap: Vec<StateBody> = st.iter().enumerate().filter(|(i, _)| !(40..50).contains(i)).map(|(_, s)| StateBody { respawns: 0, ..*s }).collect();
        assert_eq!(car(&gap).1.count(Kind::Teleport), 0);
    }

    #[test]
    fn too_fast_is_one_line_per_episode() {
        let (_, mut b) = car(&drive(0.0, 0.0, 200.0, 0.0, 3000.0));
        assert_eq!(b.count(Kind::Speed), 1);
        let lines = b.drain();
        assert!(lines[0].starts_with("ANNA at 200 m/s (720 km/h) at 0:00.000"), "{lines:?}");
        let mut st = drive(0.0, 0.0, 30.0, 0.0, 5000.0);
        for k in (20..30).chain(80..90) {
            st[k].ang = [0.0, 45.0, 0.0];
        }
        let (_, mut b) = car(&st);
        assert_eq!(b.count(Kind::Speed), 2);
        assert!(b.drain()[0].starts_with("ANNA spinning at 45 rad/s at 0:00.660"));
    }

    #[test]
    fn a_fall_is_far_down_and_a_roof_is_not() {
        let mut st = drive(0.0, 0.0, 30.0, 0.0, 12_000.0);
        let start = st[30].clock_ms;
        for s in &mut st[30..] {
            let t = ((s.clock_ms - start) / 1000.0) as f32;
            s.block[10] = 0;
            s.block[11] = 0;
            s.block[22..26].copy_from_slice(&(-7.9 * t * t).to_le_bytes());
        }
        let (_, mut b) = car(&st);
        assert_eq!(b.count(Kind::Fall), 1);
        let lines = b.drain();
        assert!(lines[0].starts_with("ANNA has been falling for 4.4 s since 0:00.990 (152 m down)"), "{lines:?}");
        // 12 s on its roof on the road: no wheel down, no drop
        let roof: Vec<StateBody> = (0..364).map(|i| body(f64::from(i) * 33.0, [0.0; 3], 0.0, [0.0; 3], false)).collect();
        assert_eq!(car(&roof).1.count(Kind::Fall), 0);
    }

    #[test]
    fn the_lines_of_a_kind_are_capped_and_all_counted() {
        let mut st = drive(0.0, 0.0, 30.0, 0.0, 10_000.0);
        for k in 0..15 {
            for s in &mut st[10 + 15 * k..] {
                shift(s, 0, 8.0);
            }
        }
        let (_, mut b) = car(&st);
        assert_eq!((b.count(Kind::Teleport), b.drain().len()), (15, LINES_PER_KIND as usize));
        assert_eq!(b.tally(), "0 overlaps, 0 one-sided hits, 15 teleports, 0 speeds, 0 falls (5 lines not shown)");
    }

    #[test]
    fn cars_inside_each_other_for_a_while() {
        // BOB drives through ANNA's lane for a second: 2 m to the side, then on top of it, then away
        let anna = drive(0.0, 0.0, 30.0, 0.0, 6000.0);
        let bob: Vec<StateBody> = anna.iter().map(|s| {
            let x = if (2000.0..3000.0).contains(&s.clock_ms) { 0.3 } else { 3.0 };
            let mut b = *s;
            b.block[18..22].copy_from_slice(&f32::to_le_bytes(x));
            b
        }).collect();
        let mut w = race(&[anna.clone(), bob.clone()]);
        w.finish();
        assert_eq!(w.book.count(Kind::Overlap), 1);
        let lines = w.book.drain();
        assert!(lines[0].starts_with("ANNA and BOB inside each other for 0.9 s from 0:02.050"), "{lines:?}");
        // a touch that is over in a moment is no episode
        let brief: Vec<StateBody> = bob.iter().map(|s| {
            let mut b = *s;
            let x = if (2000.0..2200.0).contains(&s.clock_ms) { 0.3 } else { 3.0 };
            b.block[18..22].copy_from_slice(&f32::to_le_bytes(x));
            b
        }).collect();
        let mut w = race(&[anna.clone(), brief]);
        assert!(w.finish().starts_with("clean"));
        // one above the other (a bridge) is none
        let above: Vec<StateBody> = bob.iter().map(|s| {
            let mut b = *s;
            b.block[22..26].copy_from_slice(&f32::to_le_bytes(6.0));
            b
        }).collect();
        let mut w = race(&[anna, above]);
        w.finish();
        assert_eq!(w.book.count(Kind::Overlap), 0);
    }

    #[test]
    fn the_pairs_are_compared_at_the_same_race_clock() {
        // both drive the same line, BOB 9 m ahead: never inside each other at the same clock
        let anna = drive(0.0, 0.0, 30.0, 0.0, 5000.0);
        let bob = drive(0.0, 9.0, 30.0, 0.0, 5000.0);
        let mut w = RaceWatch::new(&["ANNA".into(), "BOB".into()]);
        // BOB's states come 300 ms after ANNA's of the same clock: when ANNA's of clock t arrives, BOB's newest is of
        // t - 300, which is where ANNA is at t (compared as they arrive, they would be inside each other)
        let lag = 9;
        for k in 0..anna.len() + lag {
            if let Some(s) = anna.get(k) {
                w.state(0, s, 40.0);
            }
            if let Some(s) = k.checked_sub(lag).and_then(|k| bob.get(k)) {
                w.state(1, s, 340.0);
            }
            w.advance();
        }
        assert!(w.finish().starts_with("clean; longest silence"));
        // the same two at the same place and clock are found though BOB's states come late
        let bob = drive(0.3, 0.0, 30.0, 0.0, 5000.0);
        let mut w = RaceWatch::new(&["ANNA".into(), "BOB".into()]);
        for k in 0..anna.len() + lag {
            if let Some(s) = anna.get(k) {
                w.state(0, s, 40.0);
            }
            if let Some(s) = k.checked_sub(lag).and_then(|k| bob.get(k)) {
                w.state(1, s, 340.0);
            }
            w.advance();
        }
        let sum = w.finish();
        assert_eq!(w.book.count(Kind::Overlap), 1);
        assert!(sum.ends_with("state lag median 45 ms, worst BOB 345 ms"), "{sum}");
    }

    #[test]
    fn ghosted_pairs_are_left_out() {
        let anna = drive(0.0, 0.0, 30.0, 0.0, 4000.0);
        let bob = drive(0.3, 0.0, 30.0, 0.0, 4000.0);
        let run = |setup: &dyn Fn(&mut RaceWatch), bob: &[StateBody]| {
            let mut w = RaceWatch::new(&["ANNA".into(), "BOB".into()]);
            for (k, a) in anna.iter().enumerate() {
                setup(&mut w);
                w.state(0, a, 40.0);
                if let Some(s) = bob.get(k) {
                    w.state(1, s, 40.0);
                }
                w.advance();
            }
            w.finish();
            w.book.count(Kind::Overlap)
        };
        assert_eq!(run(&|_| {}, &bob), 1);
        assert_eq!(run(&|w| w.room(1, true, true, 50.0), &bob), 0, "away");
        assert_eq!(run(&|w| w.room(1, false, false, 50.0), &bob), 0, "out");
        assert_eq!(run(&|w| w.room(1, true, false, 300.0), &bob), 0, "slow");
        // just respawned: ghosted for 2 s, then 2 s solid again
        let respawned: Vec<StateBody> = bob.iter().map(|s| StateBody { respawns: u8::from(s.clock_ms >= 33.0), ..*s }).collect();
        assert_eq!(run(&|_| {}, &respawned), 1, "solid again after the respawn's 2 s");
        let cut: Vec<StateBody> = respawned.into_iter().filter(|s| s.clock_ms <= 2000.0).collect();
        assert_eq!(run(&|_| {}, &cut), 0, "ghosted up to the end");
        // BOB goes silent at 1 s: the check clock goes on with ANNA alone
        let silent: Vec<StateBody> = bob.iter().copied().filter(|s| s.clock_ms < 1000.0).collect();
        assert_eq!(run(&|_| {}, &silent), 1);
        // finished cars are left out
        let done: Vec<StateBody> = bob.iter().map(|s| StateBody { finished_ms: Some(1), ..*s }).collect();
        assert_eq!(run(&|_| {}, &done), 0, "finished");
        // a ping hovering at the limit stays slow until under 80 % of it
        let mut w = RaceWatch::new(&["ANNA".into()]);
        for (ping, slow) in [(260.0, true), (240.0, true), (199.0, false), (240.0, false)] {
            w.room(0, true, false, ping);
            assert_eq!(w.cars[0].slow, slow, "{ping}");
        }
    }

    #[test]
    fn a_hit_only_one_game_had() {
        // side by side, BOB 2 m to the right; at 2 s ANNA is knocked 5 m/s to the left (away from BOB)
        let knock = |states: &mut Vec<StateBody>, slot_dx: f32| {
            for s in states.iter_mut().filter(|s| s.clock_ms >= 2000.0) {
                s.vel[0] += slot_dx;
            }
        };
        let mut anna = drive(0.0, 0.0, 30.0, 0.0, 5000.0);
        let mut bob = drive(2.0, 0.0, 30.0, 0.0, 5000.0);
        knock(&mut anna, -5.0);
        let mut w = race(&[anna.clone(), bob.clone()]);
        w.finish();
        assert_eq!(w.book.count(Kind::OneSided), 1);
        let line = &w.book.drain()[0];
        assert_eq!(line, "one-sided hit at 0:01.996: ANNA knocked 5.0 m/s away from BOB, BOB felt 0.0 m/s");
        // BOB felt its share too: a contact both games had
        knock(&mut bob, 3.0);
        let mut w = race(&[anna.clone(), bob]);
        assert!(w.finish().starts_with("clean"));
        // knocked towards BOB: a wall on the other side, not BOB
        let mut anna = drive(0.0, 0.0, 30.0, 0.0, 5000.0);
        knock(&mut anna, 5.0);
        let mut w = race(&[anna, drive(2.0, 0.0, 30.0, 0.0, 5000.0)]);
        assert!(w.finish().starts_with("clean"));
        // a hard corner side by side (both turn away together, 1.4 m/s a step) is no knock
        let corner = |x: f32| -> Vec<StateBody> {
            drive(x, 0.0, 30.0, 0.0, 5000.0).into_iter().map(|mut s| {
                s.vel[0] = -42.0 * ((s.clock_ms - 1000.0) / 1000.0).clamp(0.0, 1.0) as f32;
                s
            }).collect()
        };
        let mut w = race(&[corner(0.0), corner(2.0)]);
        assert!(w.finish().starts_with("clean"));
        // nobody near: a wall
        let mut anna = drive(0.0, 0.0, 30.0, 0.0, 5000.0);
        knock(&mut anna, -5.0);
        let mut w = race(&[anna, drive(20.0, 0.0, 30.0, 0.0, 5000.0)]);
        assert!(w.finish().starts_with("clean"));
    }

    #[test]
    fn nothing_before_go() {
        let mut st = drive(0.0, 0.0, 0.0, -5000.0, -100.0);
        st[40].vel = [0.0, 0.0, 500.0];
        st[60].block[18..22].copy_from_slice(&f32::to_le_bytes(50.0));
        let (w, b) = car(&st);
        assert!(b.tally() == "clean" && w.lag_median().is_none());
    }
}
