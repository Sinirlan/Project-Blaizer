//! motorrace — headless race test: 8 bot cars on the grid, full race with checkpoints and laps.
//!
//!   motorrace [installed_game] [--track N] [--laps L] [--cars 1,2,3,...] [--difficulty easy|medium|hard|beginner]
//!             [--ai-style classic|rivals]   how the AI cars drive (#577; default classic = the original's driver)
//!             [--weather dry|light|rain]   the race's weather (#201; default dry): rain makes the paved surfaces slippery
//!             [--no-shelter]     a wet race is wet under cover too (#736: as before the shelter map), for a comparison
//!             [--no-water]       a wet race's puddles neither drag the cars nor float their tyres (#744 phase 3: as
//!                                before it), for a comparison; with the water on a wet --batch adds the car-seconds
//!                                with a wheel in 3 mm of water or more and with a tyre floating past half
//!             [--stats]          after the result: finishers, position changes (all, and after the first 15 s: the start
//!                                scramble is not racing), car-to-car contacts (all, and in the first 15 s), the spread of
//!                                the field 8 s after GO (leader to last car, m), laps down at the flag, the Rivals attacks
//!                                started / completed (a car length clear ahead) / given up, the defending moves made / held
//!                                and the lapping cars let through (#577); off the grid (#613): each car's largest move
//!                                sideways in the first 2 s after GO and its largest steering in the first second; the
//!                                progress tracking (#604): every flip of a pair's order (settled or not), the share of
//!                                frames above 36 km/h whose race distance stood still, the live gaps' jitter (ms per frame)
//!             [--attacks]        one line per Rivals attack as it starts and as it ends, per defending move and its end, per
//!                                lapping car let through and per mistake (#577)
//!             [--stand-in [--stand-in-skill S]]   Rivals only (#577 phase 7, `motor_sim::standin`): the last slot is a
//!                                stand-in for a strong player: the human's slot under autopilot, the player's car with its
//!                                grip raised S levels (default `STAND_IN_SKILL`), its speeds practised alone on that car
//!                                first; --stats then tells its places by 20 s, after lap 1 and at the flag, the lap it
//!                                first led (and how often late: in the last 40 % of the laps), its best lap, and its own
//!                                race: attacks started / completed / given up by reason, spins, seconds off the road,
//!                                its gap to the winner
//!             [--tune NAME=V,NAME=V]   tunables for this run (`motor_tune`, the names of the Constants page), e.g.
//!                                `--tune HOLD_RATE=4,ATTACK_PUSH=0.08`; also with --batch
//!             [--lane-step T,LANE]   diagnosis (#577): from T seconds on slot 0 (Rivals) steers to LANE metres off the line
//!                                whatever its racecraft plans; its offset is printed every 0.1 s for 5 s (use `--cars N`: one car)
//!             [--batch [--jobs N] [--field N] [--repeat N] [--rotate] [--by-driver] [--tracks 4,7]]   every track 1..8 x every car of --cars (default 1..8)
//!                                as a table of those statistics plus the seconds off the road, the winner's time, the field's
//!                                mean finish and the last finisher's gap; one race per cell with a field of N (default 8) of
//!                                that one car, N jobs at a time. `--rotate`: race k gets the League profiles from k x N on in
//!                                file order (round the 26) instead of the first N every time; `--by-driver`: a table per
//!                                driver after the races (place, finish against the race's mean, attacks, defence) (#577);
//!                                `--repeat N`: N races per track and car (phase 7); `--mix A,B,..`: the AI slots take
//!                                these cars in grid order (round the list) instead of the cell's car, the stand-in keeps
//!                                the cell's (phase 7: `--mix 6,10,1,1,10,1,6` is the playtest's field)
//!             [--practice [--track N] [--cars ...] [--practice-laps L] [--jobs N] [--out DIR]]   practise the tracks (all
//!                                eight, or --track) with every car the install has (or --cars) and write the Rivals
//!                                practice tables to DIR (default assets/ai/practice; #577 phase 5, `motor_sim::practice`):
//!                                the lowest any car found, then every car's own (#583). The game embeds them: build again
//!             [--flights [--track N] [--cars ...] [--jobs N] [--out DIR]]   where the cars fly (#582, `motor_sim::flights`):
//!                                every car drives held laps with the embedded tables and the places where they are in
//!                                the air are written to DIR (default assets/ai/flights); the racing line runs straight
//!                                over them. The game embeds them: build again, then practise again (--practice,
//!                                --practice-routes), and learn the flights again until they stay
//!             [--table FILE]     drive with the practice table FILE instead of the embedded one (each car its own section);
//!                                with --batch every race on the table's line (its track) drives it (#586)
//!             [--route-from FILE.MDE [--names a,b] [--slot S] [--over M] [--min-excess M] [--min-laps N] [--min-kmh V]
//!                                [--through-props] [--out DIR]]   the places where the recorder of a demo leaves ai.dat's
//!                                road on two laps or more, written as the track's alternative routes to DIR (default
//!                                assets/ai/routes; #577 phase 6, `motor_sim::routes`). A route through a heavy object of
//!                                the scene is left out unless --through-props
//!             [--practice-routes [--track N] [--cars ...] [--practice-laps L] [--jobs N] [--routes DIR] [--out DIR]]
//!                                practise the routes of DIR and time each against the main line; writes
//!                                trackN-routes.txt to --out (default assets/ai/practice): the shared table, then every
//!                                car's own on its own main table (#588). The game embeds them: build again
//!             [--routes-file FILE [--routes-table FILE]]   race with the routes (and their practice tables) of these files
//!             [--force-route K]  diagnosis: every car takes route K (as listed at the start; 0 = none) every lap
//!             [--route-line K]   with --line: route K's line in place of the main line
//!             [--contacts]       diagnosis: the nearest pair of cars whenever cars touch, at most twice a second
//!             [--props-near X,Z,R] [--materials]   diagnosis: the scene objects within R metres of a point (the racing
//!                                line keeps clear of the rigid bodies), the track's surfaces
//!             [--line [STEP]]    the line the cars follow against ai.dat's (#577 phase 5: under Rivals the racing line):
//!                                tightest radius, nodes in bends, length; with STEP every STEP-th node of both, the
//!                                line's slope and the ground's height under it (phase 8: the flights the drivers foresee);
//!                                #582: the flights the line was solved with, how far it turns over each, `fly` on their nodes
//!             [--catchup on|off] the AI rubber band (default on; off as the game's Catch-up off)
//!             [--rules normal|elimination] [--cheat gulliver,greatscott]   (`--batch` takes greatscott)
//!             [--name DRIVER --team TEAM]   the original's profile-name cheat (08 §8.14); only reported until its effect is built
//!             [--trace-slot S --trace-from T --trace-to T --trace-every T]   slot S every T s: speed, wheels down, the AI's
//!                                line (node, lane, offset, pedal, steering terms, alignment), then the car's own motion:
//!                                yaw rate (rad/s), the angle of its velocity to its nose (degrees: a body turned in the
//!                                air, a slide), the slide flag, a hull contact; under Rivals a second line with the plan
//!             [--gaps-every T]   live gap table (#299) every T s, and the check against the checkpoint splits
//!             [--sheet]          the race sheet (#94): per car lap, sector and position-by-lap data, and its consistency check
//!             [--dt S]           the frame length (default 1/60 s)
//!             [--tick HZ]        step the physics on the fixed tick of HZ per second (#374) instead of once per frame
//!             [--test-poles SETBACK[,SPACING]]   REMASTER (#674): static posts (`Race::set_solids`) SETBACK m outside both
//!                                edges of ai.dat's road every SPACING m (default 30), like a planted lamp row; the result
//!                                tells each car's solid hits

use motor_sim::race::fmt_ms;
use motor_sim::session::{GULLIVER_FEEL, GULLIVER_SCALE};
use motor_sim::sheet::RaceSheet;
use motor_sim::{AiRow, AiStyle, Difficulty, Input, Race, Rules, Weather};
use std::sync::atomic::{AtomicUsize, Ordering};

/// REMASTER (#674, `--test-poles`): an 8 m post `setback` m outside each edge of ai.dat's road every `spacing` m of the
/// line, standing on the ground under it (the highest surface within 300 m up or down).
fn test_poles(race: &Race, setback: f32, spacing: f32) -> Vec<motor_sim::solids::Solid> {
    let nodes = &race.ai_line.nodes;
    let mut out = Vec::new();
    let mut next = 0.0f32;
    let mut along = 0.0f32;
    for (i, n) in nodes.iter().enumerate() {
        let m = &nodes[(i + 1) % nodes.len()];
        let (a, b) = (glam::Vec3::new(n.x, 0.0, n.z), glam::Vec3::new(m.x, 0.0, m.z));
        let len = (b - a).length();
        let Some(dir) = (b - a).try_normalize() else { continue };
        let right = glam::Vec3::new(dir.z, 0.0, -dir.x);
        while next <= along + len {
            let f = (next - along) / len;
            let p = a + (b - a) * f;
            let (wl, wr) = (n.w_left + (m.w_left - n.w_left) * f, n.w_right + (m.w_right - n.w_right) * f);
            for q in [p - right * (wl + setback), p + right * (wr + setback)] {
                let ground = race.world.raycast(q + glam::Vec3::Y * 300.0, q - glam::Vec3::Y * 300.0);
                if let Some(h) = ground {
                    out.push(motor_sim::solids::Solid::Pole { foot: h.point, height: 8.0, radius: 0.12 });
                }
            }
            next += spacing.max(1.0);
        }
        along += len;
    }
    out
}

fn arg<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// What a race did, for `--stats` and `--batch` (#577): how the AI cars drove, not how fast.
#[derive(Debug, Default, Clone, PartialEq)]
struct Stats {
    cars: usize,
    finishers: usize,
    /// pairs of cars that changed places and kept the new order for `SETTLE_S`: two cars side by side that trade the
    /// lead every frame count once, not every time
    swaps: u32,
    /// the same, counted only after `START_S` of racing
    late_swaps: u32,
    /// #604: every frame a pair's order flips, settled or not (cars nose to tail swapping back and forth count each time)
    flips: u32,
    /// #604: frames of racing cars above `STALL_KMH`, and of those the frames whose race distance did not move
    moving_frames: u32,
    stall_frames: u32,
    /// #604: each car's live gap to the car ahead, the sum of |second difference| (ms) over `jitter_n` frames
    jitter_ms: f64,
    jitter_n: u32,
    /// RIVALS: attacks started, completed and given up, over all cars (`racecraft::Tally`)
    attacks: u32,
    passes: u32,
    aborts: u32,
    /// the attacks given up by reason (`racecraft::GaveUp::ALL`)
    why: [u32; motor_sim::racecraft::REASONS],
    /// RIVALS: defending moves made, of those the threat still behind at the corner's exit, lapping cars let through
    defends: u32,
    held: u32,
    yields: u32,
    /// RIVALS (phase 7): attacks that were switchbacks
    switchbacks: u32,
    /// RIVALS (phase 6): alternative routes taken, over all cars (`GameAi::routes_taken`)
    routes: u32,
    /// RIVALS: mistakes made, by kind (`racecraft::Slip::ALL`)
    slips: [u32; motor_sim::racecraft::SLIPS],
    /// car-to-car contacts (`Race::car_contacts`)
    contacts: u32,
    /// the same in the first `START_S` of racing
    early_contacts: u32,
    /// the field's spread `SPREAD_S` after GO: the leader's metres driven minus the last car's
    spread: f32,
    /// #613: seconds a car had another beside it (overlapping along the road, a car's width or more to the side) in the
    /// first `START_S`, all cars added up: a field in single file has none
    abreast_s: f32,
    /// #613: how the cars leave the grid, all cars added up: each one's largest move sideways against the line in the
    /// first `SWERVE_S` after GO (m), and its largest steering (share of full lock) in the first `LOCK_S`
    swerve: f32,
    lock: f32,
    /// `--stand-in`: the places the stand-in made from its grid slot by `STAND_IN_S` after GO
    stand_in_gain: i32,
    /// `--stand-in` (phase 7): its place at the end of lap 1 (0 = leading), the lap it first led (for `SETTLE_S`), its
    /// finishing place and its best lap (ms)
    stand_in_lap1: Option<usize>,
    stand_in_led: Option<u32>,
    stand_in_place: Option<usize>,
    stand_in_best: Option<u32>,
    /// the race's laps
    laps: u32,
    /// laps the field was down on the winner when it finished (the sum over the other cars)
    laps_down: u32,
    /// bots the test bench put back on the track after 4 s of standing still (`--batch`: or 6 s of facing the wrong way, or
    /// 8 s without getting anywhere along the line)
    rescues: u32,
    /// times a car came to point more than 60 degrees off the track's direction (a spin, a car knocked round)
    spins: u32,
    /// seconds a car spent with its side more than `OFF_ROAD_M` past the road edge, all cars added up (#579)
    off_road_s: f32,
    /// #744 phase 3: seconds a car raced with a wheel in `WATER_S_DEPTH` of water or more / a tyre floating past half,
    /// all cars added up
    water_s: f32,
    float_s: f32,
    winner_ms: Option<u32>,
    /// the finishers' mean race time (ms): the field's pace, not just the winner's
    mean_ms: Option<f64>,
    /// the last finisher's time minus the winner's (ms)
    finish_spread_ms: Option<u32>,
    /// per slot, for `--by-driver`
    slots: Vec<SlotStat>,
}

impl Stats {
    /// #604: share of the moving frames whose race distance stood still (%)
    fn stall_pct(&self) -> f32 {
        self.stall_frames as f32 * 100.0 / self.moving_frames.max(1) as f32
    }

    /// #604: mean |second difference| of the live gaps (ms per frame)
    fn jitter(&self) -> f64 {
        self.jitter_ms / f64::from(self.jitter_n.max(1))
    }
}

/// One car of a race, for `--by-driver` (#577).
#[derive(Debug, Default, Clone, PartialEq)]
struct SlotStat {
    nick: String,
    /// the profile's aggression (either spelling of the key) and eagerness
    aggression: f32,
    eagerness: f32,
    /// 0 = winner
    place: usize,
    finish_ms: Option<u32>,
    off_road_s: f32,
    /// phase 7: its spins (as `Stats::spins`)
    spins: u32,
    tally: motor_sim::racecraft::Tally,
    /// the `--stand-in` car (left out of the table)
    stand_in: bool,
}

/// How long a pair's new order has to hold to count as a position change (s).
const SETTLE_S: f32 = 1.0;
/// The start scramble: position changes are also counted without the first seconds of the race.
const START_S: f64 = 15.0;
/// When the field's spread is taken (s after GO): how much a start strings the field out.
const SPREAD_S: f64 = 8.0;
/// #613: how long after GO a car's move off its grid place is watched, and its steering (s).
const SWERVE_S: f64 = 2.0;
const LOCK_S: f64 = 1.0;
/// When the stand-in's places are counted (s after GO).
const STAND_IN_S: f64 = 20.0;
/// A car counts as off the road with its side this far past the edge (m): about two wheels on the verge.
const OFF_ROAD_M: f32 = 1.0;
/// #744 phase 3: the depth from which `--batch` counts a car as in the water (m)
const WATER_S_DEPTH: f32 = 0.003;
/// #604: a car above this speed (km/h) whose race distance does not move in a frame is a stall of the progress tracking.
const STALL_KMH: f32 = 36.0;

/// One pair of cars (a < b): who was ahead when the order last settled, and a different order seen since, with how long.
#[derive(Clone, Copy, Default)]
struct Pair {
    /// the order last frame, settled or not (#604 `flips`)
    raw: Option<bool>,
    a_ahead: Option<bool>,
    seen: bool,
    held: f32,
}

/// Tracks a race frame by frame for `Stats`.
struct Tracker {
    stats: Stats,
    pairs: Vec<Pair>,
    flagged: bool,
    /// per car: it points across or against the track
    spun: Vec<bool>,
    /// per car: seconds off the road
    off_road: Vec<f32>,
    /// per car: its spins (phase 7: the stand-in's own)
    spins: Vec<u32>,
    /// #592 (`MOTOR_SPIN_LOG`): per car the last mode other than Cruise and the race clock (s) it was last in it
    last_move: Vec<(&'static str, f32)>,
    /// #744 phase 4 (`MOTOR_SPIN_LOG`): per car, its most floating moment in water (`WATER_S_DEPTH`) of the last 2 s: the
    /// race second, the deepest wheel (m), the largest float, the brake pedal and the AI's steering then
    last_water: Vec<[f32; 5]>,
    /// the stand-in's slot (`--stand-in`)
    stand_in: Option<usize>,
    /// the early contacts, the spread and the stand-in's places are taken
    early_done: bool,
    spread_done: bool,
    stand_in_done: bool,
    /// seconds the stand-in has led without a break
    lead_held: f32,
    /// #613: per car its offset at GO, its largest move from it and its largest steering so far (`Stats::swerve`, `lock`)
    grid_off: Vec<Option<f32>>,
    moved: Vec<f32>,
    locked: Vec<f32>,
    swerve_done: bool,
    /// #604: per car its race distance last frame, and the car ahead with the last two gaps to it (ms)
    last_m: Vec<Option<f32>>,
    gaps: Vec<Option<(usize, f32, Option<f32>)>>,
}

impl Tracker {
    fn new(n: usize, stand_in: Option<usize>) -> Tracker {
        Tracker { stats: Stats { cars: n, ..Stats::default() }, pairs: vec![Pair::default(); n * n], flagged: false, spun: vec![false; n], off_road: vec![0.0; n], spins: vec![0; n], last_move: vec![("-", f32::MIN); n], last_water: vec![[f32::MIN, 0.0, 0.0, 0.0, 0.0]; n], stand_in, early_done: false, spread_done: false, stand_in_done: false, lead_held: 0.0, grid_off: vec![None; n], moved: vec![0.0; n], locked: vec![0.0; n], swerve_done: false, last_m: vec![None; n], gaps: vec![None; n] }
    }

    /// Call after every `Race::step` of `dt` seconds.
    fn frame(&mut self, race: &Race, dt: f32) {
        let n = race.racers.len();
        // position changes: pairs of cars whose order flipped and stayed (the grid, before GO, is not a race)
        if race.started() {
            let order = race.standings();
            let mut place = vec![0usize; n];
            for (p, &c) in order.iter().enumerate() {
                place[c] = p;
            }
            for a in 0..n {
                for b in a + 1..n {
                    let (pair, now) = (&mut self.pairs[a * n + b], place[a] < place[b]);
                    if pair.raw.is_some_and(|r| r != now) {
                        self.stats.flips += 1;
                    }
                    pair.raw = Some(now);
                    match pair.a_ahead {
                        None => pair.a_ahead = Some(now),
                        Some(was) if was == now => pair.held = 0.0,
                        Some(_) => {
                            pair.held = if pair.seen == now && pair.held > 0.0 { pair.held + dt } else { dt };
                            pair.seen = now;
                            if pair.held >= SETTLE_S {
                                (pair.a_ahead, pair.held) = (Some(now), 0.0);
                                self.stats.swaps += 1;
                                self.stats.late_swaps += u32::from(race.clock_ms >= START_S * 1000.0);
                            }
                        }
                    }
                }
            }
        }
        // #604: how smoothly the race sees the cars: a moving car whose distance stands still, the live gaps' jitter
        if race.started() {
            let order = race.standings();
            for (p, &c) in order.iter().enumerate() {
                let r = &race.racers[c];
                let m = r.progress.distance(&race.line).filter(|_| !r.progress.done());
                if let (Some(m), Some(last)) = (m, self.last_m[c]) {
                    if r.car.kmh() > STALL_KMH {
                        self.stats.moving_frames += 1;
                        self.stats.stall_frames += u32::from(m == last);
                    }
                }
                self.last_m[c] = m;
                let gap = (p > 0 && !r.progress.done()).then(|| race.live_gap(order[p - 1], c)).flatten();
                self.gaps[c] = match (gap, self.gaps[c]) {
                    (Some(motor_sim::race::Gap::Time(g)), Some((ahead, g1, g2))) if ahead == order[p - 1] => {
                        let g = g as f32;
                        if let Some(g2) = g2 {
                            self.stats.jitter_ms += f64::from((g - 2.0 * g1 + g2).abs());
                            self.stats.jitter_n += 1;
                        }
                        Some((ahead, g, Some(g1)))
                    }
                    (Some(motor_sim::race::Gap::Time(g)), _) => Some((order[p - 1], g as f32, None)),
                    _ => None,
                };
            }
        }
        // the start: the contacts of its first seconds, how far the field is strung out, the places a player made
        if race.started() {
            let t = race.clock_ms;
            if !self.early_done && t >= START_S * 1000.0 {
                (self.early_done, self.stats.early_contacts) = (true, race.car_contacts);
            }
            if t < START_S * 1000.0 {
                let tr: Vec<_> = race.racers.iter().map(|r| (r.ai.traffic(), r.progress.distance(&race.line))).collect();
                for (i, (a, da)) in tr.iter().enumerate() {
                    let beside = tr.iter().enumerate().any(|(j, (b, db))| {
                        j != i && a.route == b.route && da.zip(*db).is_some_and(|(x, y)| (x - y).abs() < (a.length + b.length) * 0.5) && (a.offset - b.offset).abs() >= (a.width + b.width) * 0.5
                    });
                    if beside {
                        self.stats.abreast_s += dt;
                    }
                }
            }
            // #613: the move off the grid place and the steering just after GO
            if !self.swerve_done {
                for (i, r) in race.racers.iter().enumerate() {
                    // (the offset is 0 until the car's first AI tick)
                    let tr = r.ai.traffic();
                    if self.grid_off[i].is_none() && tr.offset == 0.0 && tr.speed.abs() < 0.01 {
                        continue;
                    }
                    let off = tr.offset;
                    let grid = *self.grid_off[i].get_or_insert(off);
                    self.moved[i] = self.moved[i].max((off - grid).abs());
                    if t < LOCK_S * 1000.0 {
                        self.locked[i] = self.locked[i].max(r.ai.raw_steer.abs().min(1.0));
                    }
                }
                if t >= SWERVE_S * 1000.0 {
                    self.swerve_done = true;
                    (self.stats.swerve, self.stats.lock) = (self.moved.iter().sum(), self.locked.iter().sum());
                }
            }
            if !self.spread_done && t >= SPREAD_S * 1000.0 {
                let d: Vec<f32> = race.racers.iter().filter_map(|r| r.progress.distance(&race.line)).collect();
                let (lo, hi) = d.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &m| (lo.min(m), hi.max(m)));
                (self.spread_done, self.stats.spread) = (true, if d.is_empty() { 0.0 } else { hi - lo });
            }
            if let Some(slot) = self.stand_in.filter(|_| !self.stand_in_done && t >= STAND_IN_S * 1000.0) {
                let place = race.standings().iter().position(|&c| c == slot).unwrap_or(slot);
                (self.stand_in_done, self.stats.stand_in_gain) = (true, slot as i32 - place as i32);
            }
            // phase 7: its place at the end of lap 1, and the lap it first leads (for `SETTLE_S`)
            if let Some(slot) = self.stand_in {
                let place = race.standings().iter().position(|&c| c == slot).unwrap_or(slot);
                let p = &race.racers[slot].progress;
                if self.stats.stand_in_lap1.is_none() && (p.lap >= 2 || p.finished_ms.is_some()) {
                    self.stats.stand_in_lap1 = Some(place);
                }
                if self.stats.stand_in_led.is_none() {
                    self.lead_held = if place == 0 { self.lead_held + dt } else { 0.0 };
                    if self.lead_held >= SETTLE_S {
                        self.stats.stand_in_led = Some(p.lap.min(p.laps.max(1)));
                    }
                }
            }
        }
        // spins: a car that turns more than 60 degrees off the track's direction while racing (counted once until it
        // points along the track again)
        for (i, r) in race.racers.iter().enumerate() {
            let mode = r.ai.racecraft().mode.name();
            if mode != "Cruise" {
                self.last_move[i] = (mode, (race.clock_ms / 1000.0) as f32);
            }
            let (deep, float) = (r.car.wheel_water.iter().copied().fold(0.0, f32::max), r.car.wheel_float.iter().copied().fold(0.0, f32::max));
            // (the most floating moment of the last 2 s: a car that spins has slowed down out of its float by then)
            let now = (race.clock_ms / 1000.0) as f32;
            if (deep >= WATER_S_DEPTH || float > 0.1) && (now - self.last_water[i][0] > 2.0 || float >= self.last_water[i][2]) {
                self.last_water[i] = [now, deep, float, r.ai.terms.pedal.min(0.0).abs(), r.ai.raw_steer];
            }
            let off = race.started() && !r.progress.done() && r.ai.traffic().align < 0.5;
            if off && !self.spun[i] {
                if std::env::var_os("MOTOR_SPIN_LOG").is_some() {
                    let tr = r.ai.traffic();
                    eprintln!("spin track {} slot {i} node {} route {} off {:+.1} {:.0} km/h {} t {:.1} taken {} car {:02} lap {} was {} {:.1} s ago", race.track, tr.node, tr.route, tr.offset, tr.speed * 3.6, r.ai.racecraft().mode.name(), race.clock_ms / 1000.0, r.ai.routes_taken(), r.car_id, r.progress.lap, self.last_move[i].0, ((race.clock_ms / 1000.0) as f32 - self.last_move[i].1).min(999.0));
                    let w = self.last_water[i];
                    eprintln!("  water {:.1} mm float {:.2} brake {:.2} steer {:+.2} {:.1} s ago", w[1] * 1000.0, w[2], w[3], w[4], ((race.clock_ms / 1000.0) as f32 - w[0]).min(999.0));
                }
                self.stats.spins += 1;
                self.spins[i] += 1;
            }
            self.spun[i] = off || (self.spun[i] && r.ai.traffic().align < 0.9);
            if race.started() && !r.progress.done() && r.ai.off_road() > OFF_ROAD_M {
                self.off_road[i] += dt;
            }
            if race.started() && !r.progress.done() {
                if r.car.wheel_water.iter().any(|&d| d >= WATER_S_DEPTH) {
                    self.stats.water_s += dt;
                }
                if r.car.wheel_float.iter().any(|&f| f > 0.5) {
                    self.stats.float_s += dt;
                }
            }
        }
        // the flag: the first car home; every other car's laps behind it count
        if !self.flagged {
            if let Some(w) = race.racers.iter().position(|r| r.progress.finished_ms.is_some()) {
                self.flagged = true;
                let lap = race.racers[w].progress.lap;
                self.stats.laps_down = race.racers.iter().enumerate().filter(|&(i, _)| i != w).map(|(_, r)| lap.saturating_sub(r.progress.lap)).sum();
            }
        }
    }

    fn finish(mut self, race: &Race) -> Stats {
        self.stats.finishers = race.racers.iter().filter(|r| r.progress.finished_ms.is_some()).count();
        self.stats.contacts = race.car_contacts;
        if !self.early_done {
            self.stats.early_contacts = race.car_contacts;
        }
        self.stats.routes = race.racers.iter().map(|r| r.ai.routes_taken()).sum();
        for t in race.racers.iter().map(|r| r.ai.racecraft().tally) {
            (self.stats.attacks, self.stats.passes, self.stats.aborts) = (self.stats.attacks + t.attacks, self.stats.passes + t.passes, self.stats.aborts + t.aborts);
            (self.stats.defends, self.stats.held, self.stats.yields, self.stats.switchbacks) = (self.stats.defends + t.defends, self.stats.held + t.held, self.stats.yields + t.yields, self.stats.switchbacks + t.switchbacks);
            for (sum, n) in self.stats.why.iter_mut().zip(t.why) {
                *sum += n;
            }
            for (sum, n) in self.stats.slips.iter_mut().zip(t.slips) {
                *sum += n;
            }
        }
        let times: Vec<u32> = race.racers.iter().filter_map(|r| r.progress.finished_ms).collect();
        self.stats.winner_ms = times.iter().copied().min();
        self.stats.mean_ms = (!times.is_empty()).then(|| times.iter().map(|&t| f64::from(t)).sum::<f64>() / times.len() as f64);
        self.stats.finish_spread_ms = times.iter().copied().max().zip(self.stats.winner_ms).map(|(hi, lo)| hi - lo);
        self.stats.off_road_s = self.off_road.iter().sum();
        let order = race.standings();
        self.stats.laps = race.racers.first().map_or(0, |r| r.progress.laps);
        if let Some(slot) = self.stand_in {
            self.stats.stand_in_place = order.iter().position(|&c| c == slot);
            self.stats.stand_in_best = race.racers[slot].progress.best_lap_ms;
        }
        self.stats.slots = race
            .racers
            .iter()
            .enumerate()
            .map(|(i, r)| SlotStat {
                nick: r.driver.nick.clone(),
                aggression: r.driver.aggression_raw.unwrap_or(r.driver.temper.aggression),
                eagerness: r.driver.temper.eagerness,
                place: order.iter().position(|&c| c == i).unwrap_or(i),
                finish_ms: r.progress.finished_ms,
                off_road_s: self.off_road[i],
                spins: self.spins[i],
                tally: r.ai.racecraft().tally,
                stand_in: self.stand_in == Some(i),
            })
            .collect();
        self.stats
    }
}

/// An unknown word is Medium, as before `Difficulty::parse` (#818).
fn parse_difficulty(s: &str) -> Difficulty {
    Difficulty::parse(s).unwrap_or(Difficulty::Medium)
}

/// One quiet race to the end (or 20 minutes): the cars on the grid, bots that stand still for 4 s respawned like in the
/// noisy run.
fn run_quiet(race: &mut Race, dt: f32, stand_in: Option<usize>) -> Stats {
    let n = race.racers.len();
    let mut tracker = Tracker::new(n, stand_in);
    let mut stuck = vec![0.0f32; n];
    let mut wrong = vec![0.0f32; n];
    // per car: the furthest lap distance and for how long it has not come 10 m further (`lost_timer`, #593)
    let mut still: Vec<(f32, f32)> = vec![(f32::NAN, 0.0); n];
    // the respawns the cars have had: one the game made (#593: the stuck reset, the Rivals "gets nowhere" reset, a flip) counts
    let mut seen: Vec<u32> = race.racers.iter().map(|r| r.respawns).collect();
    // under Rivals the game's own rule puts a lost car back, so the batch measures what a player gets
    let own_lost_rule = race.ai_style() != AiStyle::Rivals;
    let mut t = 0.0f32;
    while !race.all_finished() && t < 60.0 * 20.0 {
        race.step(dt, Input::default());
        t += dt;
        tracker.frame(race, dt);
        for i in 0..n {
            let r = &race.racers[i];
            tracker.stats.rescues += r.respawns - seen[i];
            seen[i] = r.respawns;
            stuck[i] = if race.started() && r.telemetry.kmh.abs() < 5.0 && !r.progress.done() { stuck[i] + dt } else { 0.0 };
            // a bot that gets nowhere for 8 s is put back as well: one that left the road and twitches between forwards
            // and reverse never stands still for 4 s, and a race waiting for it counts the finished cars' bumps for minutes.
            // Forward progress counts, not a move either way: a car that backs up and drives at a wall again moves 7 nodes
            // each time (#593, the way `practice` does it)
            if own_lost_rule {
                match r.progress.distance(&race.line).filter(|_| race.started() && !r.progress.done()) {
                    Some(m) => still[i] = motor_sim::session::lost_timer(still[i], m, dt),
                    None => still[i] = (f32::NAN, 0.0),
                }
                if still[i].1 > 8.0 {
                    stuck[i] = 5.0;
                    still[i] = (f32::NAN, 0.0);
                }
            }
            // a bot that faces the wrong way for 6 s (the original's turn-round fails along a wall) is put back too: in
            // the game the stuck-car reset does it, and one such car would decide a whole batch's contact count
            wrong[i] = if race.started() && r.ai.traffic().align < 0.0 && !r.progress.done() { wrong[i] + dt } else { 0.0 };
            if stuck[i] > 4.0 || wrong[i] > 6.0 {
                race.respawn(i);
                tracker.stats.rescues += 1;
                seen[i] = race.racers[i].respawns;
                (stuck[i], wrong[i]) = (0.0, 0.0);
            }
        }
    }
    tracker.finish(race)
}

/// What a `--batch` runs (#577).
struct Batch<'a> {
    root: &'a std::path::Path,
    cars: &'a [u32],
    /// `--tracks 4,7`: only these tracks (default all eight)
    tracks: &'a [u32],
    difficulty: Difficulty,
    style: AiStyle,
    /// `--weather` (#201)
    weather: Weather,
    /// `--no-shelter` (#736): false = wet under cover too
    shelter: bool,
    /// `--no-water` (#744 phase 3): false = the puddles do nothing to the cars
    water: bool,
    /// `--cheat greatscott` (#712): every car hovers
    hover: bool,
    laps: u32,
    dt: f32,
    tick: f32,
    /// races at a time
    jobs: usize,
    /// cars per race (all of the cell's one model, unless `mix`)
    field: usize,
    /// `--mix A,B,..` (phase 7): the AI slots take these cars in grid order (round the list); the stand-in's slot keeps
    /// the cell's car. Empty: every slot the cell's car
    mix: &'a [u32],
    /// races per cell (`--repeat`), each with the next drivers when `rotate`
    repeat: usize,
    /// the last slot is the stand-in at this skill (`--stand-in`)
    stand_in: Option<f32>,
    /// the AI rubber band (AI vector [10]); off as in the game's Catch-up off
    catchup: bool,
    /// race k gets the League profiles k x field .. in file order, round the 26, instead of the first `field` every time
    rotate: bool,
    /// a table per driver after the races
    by_driver: bool,
    /// `--table FILE` (#586): the practice table every race drives instead of the embedded one (one track: a table is
    /// keyed to its line, a race on another track keeps its own)
    table: Option<&'a str>,
}

/// The reasons attacks were given up, most frequent first, each count divided by `per`.
fn why_line(why: &[u32; motor_sim::racecraft::REASONS], per: f32) -> String {
    let mut v: Vec<(u32, &str)> = why.iter().zip(motor_sim::racecraft::GaveUp::ALL).filter(|(n, _)| **n > 0).map(|(n, g)| (*n, g.name())).collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.0));
    v.iter().map(|(n, name)| format!("{name} {:.1}", *n as f32 / per)).collect::<Vec<_>>().join(", ")
}

/// The mistakes by kind, each count divided by `per`.
fn slips_line(slips: &[u32; motor_sim::racecraft::SLIPS], per: f32) -> String {
    let total: u32 = slips.iter().sum();
    let kinds: Vec<String> = slips.iter().zip(motor_sim::racecraft::Slip::ALL).map(|(n, k)| format!("{} {:.1}", k.name(), *n as f32 / per)).collect();
    format!("{:.1} ({})", total as f32 / per, kinds.join(", "))
}

/// `--stand-in` (#577 phase 7): the grip levels the stand-in gets above its car's (`motor_sim::standin`). The aim was a
/// lone stand-in Titan lapping Atlantika (Hard) in the 43.3 s of the playtest's player (`Demos/ai-test.MDE`); grip does
/// not get it there [O, practised alone, with phase 8's steering law: 46.56 s at 0, 46.05 at 2, 45.43 at 4, 45.16 at 6,
/// 45.10 at 8, 45.28 at 10, all clean; before it 47.40 at 0 and 46.55 at 6]. At `ae6610a` (2026-11-21, own tables per
/// car, the line over the flights): 45.58 / 45.33 / 44.75 / 44.35 / 44.10 / 44.16 s at 0 / 2 / 4 / 6 / 8 / 10, all clean,
/// quicker than the player's own recorded best laps on 6 of the 8 tracks. 8 = where the curve flattens.
const STAND_IN_SKILL: f32 = 8.0;
/// The learning laps of the stand-in's own practice.
const STAND_IN_LAPS: u32 = 70;

/// The stand-in's own table (one speed per node), its slip angles there (#592, `practice::Practised::slip`) and the
/// quickest held lap of its practice (ms).
type StandInTable = (Vec<f32>, Vec<f32>, Option<u32>);

/// `--stand-in`: the stand-in's own table on `track` in car `car` at `skill` (practised alone on its car).
fn stand_in_table(root: &std::path::Path, track: u32, car: u32, skill: f32) -> Result<StandInTable, String> {
    let done = motor_sim::practice::practise_track(root, track, &[(car, Some(skill))], STAND_IN_LAPS, 1, &|_| {})?;
    if !done.clean {
        eprintln!("note: the stand-in's practice on track {track} in car{car:02} did not come clean");
    }
    Ok((done.caps, done.slip, done.best_ms))
}

/// `--stand-in`: the last slot (the player's, loaded with `player`) becomes the stand-in at `skill` with its own table.
fn seat_stand_in(race: &mut Race, skill: f32, caps: &[f32], slip: &[f32]) -> usize {
    let slot = race.racers.len() - 1;
    motor_sim::standin::seat(race, slot, skill);
    race.racers[slot].ai.set_caps(Some(caps));
    // #592: its push held to the table where it slid, as the field's is (after `set_caps`, which forgets the slip)
    race.racers[slot].ai.set_slip(Some(slip));
    slot
}

/// One driver over a batch (`--by-driver`).
#[derive(Default)]
struct DriverSum {
    races: u32,
    aggression: f32,
    eagerness: f32,
    place: u32,
    /// the finishes' times against their race's mean (%), added up, and how many
    vs_mean: f64,
    finishes: u32,
    off_road_s: f32,
    tally: motor_sim::racecraft::Tally,
}

/// `--by-driver`: one line per driver, quickest against the field first.
fn print_by_driver(all: &[Stats]) {
    let mut by: std::collections::BTreeMap<String, DriverSum> = std::collections::BTreeMap::new();
    for st in all {
        for s in st.slots.iter().filter(|s| !s.stand_in) {
            let d = by.entry(s.nick.clone()).or_default();
            (d.races, d.aggression, d.eagerness, d.place) = (d.races + 1, s.aggression, s.eagerness, d.place + s.place as u32 + 1);
            if let (Some(t), Some(m)) = (s.finish_ms, st.mean_ms) {
                (d.vs_mean, d.finishes) = (d.vs_mean + (f64::from(t) / m - 1.0) * 100.0, d.finishes + 1);
            }
            d.off_road_s += s.off_road_s;
            let t = &mut d.tally;
            (t.attacks, t.passes, t.aborts, t.defends, t.held, t.beaten, t.yields) = (t.attacks + s.tally.attacks, t.passes + s.tally.passes, t.aborts + s.tally.aborts, t.defends + s.tally.defends, t.held + s.tally.held, t.beaten + s.tally.beaten, t.yields + s.tally.yields);
            for (sum, n) in t.slips.iter_mut().zip(s.tally.slips) {
                *sum += n;
            }
        }
    }
    let mut rows: Vec<(&String, &DriverSum)> = by.iter().collect();
    rows.sort_by(|a, b| (a.1.vs_mean / f64::from(a.1.finishes.max(1))).total_cmp(&(b.1.vs_mean / f64::from(b.1.finishes.max(1)))));
    println!("\nBY DRIVER (per race; time = the finish against the race's mean finish)");
    println!("driver         races aggr  eager  place   time   offroad attacks passed defends held mistakes (lift/wide/slow)");
    for (nick, d) in rows {
        let per = |v: u32| v as f32 / d.races.max(1) as f32;
        let sl = d.tally.slips;
        println!("{nick:<14} {:>5} {:>5.2} {:>6.2} {:>6.2} {:>+6.2}% {:>7.1} {:>7.2} {:>6.2} {:>7.2} {:>4.2} {:>5.2} ({:.2}/{:.2}/{:.2})", d.races, d.aggression, d.eagerness, per(d.place), d.vs_mean / f64::from(d.finishes.max(1)), d.off_road_s / d.races.max(1) as f32, per(d.tally.attacks), per(d.tally.passes), per(d.tally.defends), per(d.tally.held), per(sl.iter().sum()), per(sl[0]), per(sl[1]), per(sl[2]));
    }
}

/// `--batch` (#577): every track x car, `jobs` races at a time; the table in track, car order.
fn batch(b: &Batch) -> Result<(), String> {
    let Batch { root, cars, tracks, difficulty, style, weather, shelter, water, hover, laps, dt, tick, jobs, field, mix, repeat, stand_in: skill, catchup, rotate, by_driver, table } = *b;
    let with_stand_in = skill.is_some();
    let cells: Vec<(u32, u32)> = tracks.iter().flat_map(|&t| cars.iter().flat_map(move |&c| std::iter::repeat_n((t, c), repeat.max(1)))).collect();
    let profiles = if rotate { motor_sim::session::load_drivers(root) } else { Vec::new() };
    // phase 7: the stand-in's own tables, one per track and car, practised first (`jobs` at a time)
    let mut tables: std::collections::HashMap<(u32, u32), StandInTable> = std::collections::HashMap::new();
    if let Some(skill) = skill {
        let mut pairs: Vec<(u32, u32)> = cells.clone();
        pairs.dedup();
        for group in pairs.chunks(jobs.max(1)) {
            let got: Vec<Result<StandInTable, String>> = std::thread::scope(|sc| {
                let hs: Vec<_> = group.iter().map(|&(t, c)| sc.spawn(move || stand_in_table(root, t, c, skill))).collect();
                hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("a practice thread panicked".into()))).collect()
            });
            for (&(t, c), r) in group.iter().zip(got) {
                let r = r?;
                println!("stand-in track {t} car{c:02} skill {skill}: practised, best lap {}", r.2.map_or("-".into(), fmt_ms));
                tables.insert((t, c), r);
            }
        }
    }
    let next = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Result<Stats, String>>>> = cells.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, cells.len().max(1)) {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(&(track, car)) = cells.get(k) else { break };
                let drivers: Vec<motor_sim::Driver> = (0..field).filter_map(|i| profiles.get((k * field + i) % profiles.len().max(1)).cloned()).collect();
                let player = with_stand_in.then(|| field.saturating_sub(1));
                // phase 7: `--mix` gives the AI slots its cars in grid order; the stand-in keeps the cell's car
                let grid: Vec<u32> = (0..field).map(|i| if mix.is_empty() || player == Some(i) { car } else { mix[i % mix.len()] }).collect();
                let r = Race::load_field(root, track, &grid, player, (laps > 0).then_some(laps), AiRow::Difficulty(difficulty), rotate.then_some(&drivers[..])).map(|mut race| {
                    race.set_weather(weather);
                    race.set_shelter_grip(shelter);
                    race.set_water_drag(water);
                    race.set_hover(hover);
                    race.set_fixed_tick((tick > 0.0).then_some(tick));
                    if !catchup {
                        race.ai_vector[10] = 0.0;
                    }
                    race.set_ai_style(style);
                    if let Some(t) = table {
                        race.set_practice_table(t);
                    }
                    let slot = skill.zip(tables.get(&(track, car))).map(|(skill, t)| seat_stand_in(&mut race, skill, &t.0, &t.1));
                    run_quiet(&mut race, dt, slot)
                });
                *results[k].lock().unwrap() = Some(r);
            });
        }
    });
    println!("BATCH {} AI{}{}, {difficulty:?}, {field} x {} per race, laps {}, catch-up {}{}", style.label(), skill.map_or(String::new(), |k| format!(" with the stand-in (skill {k}) in the last slot")), if weather.wet() { format!(", {}{}", weather.label().to_lowercase(), if shelter { "" } else { " (wet under cover too)" }) } else { String::new() }, if mix.is_empty() { "one car".to_string() } else { format!("the cars {} round the AI slots", mix.iter().map(u32::to_string).collect::<Vec<_>>().join(",")) }, if laps > 0 { laps.to_string() } else { "of the track".into() }, if catchup { "on" } else { "off" }, if rotate { ", the drivers rotated round the profiles" } else { "" });
    println!("track car  finish  changes  late contacts early spread lapsdown rescues spins offroad attacks passed givenup defends held yields routes standin  winner     field   gap");
    let (mut sum, mut done_cells, mut all, mut winner_ms, mut mean_ms, mut gap_ms) = (Stats::default(), 0, 0, 0u64, 0f64, 0u64);
    let mut races = Vec::new();
    for (&(track, car), r) in cells.iter().zip(&results) {
        let st = r.lock().unwrap().take().ok_or("a race did not run")??;
        println!("{track:>5} {car:>3}  {:>2}/{:<2} {:>9} {:>5} {:>8} {:>5} {:>6.0} {:>8} {:>7} {:>5} {:>7.1} {:>7} {:>6} {:>7} {:>7} {:>4} {:>6} {:>6} {:>7}  {}  {} {:>5.1}", st.finishers, st.cars, st.swaps, st.late_swaps, st.contacts, st.early_contacts, st.spread, st.laps_down, st.rescues, st.spins, st.off_road_s, st.attacks, st.passes, st.aborts, st.defends, st.held, st.yields, st.routes, if with_stand_in { stand_in_cell(&st) } else { "-".into() }, st.winner_ms.map_or("-".into(), fmt_ms), st.mean_ms.map_or("-".into(), |m| fmt_ms(m as u32)), st.finish_spread_ms.unwrap_or(0) as f32 / 1000.0);
        (sum.swaps, sum.late_swaps, sum.contacts, sum.laps_down, sum.rescues, sum.spins) = (sum.swaps + st.swaps, sum.late_swaps + st.late_swaps, sum.contacts + st.contacts, sum.laps_down + st.laps_down, sum.rescues + st.rescues, sum.spins + st.spins);
        (sum.water_s, sum.float_s) = (sum.water_s + st.water_s, sum.float_s + st.float_s);
        (sum.attacks, sum.passes, sum.aborts, sum.off_road_s) = (sum.attacks + st.attacks, sum.passes + st.passes, sum.aborts + st.aborts, sum.off_road_s + st.off_road_s);
        (sum.defends, sum.held, sum.yields, sum.early_contacts, sum.spread, sum.stand_in_gain) = (sum.defends + st.defends, sum.held + st.held, sum.yields + st.yields, sum.early_contacts + st.early_contacts, sum.spread + st.spread, sum.stand_in_gain + st.stand_in_gain);
        sum.abreast_s += st.abreast_s;
        (sum.flips, sum.moving_frames, sum.stall_frames, sum.jitter_ms, sum.jitter_n) = (sum.flips + st.flips, sum.moving_frames + st.moving_frames, sum.stall_frames + st.stall_frames, sum.jitter_ms + st.jitter_ms, sum.jitter_n + st.jitter_n);
        (sum.swerve, sum.lock, sum.cars) = (sum.swerve + st.swerve, sum.lock + st.lock, sum.cars + st.cars);
        sum.switchbacks += st.switchbacks;
        for (s, n) in sum.why.iter_mut().zip(st.why) {
            *s += n;
        }
        for (s, n) in sum.slips.iter_mut().zip(st.slips) {
            *s += n;
        }
        winner_ms += u64::from(st.winner_ms.unwrap_or(0));
        mean_ms += st.mean_ms.unwrap_or(0.0);
        gap_ms += u64::from(st.finish_spread_ms.unwrap_or(0));
        all += 1;
        done_cells += usize::from(st.finishers == st.cars);
        races.push(st);
    }
    let per = |v: u32| v as f32 / all.max(1) as f32;
    println!("TOTAL {done_cells}/{all} races finish with every car; per race: {:.1} position changes ({:.1} after the first {START_S:.0} s), {:.1} contacts, {:.2} spins, {:.2} laps down, {:.2} rescues, {:.1} s off the road", per(sum.swaps), per(sum.late_swaps), per(sum.contacts), per(sum.spins), per(sum.laps_down), per(sum.rescues), sum.off_road_s / all.max(1) as f32);
    println!("      progress (#604) per race: {:.1} order flips, {:.2} % of moving frames with the race distance standing still, live-gap jitter {:.2} ms per frame", per(sum.flips), sum.stall_pct(), sum.jitter());
    println!("      the start per race: {:.1} contacts in the first {START_S:.0} s, {:.1} car-seconds abreast, the field spread over {:.0} m {SPREAD_S:.0} s after GO{}", per(sum.early_contacts), sum.abreast_s / all.max(1) as f32, sum.spread / all.max(1) as f32, if with_stand_in { format!(", the stand-in made {:+.2} places by {STAND_IN_S:.0} s", sum.stand_in_gain as f32 / all.max(1) as f32) } else { String::new() });
    println!("      off the grid per car: {:.2} m sideways in the first {SWERVE_S:.0} s, {:.2} of full lock at most in the first {LOCK_S:.0} s", sum.swerve / sum.cars.max(1) as f32, sum.lock / sum.cars.max(1) as f32);
    println!("      attacks per race: {:.1} started, {:.1} completed, {:.1} given up; the winners' times add up to {}", per(sum.attacks), per(sum.passes), per(sum.aborts), fmt_ms((winner_ms / 10) as u32 * 10));
    println!("      times: the field's mean finish adds up to {}, the last finisher is {:.1} s behind the winner per race", fmt_ms((mean_ms / 10.0) as u32 * 10), gap_ms as f32 / 1000.0 / all.max(1) as f32);
    println!("      defence per race: {:.1} moves, {:.1} held; {:.1} lapping cars let through; {:.1} switchbacks", per(sum.defends), per(sum.held), per(sum.yields), per(sum.switchbacks));
    println!("      mistakes per race: {}", slips_line(&sum.slips, all.max(1) as f32));
    if weather.wet() && water {
        println!("      water per race (#744): {:.1} car-seconds with a wheel in {:.0} mm or more, {:.1} with a tyre floating past half", sum.water_s / all.max(1) as f32, WATER_S_DEPTH * 1000.0, sum.float_s / all.max(1) as f32);
    }
    if sum.aborts > 0 {
        println!("      given up because: {}", why_line(&sum.why, all.max(1) as f32));
    }
    if with_stand_in {
        println!("      {}", stand_in_summary(&races));
    }
    if by_driver {
        print_by_driver(&races);
    }
    Ok(())
}

/// `--stand-in`, one race: its place after lap 1 / the lap it first led / its finishing place ("-": never led).
fn stand_in_cell(st: &Stats) -> String {
    let place = |p: Option<usize>| p.map_or("-".into(), |p| (p + 1).to_string());
    format!("{}/{}/{}", place(st.stand_in_lap1), st.stand_in_led.map_or("-".into(), |l| l.to_string()), place(st.stand_in_place))
}

/// `--stand-in` over a batch: the means, and on which lap it first led, race by race.
fn stand_in_summary(races: &[Stats]) -> String {
    let mean = |f: &dyn Fn(&Stats) -> Option<f32>| {
        let v: Vec<f32> = races.iter().filter_map(f).collect();
        if v.is_empty() {
            "-".to_string()
        } else {
            format!("{:.1}", v.iter().sum::<f32>() / v.len() as f32)
        }
    };
    let laps = races.iter().map(|s| s.laps).max().unwrap_or(0);
    let mut led: Vec<u32> = races.iter().map(|s| s.stand_in_led.unwrap_or(laps + 1)).collect();
    led.sort_unstable();
    let count = |l: u32| led.iter().filter(|&&x| x == l).count();
    let by_lap: Vec<String> = (1..=laps).map(|l| format!("{l}: {}", count(l))).collect();
    let median = led.get(led.len() / 2).map_or("-".into(), |&l| if l > laps { "never".into() } else { l.to_string() });
    let best: Vec<u32> = races.iter().filter_map(|s| s.stand_in_best).collect();
    // phase 7: a lead is late when it comes in the last 40 % of the race's laps (lap 4 of 5, 3 of 3, 7 of 10)
    let first_led: Vec<(u32, u32)> = races.iter().filter_map(|s| s.stand_in_led.map(|l| (l, s.laps.max(1)))).collect();
    let late = first_led.iter().filter(|&&(l, n)| (l - 1) as f32 >= 0.6 * n as f32 - 1e-3).count();
    let lap1 = first_led.iter().filter(|&&(l, _)| l == 1).count();
    // its own race: attacks, spins, seconds off the road, its gap to the winner
    let own: Vec<&SlotStat> = races.iter().filter_map(|s| s.slots.iter().find(|x| x.stand_in)).collect();
    let n = own.len().max(1) as f32;
    let (mut attacks, mut passes, mut aborts, mut spins, mut off) = (0u32, 0u32, 0u32, 0u32, 0f32);
    let mut why = [0u32; motor_sim::racecraft::REASONS];
    for o in &own {
        (attacks, passes, aborts, spins, off) = (attacks + o.tally.attacks, passes + o.tally.passes, aborts + o.tally.aborts, spins + o.spins, off + o.off_road_s);
        for (w, k) in why.iter_mut().zip(o.tally.why) {
            *w += k;
        }
    }
    let gaps: Vec<f32> = races.iter().filter_map(|s| s.slots.iter().find(|x| x.stand_in).and_then(|o| o.finish_ms).zip(s.winner_ms).map(|(f, w)| (f - w) as f32 / 1000.0)).collect();
    let gap = if gaps.is_empty() { "-".to_string() } else { format!("{:.1} s", gaps.iter().sum::<f32>() / gaps.len() as f32) };
    format!(
        "the stand-in: place after lap 1 {}, finishing place {}, best lap {} (means); first led on lap {}, never {} (median: {median}); led in {} of {}, late {late}, on lap 1 {lap1}\n      \
         its own race per race: {:.1} attacks, {:.1} completed, {:.1} given up ({}), {:.2} spins, {:.1} s off the road, {gap} behind the winner",
        mean(&|s| s.stand_in_lap1.map(|p| p as f32 + 1.0)),
        mean(&|s| s.stand_in_place.map(|p| p as f32 + 1.0)),
        best.iter().min().map_or("-".into(), |&b| fmt_ms(b)),
        by_lap.join(", "),
        count(laps + 1),
        first_led.len(),
        races.len(),
        attacks as f32 / n,
        passes as f32 / n,
        aborts as f32 / n,
        why_line(&why, n),
        spins as f32 / n,
        off / n
    )
}

/// `--practice`: practise `tracks` with every car of `cars` (the ones the install has) and write each track's table
/// to `out/trackN.txt` (`motor_sim::practice`). Per track: every car learns alone for `laps` flying laps, the lowest cap
/// at each node wins and the safety margin comes off; then rounds of held laps by every car, each incident lowering the
/// stretch before it, until a round is clean.
fn practise(root: &std::path::Path, tracks: &[u32], cars: &[u32], laps: u32, jobs: usize, out: &std::path::Path) -> Result<(), String> {
    use motor_sim::practice;
    let cars: Vec<u32> = cars.iter().copied().filter(|&c| motor_data::fs::config(root, &format!("Game/car{c:02}.car")).is_ok()).collect();
    if cars.is_empty() {
        return Err("--practice: no car of --cars is in this install".into());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let seats: Vec<practice::Seat> = cars.iter().map(|&c| (c, None)).collect();
    for &track in tracks {
        let line = practice::line(root, track)?;
        let done = practice::practise_track(root, track, &seats, laps, jobs, &|l| println!("{l}"))?;
        let capped = done.caps.iter().filter(|&&c| c != f32::MAX).count();
        let path = out.join(format!("track{track}.txt"));
        std::fs::write(&path, practice::format(&line, &done.caps, &done.notes, &done.cars, Some((&done.slip, &done.car_slip)))).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("track {track}: {capped} of {} nodes capped, {} cars with their own table, written to {}", line.nodes.len(), done.cars.len(), path.display());
    }
    Ok(())
}

/// `--flights` (#582): where the cars of `cars` fly on `tracks`, written to `out/trackN.txt` (`motor_sim::flights`,
/// `practice::flights`): held laps with the embedded tables on the racing line as it is built in. Against the embedded
/// file: how far each zone's ends moved (nodes), which are new and which are gone.
fn learn_flights(root: &std::path::Path, tracks: &[u32], cars: &[u32], jobs: usize, out: &std::path::Path) -> Result<(), String> {
    use motor_sim::{flights, practice};
    let cars: Vec<u32> = cars.iter().copied().filter(|&c| motor_data::fs::config(root, &format!("Game/car{c:02}.car")).is_ok()).collect();
    if cars.is_empty() {
        return Err("--flights: no car of --cars is in this install".into());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let seats: Vec<practice::Seat> = cars.iter().map(|&c| (c, None)).collect();
    for &track in tracks {
        let file = Race::load_with(root, track, &cars[..1], None, None, Difficulty::Hard)?.ai_file_line().clone();
        let before = flights::text(track).and_then(|t| flights::parse(&t, &file)).unwrap_or_default();
        let zones = practice::flights(root, track, &seats, jobs, &|l| println!("{l}"))?;
        let n = practice::line(root, track)?.nodes.len();
        let meets = |a: flights::Zone, b: flights::Zone| a.nodes(n).any(|i| b.nodes(n).any(|j| i == j));
        let ring = |a: usize, b: usize| (a as i64 - b as i64 + n as i64 / 2).rem_euclid(n as i64) - n as i64 / 2;
        for (z, note) in &zones {
            let was = before.iter().find(|&&b| meets(*z, b)).map_or("new".to_string(), |b| format!("was {}-{}: {:+} {:+} nodes", b.from, b.to, ring(z.from, b.from), ring(z.to, b.to)));
            println!("track {track}: flight {:4}-{:4}  {note}  ({was})", z.from, z.to);
        }
        for b in before.iter().filter(|&&b| !zones.iter().any(|(z, _)| meets(*z, b))) {
            println!("track {track}: flight {:4}-{:4} is gone", b.from, b.to);
        }
        let notes = vec![format!("track {track}, cars {}, held laps with the table of the line as it was", cars.iter().map(u32::to_string).collect::<Vec<_>>().join(","))];
        let path = out.join(format!("track{track}.txt"));
        std::fs::write(&path, flights::format(&file, &zones, &notes)).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("track {track}: {} flights ({} before), written to {}", zones.len(), before.len(), path.display());
    }
    Ok(())
}

/// `--practice-routes`: practise the alternative routes of `tracks` (`routes/trackN.txt`; a track without the file is
/// skipped) with every car of `cars`, and write `out/trackN-routes.txt` (`motor_sim::practice`, #577 phase 6). The
/// track's own table is the embedded one and stays as it is. Per route: every car learns the route's stretch alone for
/// `laps` flying laps on its own main table (#588; it takes the route every lap). The shared route table (the fallback):
/// the lowest cap at each node wins and the safety margin comes off; rounds of held laps on the shared main table until
/// one is clean; then every car is timed over the stretch by the route and by the main line: its gain is the median of
/// the differences. Then every car's own (#588): its own learning less `OWN_SAFETY` over its own main table, proven
/// alone, timed against its own main line.
fn practise_routes(root: &std::path::Path, tracks: &[u32], cars: &[u32], laps: u32, jobs: usize, routes_dir: &std::path::Path, out: &std::path::Path) -> Result<(), String> {
    use motor_sim::practice::{self, Bench, Notes, Seat};
    const VERIFY_LAPS: u32 = 6;
    const TIMED_LAPS: u32 = 5;
    const ROUNDS: usize = 10;
    let cars: Vec<u32> = cars.iter().copied().filter(|&c| motor_data::fs::config(root, &format!("Game/car{c:02}.car")).is_ok()).collect();
    if cars.is_empty() {
        return Err("--practice-routes: no car of --cars is in this install".into());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for &track in tracks {
        let Ok(text) = std::fs::read_to_string(routes_dir.join(format!("track{track}.txt"))) else { continue };
        let infos = practice::routes(root, track, &text)?;
        if infos.is_empty() {
            println!("track {track}: the routes file is not for this install's ai.dat (or holds no route)");
            continue;
        }
        let n = infos[0].main.len();
        // #588: every car's own main table (the shared one for a car without)
        let mains: Vec<Vec<f32>> = cars.iter().map(|&car| practice::own_main(root, track, car)).collect::<Result<_, _>>()?;
        let main_of = |seat: Seat| -> &[f32] { cars.iter().position(|&c| c == seat.0).map_or(&infos[0].main, |k| &mains[k]) };
        let seats: Vec<Seat> = cars.iter().map(|&c| (c, None)).collect();
        let each = |items: Vec<(Seat, Notes)>, laps: u32, learn: bool, on: practice::BenchOf| practice::each_car(root, track, items, laps, learn, jobs, on);
        let mut notes_out = vec![format!("track {track}, cars {}, {laps} learning laps each, safety {} (own {})", cars.iter().map(u32::to_string).collect::<Vec<_>>().join(","), practice::SAFETY, practice::OWN_SAFETY)];
        let mut tables = Vec::new();
        for (k, info) in infos.iter().enumerate() {
            // the route's bench: on the shared main table, or (#588) on the car's own
            let shared_on = |_: Seat| Bench { route: Some((&text, k)), watch: Some(info.watch), learn: Some(info.learn), soft: &info.soft, sector: Some(info.sector), skill: None, main: None };
            let own_on = |seat: Seat| Bench { main: Some(main_of(seat)), ..shared_on(seat) };
            let main_bench = |seat: Seat| Bench { route: None, watch: Some(info.watch), learn: Some(info.learn), soft: &[], sector: Some(info.sector), skill: None, main: Some(main_of(seat)) };
            let fresh = seats.iter().map(|&seat| Notes::fresh_route(root, track, &text, k, info, main_of(seat)).map(|notes| (seat, notes))).collect::<Result<Vec<_>, _>>()?;
            let learned = each(fresh, laps, true, &own_on)?;
            for ((car, _), _, rep) in &learned {
                println!("track {track} {} car{car:02}: learned over {} laps, {} incidents ({} in the last five), the stretch in {:.2} s", info.name, rep.laps, rep.incidents, rep.late, rep.sector_s.unwrap_or(0.0));
            }
            let own_start: Vec<(Seat, Notes, Vec<f32>)> = learned.iter().map(|(seat, notes, _)| (*seat, notes.clone(), practice::merge_route(&[notes], info.learn, main_of(*seat), practice::OWN_SAFETY))).collect();
            // the shared table: on the learnt stretch as a track's own practice merges; the track's table everywhere else
            let mut caps = practice::merge_route(&learned.iter().map(|r| &r.1).collect::<Vec<_>>(), info.learn, &info.main, practice::SAFETY);
            let mut incurable = practice::merge_incurable(&learned, n);
            let mut held: Vec<(Seat, Notes)> = learned.into_iter().map(|(seat, notes, _)| (seat, notes)).collect();
            let mut clean = false;
            for round in 1..=ROUNDS {
                for (_, notes) in &mut held {
                    notes.hold(&caps, &incurable)?;
                }
                let runs = each(held, VERIFY_LAPS, false, &shared_on)?;
                let incidents: u32 = runs.iter().map(|r| r.2.incidents).sum();
                let places: Vec<String> = runs.iter().flat_map(|r| r.2.where_late.iter().map(move |(node, what)| format!("car{:02} {what} at {node}", r.0 .0))).take(8).collect();
                println!("track {track} {} round {round}: {incidents} incidents in {VERIFY_LAPS} held laps by {} cars{}", info.name, runs.len(), if places.is_empty() { String::new() } else { format!(" ({})", places.join(", ")) });
                caps = (0..n).map(|j| runs.iter().map(|r| r.1.caps[j]).fold(f32::MAX, f32::min)).collect();
                incurable = practice::merge_incurable(&runs, n);
                clean = incidents == 0;
                held = runs.into_iter().map(|(seat, notes, _)| (seat, notes)).collect();
                if clean {
                    break;
                }
            }
            // timed: the stretch by the route and by the main line, the same car, the tables as they stand
            for (_, notes) in &mut held {
                notes.hold(&caps, &incurable)?;
            }
            let by_route = each(held, TIMED_LAPS, false, &shared_on)?;
            let shared_main = |_: Seat| Bench { main: None, ..main_bench((0, None)) };
            let main_notes = |main: &dyn Fn(Seat) -> Vec<f32>| seats.iter().map(|&seat| Notes::fresh(root, track).and_then(|mut m| m.hold(&main(seat), &vec![0; n]).map(|()| (seat, m)))).collect::<Result<Vec<_>, _>>();
            let by_main = each(main_notes(&|_| info.main.clone())?, TIMED_LAPS, false, &shared_main)?;
            let mut gains: Vec<(u32, f32, f32)> = by_route.iter().zip(&by_main).filter_map(|(r, m)| Some((r.0 .0, m.2.sector_s?, r.2.sector_s?))).collect();
            for (car, main_s, route_s) in &gains {
                println!("track {track} {} car{car:02}: the stretch in {route_s:.2} s by the route, {main_s:.2} s by the main line ({:+.2} s)", info.name, main_s - route_s);
            }
            gains.sort_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2)));
            let gain = if gains.is_empty() { 0.0 } else { gains[gains.len() / 2].1 - gains[gains.len() / 2].2 };
            // a route that held laps do not prove clean is not driven, whatever it gains
            let gain = if clean { gain } else { gain.min(0.0) };
            let rows: Vec<(usize, f32)> = (0..n).filter(|&j| caps[j].to_bits() != info.main[j].to_bits()).map(|j| (j, caps[j])).collect();
            let verdict = if !clean { "NOT CLEAN after the held laps: not driven".to_string() } else if gain > 0.0 { format!("gains {gain:.2} s") } else { format!("gains nothing ({gain:+.2} s): not driven") };
            println!("track {track} {}: {verdict}; {} nodes with speeds of their own", info.name, rows.len());
            notes_out.push(format!("{}: {verdict} (median of {} cars)", info.name, gains.len()));
            // #588: every car's own route table, proven alone on its own main table, timed against its own main line
            let proven = practice::prove_alone(root, track, own_start, jobs, &own_on, &format!("{} own tables", info.name), &|s| println!("{s}"))?;
            let by_own_main = each(main_notes(&|seat| main_of(seat).to_vec())?, TIMED_LAPS, false, &main_bench)?;
            let mut own = Vec::new();
            for (p, m) in proven.iter().zip(&by_own_main) {
                let main = main_of(p.seat);
                // (the medians of the car's laps: one car decides its own gain alone)
                let (route_s, main_s) = (p.sector_s, m.2.sector_median_s);
                let gain = match (route_s, main_s) {
                    (Some(r), Some(m)) if p.clean => m - r,
                    (Some(r), Some(m)) => (m - r).min(0.0),
                    _ => 0.0,
                };
                let what = if !p.clean { "NOT CLEAN on its own: drives the shared table".to_string() } else { format!("{gain:+.2} s by its own route ({:.2} s, its own main line {:.2} s)", route_s.unwrap_or(0.0), main_s.unwrap_or(0.0)) };
                println!("track {track} {} car{:02}: {what}", info.name, p.seat.0);
                notes_out.push(format!("{} car{:02}: {what}", info.name, p.seat.0));
                if p.clean {
                    let rows: Vec<(usize, f32)> = (0..n).filter(|&j| p.caps[j].to_bits() != main[j].to_bits()).map(|j| (j, p.caps[j])).collect();
                    own.push(practice::OwnRoute { car: p.seat.0, gain, caps: rows });
                }
            }
            tables.push(practice::RouteTable { name: info.name.clone(), line: info.line, gain, caps: rows, cars: own });
        }
        let path = out.join(format!("track{track}-routes.txt"));
        std::fs::write(&path, practice::format_routes(&tables, &notes_out)).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("track {track}: written to {}", path.display());
    }
    Ok(())
}

/// `--route-from FILE.MDE`: the places where the recorder of a demo leaves ai.dat's road and comes back, written as the
/// track's routes to `out/trackN.txt` (`motor_sim::routes`). A route through a solid object of the scene is left out
/// unless `through_props`.
fn routes_from(root: &std::path::Path, file: &str, slot: Option<usize>, rules: &motor_sim::routes::Rules, through_props: bool, names: &[String], out: &std::path::Path) -> Result<(), String> {
    use motor_sim::routes;
    let mde = motor_data::mde::Mde::load(std::path::Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let h = &mde.header;
    let track = motor_sim::lap_compare::track_number(root, &h.track).ok_or_else(|| format!("{file}: track {} is not installed", h.track))?;
    let slots = h.active_slots();
    let me = slots.iter().position(|&s| s == slot.unwrap_or(h.player as usize)).ok_or_else(|| format!("{file}: no car in slot {}", slot.unwrap_or(h.player as usize)))?;
    if mde.records.iter().any(|r| r.cars.len() <= me) {
        return Err(format!("{file}: a record without the car"));
    }
    // (Classic: the race's line is ai.dat's own)
    let race = Race::load_with(root, track, &[1], None, None, Difficulty::Hard)?;
    let solids: Vec<routes::Solid> = race
        .props
        .props
        .iter()
        .filter(|p| matches!(p.kind, motor_sim::props::Kind::Body { .. }))
        .map(|p| {
            // the mesh's box on the ground: its centre and half extents along the object's own x and z axes
            let m = &race.props.meshes[p.mesh];
            let (mid, half) = ((m.min + m.max) * 0.5 * p.pose.scale, (m.max - m.min) * 0.5 * p.pose.scale);
            let c = p.pose.pos + p.pose.rot * mid;
            let (ax, az) = (p.pose.rot.x_axis * half.x, p.pose.rot.z_axis * half.z);
            let mass = match p.kind {
                motor_sim::props::Kind::Body { mass } => mass,
                motor_sim::props::Kind::Scenery => 0.0,
            };
            routes::Solid { centre: [c.x, c.z], half_x: [ax.x, ax.z], half_z: [az.x, az.z], mass }
        })
        .collect();
    let run: Vec<routes::Sample> = mde.records.iter().map(|r| routes::Sample { ms: r.ms, pos: r.cars[me].pos }).collect();
    let found = routes::extract(&race.ai_line, &race.world, &solids, &run, rules);
    println!("{file}: track {track} {}, slot {} ({}), {} laps: {} routes", h.track, slots[me], h.cars[slots[me]].car, h.laps, found.len());
    let mut keep = Vec::new();
    for f in &found {
        let r = &f.route;
        let refused = f.heavy > 0 && !through_props;
        println!(
            "  {} nodes {}-{}: on laps {:?} (path of lap {}), {:.1} m past the edge, {:.0} m at {:.0} km/h, {} of {} nodes on soft ground, narrowest {:.1} m, on the path: {} light objects, {} heavy{}",
            r.name,
            r.from,
            r.from + r.nodes.len() - 1,
            f.laps,
            f.lap,
            f.excess,
            f.length,
            f.kmh,
            f.soft,
            r.nodes.len(),
            f.narrowest,
            f.solids,
            f.heavy,
            if refused { ": LEFT OUT (--through-props keeps it)" } else { "" }
        );
        if !refused {
            // (`--names a,b`: the kept routes' names, in lap order)
            let name = names.get(keep.len()).filter(|n| !n.is_empty() && !n.contains(char::is_whitespace)).cloned().unwrap_or_else(|| r.name.clone());
            keep.push(routes::Route { name, ..r.clone() });
        }
    }
    if keep.is_empty() {
        println!("  nothing written");
        return Ok(());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let path = out.join(format!("track{track}.txt"));
    let name = std::path::Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let notes = vec![format!("track {track} {}, from {name} (slot {}, {})", h.track, slots[me], h.cars[slots[me]].car)];
    std::fs::write(&path, routes::format(&race.ai_line, &keep, &notes)).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("  written to {}", path.display());
    Ok(())
}

/// `--tune NAME=V,NAME=V`: set tunables by name for this run.
fn apply_tune(list: &str) -> Result<(), String> {
    for pair in list.split(',').filter(|p| !p.is_empty()) {
        let (name, v) = pair.split_once('=').ok_or(format!("--tune {pair}: want NAME=VALUE"))?;
        let v: f64 = v.parse().map_err(|_| format!("--tune {pair}: the value is not a number"))?;
        motor_tune::find("", name).ok_or(format!("--tune {name}: no tunable of that name, or more than one"))?.set_value(v);
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let root = motor_data::fs::root_from_first_arg(args.get(1).map(String::as_str))?;
    apply_tune(&arg(&args, "--tune", String::new()))?;
    let track: u32 = arg(&args, "--track", 1);
    let laps: u32 = arg(&args, "--laps", 0);
    let dt: f32 = arg(&args, "--dt", 1.0 / 60.0);
    let cars: Vec<u32> = arg(&args, "--cars", "1,2,3,4,5,6,7,8".to_string()).split(',').filter_map(|c| c.parse().ok()).collect();
    let difficulty = parse_difficulty(&arg(&args, "--difficulty", "medium".to_string()));
    let style = AiStyle::parse(&arg(&args, "--ai-style", "classic".to_string())).ok_or("--ai-style classic|rivals")?;
    let weather = Weather::parse(&arg(&args, "--weather", "dry".to_string())).ok_or("--weather dry|light|rain")?;
    let shelter = !args.iter().any(|a| a == "--no-shelter");
    let water = !args.iter().any(|a| a == "--no-water");
    let catchup = match arg(&args, "--catchup", "on".to_string()).as_str() {
        "on" => true,
        "off" => false,
        _ => return Err("--catchup on|off".into()),
    };
    let route_from: String = arg(&args, "--route-from", String::new());
    if !route_from.is_empty() {
        let d = motor_sim::routes::Rules::default();
        let rules = motor_sim::routes::Rules { over: arg(&args, "--over", d.over), min_excess: arg(&args, "--min-excess", d.min_excess), min_laps: arg(&args, "--min-laps", d.min_laps), min_kmh: arg(&args, "--min-kmh", d.min_kmh) };
        let slot = args.iter().any(|a| a == "--slot").then(|| arg(&args, "--slot", 0usize));
        let names: Vec<String> = arg(&args, "--names", String::new()).split(',').map(str::to_string).collect();
        return routes_from(&root, &route_from, slot, &rules, args.iter().any(|a| a == "--through-props"), &names, std::path::Path::new(&arg(&args, "--out", "assets/ai/routes".to_string())));
    }
    if args.iter().any(|a| a == "--practice-routes") {
        let tracks: Vec<u32> = if args.iter().any(|a| a == "--track") { vec![track] } else { (1..=8).collect() };
        let cars: Vec<u32> = if args.iter().any(|a| a == "--cars") { cars.clone() } else { (1..=14).collect() };
        return practise_routes(&root, &tracks, &cars, arg(&args, "--practice-laps", 40), arg(&args, "--jobs", 8), std::path::Path::new(&arg(&args, "--routes", "assets/ai/routes".to_string())), std::path::Path::new(&arg(&args, "--out", "assets/ai/practice".to_string())));
    }
    if args.iter().any(|a| a == "--flights") {
        let tracks: Vec<u32> = if args.iter().any(|a| a == "--track") { vec![track] } else { (1..=8).collect() };
        let cars: Vec<u32> = if args.iter().any(|a| a == "--cars") { cars.clone() } else { (1..=14).collect() };
        return learn_flights(&root, &tracks, &cars, arg(&args, "--jobs", 8), std::path::Path::new(&arg(&args, "--out", "assets/ai/flights".to_string())));
    }
    if args.iter().any(|a| a == "--practice") {
        let tracks: Vec<u32> = if args.iter().any(|a| a == "--track") { vec![track] } else { (1..=8).collect() };
        let cars: Vec<u32> = if args.iter().any(|a| a == "--cars") { cars.clone() } else { (1..=14).collect() };
        return practise(&root, &tracks, &cars, arg(&args, "--practice-laps", 60), arg(&args, "--jobs", 8), std::path::Path::new(&arg(&args, "--out", "assets/ai/practice".to_string())));
    }
    // phase 7: the stand-in for a strong player (the Rivals way only: it drives the racing line)
    let stand_in_skill = args.iter().any(|a| a == "--stand-in").then(|| arg(&args, "--stand-in-skill", STAND_IN_SKILL));
    if stand_in_skill.is_some() && style != AiStyle::Rivals {
        return Err("--stand-in drives the racing line: it needs --ai-style rivals".into());
    }
    if args.iter().any(|a| a == "--batch") {
        let flag = |name: &str| args.iter().any(|a| a == name);
        let tracks: Vec<u32> = arg(&args, "--tracks", "1,2,3,4,5,6,7,8".to_string()).split(',').filter_map(|c| c.parse().ok()).collect();
        let mix: Vec<u32> = arg(&args, "--mix", String::new()).split(',').filter_map(|c| c.parse().ok()).collect();
        let batch_table = match arg(&args, "--table", String::new()) {
            f if f.is_empty() => None,
            f => Some(std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?),
        };
        let hover = arg(&args, "--cheat", String::new()).split(',').any(|c| c.trim().eq_ignore_ascii_case("greatscott"));
        return batch(&Batch { root: &root, cars: &cars, tracks: &tracks, difficulty, style, weather, shelter, water, hover, laps, dt, tick: arg(&args, "--tick", 0.0), jobs: arg(&args, "--jobs", 4), field: arg(&args, "--field", 8), mix: &mix, repeat: arg(&args, "--repeat", 1), stand_in: stand_in_skill, catchup, rotate: flag("--rotate"), by_driver: flag("--by-driver"), table: batch_table.as_deref() });
    }
    let player = stand_in_skill.map(|_| cars.len().saturating_sub(1));
    let mut race = Race::load_with(&root, track, &cars, player, (laps > 0).then_some(laps), difficulty)?;
    race.set_weather(weather);
    race.set_shelter_grip(shelter);
    race.set_water_drag(water);
    let poles: String = arg(&args, "--test-poles", String::new());
    if !poles.is_empty() {
        let v: Vec<f32> = poles.split(',').filter_map(|x| x.parse().ok()).collect();
        let list = test_poles(&race, *v.first().ok_or("--test-poles SETBACK[,SPACING]")?, v.get(1).copied().unwrap_or(30.0));
        let n = list.len();
        race.set_solids(list);
        println!("test poles: {} of {n} planted (the rest stood over the grid)", race.solids().len());
    }
    if !catchup {
        race.ai_vector[10] = 0.0;
    }
    let tick: f32 = arg(&args, "--tick", 0.0);
    race.set_fixed_tick((tick > 0.0).then_some(tick));
    race.set_ai_style(style);
    if !race.solids().is_empty() && style == AiStyle::Rivals {
        println!("test poles: the Rivals line {} the track's practice table", if race.ai_caps().is_some() { "keeps" } else { "no longer fits" });
    }
    // RIVALS (phase 5): a practice table from a file instead of the embedded one (to try a table before building it in)
    let table: String = arg(&args, "--table", String::new());
    if !table.is_empty() {
        let text = std::fs::read_to_string(&table).map_err(|e| format!("{table}: {e}"))?;
        if !race.set_practice_table(&text) {
            return Err(format!("{table}: not a practice table for this race's line"));
        }
    }
    let stand_in_slot = match stand_in_skill {
        Some(skill) => {
            let car = *cars.last().ok_or("--stand-in: no cars")?;
            let (caps, slip, best) = stand_in_table(&root, track, car, skill)?;
            println!("stand-in: slot {} in car{car:02}, skill {skill}, practised alone: best lap {}", cars.len() - 1, best.map_or("-".into(), fmt_ms));
            Some(seat_stand_in(&mut race, skill, &caps, &slip))
        }
        None => None,
    };
    // diagnosis: the track's surfaces (`--materials`)
    if args.iter().any(|a| a == "--materials") {
        for (k, m) in race.world.materials.iter().enumerate() {
            // (the gripping car's sideways and yaw values are small numbers, not 0: 0.000555 and 7e-6 on asphalt)
            println!("  material {k} {:12} tyre effect {} skid {} bumpy {:.2} grip x {:.6}/{:.2} z {:.2}/{:.2} yaw {:.7}/{:.4} turn {:.2}/{:.2} slide from {:.1} m/s sideways", m.name, m.contact_anim, m.skid_mark, m.bumpy, m.x_nospin, m.x_spin, m.z_nospin, m.z_spin, m.rot_nospin, m.rot_spin, m.nospin_turn_reduce, m.spin_turn_reduce, m.spin_speed_limit);
        }
    }
    // diagnosis: the scene objects within R metres of X,Z (`--props-near X,Z,R`)
    if let Some(i) = args.iter().position(|a| a == "--props-near") {
        let v: Vec<f32> = args.get(i + 1).map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
        if let [x, z, r] = v[..] {
            for (k, p) in race.props.props.iter().enumerate() {
                let d = (p.pose.pos.x - x).hypot(p.pose.pos.z - z);
                if d <= r {
                    let m = &race.props.meshes[p.mesh];
                    println!("  prop {k} {} {:?} at ({:.1}, {:.1}, {:.1}) {:.1} m away, box {:.1} x {:.1} x {:.1}", m.name, p.kind, p.pose.pos.x, p.pose.pos.y, p.pose.pos.z, d, m.max.x - m.min.x, m.max.y - m.min.y, m.max.z - m.min.z);
                }
            }
        }
    }
    // RIVALS (phase 6): the routes from files instead of the embedded ones (to try them before building them in)
    let routes_file: String = arg(&args, "--routes-file", String::new());
    if !routes_file.is_empty() {
        let text = std::fs::read_to_string(&routes_file).map_err(|e| format!("{routes_file}: {e}"))?;
        let tables: String = arg(&args, "--routes-table", String::new());
        let tables = if tables.is_empty() { None } else { Some(std::fs::read_to_string(&tables).map_err(|e| format!("{tables}: {e}"))?) };
        if race.set_routes(Some(&text), tables.as_deref()) == 0 {
            return Err(format!("{routes_file}: no routes for this race's line (Rivals only)"));
        }
    }
    let driven = |gain: f32| gain > 0.0 && gain >= motor_sim::racecraft::ROUTE_MIN_GAIN.get();
    for (k, r) in race.ai_routes.iter().enumerate() {
        println!("route {} {}: nodes {}-{} off the main line, gains {:.2} s{}", k + 1, r.name, r.from, r.to, r.gain, if driven(r.gain) { "" } else { " (not driven)" });
        // #588: the cars' own tables of the route (`*`: that car takes it)
        if !r.own.is_empty() {
            let own: Vec<String> = r.own.iter().map(|o| format!("car{:02} {:+.2}{}", o.car, o.gain, if driven(o.gain) { "*" } else { "" })).collect();
            println!("    the cars' own: {}", own.join(", "));
        }
    }
    // diagnosis: every car takes route K (1-based; 0 = none) whenever it comes to it
    if let Some(k) = args.iter().position(|a| a == "--force-route").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u8>().ok()) {
        for r in &mut race.racers {
            r.ai.route_force = Some(k);
        }
    }
    // RIVALS (phase 5): what the racing line did to the file's line, and every STEP-th node of both; `--route-line K`:
    // route K's line (1-based) in place of the cars' main line
    if let Some(i) = args.iter().position(|a| a == "--line") {
        let k: usize = arg(&args, "--route-line", 0);
        if let Some(r) = k.checked_sub(1).and_then(|k| race.ai_routes.get(k)) {
            race.ai_line = r.line.clone();
        }
        let file = Race::load_with(&root, track, &cars, None, None, difficulty)?.ai_line;
        let (a, b) = (motor_sim::raceline::stats(&file), motor_sim::raceline::stats(&race.ai_line));
        println!("line of track {track}: the file's {a:?}");
        println!("                 the cars'  {b:?}");
        // #587: where the road was cut to its paving (a racing line only)
        let paved = race.paved_line();
        let cut: Vec<(usize, f32)> = file.nodes.iter().zip(&paved.nodes).enumerate().map(|(k, (f, p))| (k, (f.w_left - p.w_left).max(f.w_right - p.w_right))).filter(|c| c.1 > 0.0).collect();
        println!("  the road cut to its paving at {} nodes{}", cut.len(), cut.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(String::new(), |c| format!(", most {:.1} m at node {}", c.1, c.0)));
        // #586: where the cars' line has a wheel track (`SOFT_HALF` either side) on soft ground; a route's own grass is its road
        const SOFT_HALF: f32 = 1.3;
        let own_soft = k.checked_sub(1).and_then(|k| race.ai_routes.get(k)).map(|r| r.soft.clone()).unwrap_or_default();
        let beside = race.soft_beside(&race.ai_line, SOFT_HALF);
        let mut runs: Vec<(usize, usize, &str)> = Vec::new();
        for (side, name) in [(0, "left"), (1, "right")] {
            let hit = |i: usize| beside[i][side] && !own_soft.get(i).is_some_and(|&s| s);
            let mut i = 0;
            while i < beside.len() {
                if !hit(i) {
                    i += 1;
                    continue;
                }
                let end = (i..beside.len()).find(|&e| !hit(e)).unwrap_or(beside.len());
                runs.push((i, end - 1, name));
                i = end;
            }
        }
        runs.sort();
        println!("  soft ground under the line's wheels (+-{SOFT_HALF} m) at {} nodes{}", runs.iter().map(|r| r.1 - r.0 + 1).sum::<usize>(), runs.iter().map(|r| format!(", {}-{} {}", r.0, r.1, r.2)).collect::<String>());
        // #582: the flights the line was solved with, and how far it still turns over each
        for z in race.ai_flights() {
            println!("  flight {:4}-{:4}: {:3.0} m, the line turns {:+.1} deg", z.from, z.to, motor_sim::flights::length_m(&race.ai_line, *z), motor_sim::flights::turn_deg(&race.ai_line, *z));
        }
        let flown: Vec<bool> = {
            let n = race.ai_line.nodes.len();
            let mut f = vec![false; n];
            for z in race.ai_flights() {
                for i in z.nodes(n) {
                    f[i] = true;
                }
            }
            f
        };
        let step: usize = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0);
        if step > 0 {
            println!("  node  file: R   wl   wr sect | cars: moved    R   wl   wr sect  at x z, the slope (rise per metre); `paved wl wr` = the file's road cut to its paving (#587)");
            // the ground under the cars' line (the collision mesh's, the probe the drivers use: `Race::ground_under`)
            let ground = race.ground_under(&race.ai_line);
            for k in (0..file.nodes.len()).step_by(step) {
                let (f, c) = (&file.nodes[k], &race.ai_line.nodes[k]);
                println!("  {k:4} {:8.0} {:4.1} {:4.1} {:4} | {:+10.2} {:5.0} {:4.1} {:4.1} {:4}  at {:.2} {:.2} slope {:+.4} ground {:.3}{}{}", f.radius, f.w_left, f.w_right, f.corner, c.w_left - f.w_left, c.radius, c.w_left, c.w_right, c.corner, c.x, c.z, c.dir[1] / c.dir[0].hypot(c.dir[2]).max(1e-6), ground[k], if flown[k] { " fly" } else { "" }, paved.nodes.get(k).filter(|p| p.w_left < f.w_left || p.w_right < f.w_right).map_or(String::new(), |p| format!(" paved {:.1} {:.1}", p.w_left, p.w_right)));
            }
        }
    }
    let show_stats = args.iter().any(|a| a == "--stats");
    let show_attacks = args.iter().any(|a| a == "--attacks");
    let mut tallies = vec![motor_sim::racecraft::Tally::default(); race.racers.len()];
    let mut tracker = Tracker::new(race.racers.len(), stand_in_slot);
    if arg(&args, "--rules", "normal".to_string()) == "elimination" {
        race.set_rules(Rules::Elimination);
    }
    // CHEAT gulliver: all cars small from the grid on (no human here: the AI's full-size feel)
    let cheats = arg(&args, "--cheat", String::new());
    if cheats.split(',').any(|c| c.trim().eq_ignore_ascii_case("gulliver")) {
        race.set_car_scale(GULLIVER_SCALE.get(), GULLIVER_FEEL.get());
    }
    // CHEAT greatscott: every car hovers from the grid on (less grip, the AI plans on it)
    if cheats.split(',').any(|c| c.trim().eq_ignore_ascii_case("greatscott")) {
        race.set_hover(true);
    }
    // the original's profile-name cheat (`cheats::NameCheat`)
    race.set_name_cheat(motor_sim::cheats::NameCheat::of(&arg(&args, "--name", String::new()), &arg(&args, "--team", String::new())));
    if let Some(c) = race.name_cheat {
        println!("name cheat: {c:?}, gravity {}, spring {:.3} m rate {:.0} damper {}", race.world.gravity, race.racers[0].car.p.spring_len, race.racers[0].car.p.spring_k, race.racers[0].car.p.damper);
    }
    println!("track {track}: {} laps, centreline {:.0} m, {} keys, checkpoints {:?}",
        race.laps, race.line.length, race.line.groups, race.line.checkpoints.iter().map(|c| (c.1, c.0 as u32)).collect::<Vec<_>>());
    let n = race.racers.len();
    let mut seen_lap = vec![1u32; n];
    let mut seen_cp = vec![None; n];
    let mut wrong = vec![false; n];
    let mut seen_out = vec![false; n];
    let mut stuck = vec![0.0f32; n];
    let mut seen_resp: Vec<u32> = race.racers.iter().map(|r| r.respawns).collect();
    let trace_slot: i64 = arg(&args, "--trace-slot", -1);
    let (trace_from, trace_to): (f32, f32) = (arg(&args, "--trace-from", 0.0), arg(&args, "--trace-to", 15.0));
    let trace_every: f32 = arg(&args, "--trace-every", 0.1);
    let mut next_trace = 0.0f32;
    // live gap (#299): a table every `gaps_every` s; each checkpoint crossing checked against the splits
    let gaps_every: f32 = arg(&args, "--gaps-every", 0.0);
    let mut next_gaps = gaps_every;
    let (mut gap_err, mut gap_n, mut gap_skipped) = (0i64, 0u32, 0u32);
    let limit_s = 60.0 * 20.0;
    let mut t = 0.0f32;
    let lane_step: Vec<f32> = arg(&args, "--lane-step", String::new()).split(',').filter_map(|v| v.parse().ok()).collect();
    let mut next_step_row = 0.0f32;
    // diagnosis (`--contacts`): where the cars touch: the nearest pair when the contact count goes up, at most twice a second
    let show_contacts = args.iter().any(|a| a == "--contacts");
    let (mut contacts_seen, mut contact_shown) = (0u32, -1.0f32);
    // REMASTER (#674): solid hits per car (a hit that lasts several frames counts once)
    let mut solid_hits = vec![0u32; race.racers.len()];
    let mut solid_last = vec![false; race.racers.len()];
    while !race.all_finished() && t < limit_s {
        race.step(dt, Input::default());
        t += dt;
        if !race.solids().is_empty() && race.ticks_last_frame() > 0 {
            for (i, r) in race.racers.iter().enumerate() {
                let now = r.car.bump.is_some_and(|b| b.id == motor_sim::solids::BUMP_ID);
                solid_hits[i] += u32::from(now && !solid_last[i]);
                solid_last[i] = now;
            }
        }
        if show_contacts && race.car_contacts != contacts_seen {
            contacts_seen = race.car_contacts;
            if t - contact_shown >= 0.5 {
                contact_shown = t;
                let cars = &race.racers;
                let mut best = (f32::MAX, 0, 0);
                for a in 0..cars.len() {
                    for b in a + 1..cars.len() {
                        let d = (cars[a].car.pos - cars[b].car.pos).length();
                        if d < best.0 {
                            best = (d, a, b);
                        }
                    }
                }
                let who = |i: usize| {
                    let ai = &cars[i].ai;
                    let tr = ai.traffic();
                    format!("slot {i} node {} route {} off {:+.1} lane {:+.1} {:.0} km/h {}", tr.node, tr.route, tr.offset, tr.lane, tr.speed * 3.6, ai.racecraft().mode.name())
                };
                println!("{:>9}  contact: {} | {}", fmt_ms(race.clock_ms as u32), who(best.1), who(best.2));
            }
        }
        if let [at, lane] = lane_step[..] {
            let r = &mut race.racers[0];
            if t >= at {
                r.ai.lane_override = Some(lane);
            }
            if t >= at - 0.5 && t >= next_step_row && t < at + 5.0 {
                next_step_row = t + 0.1;
                println!("  lane-step t={:+5.2} s  {:5.1} km/h  lane {:5.2}  offset {:5.2}  steer {:+.3}", t - at, r.telemetry.kmh, r.ai.traffic().lane, r.ai.offset, r.ai.raw_steer);
            }
        }
        tracker.frame(&race, dt);
        if trace_slot >= 0 && t >= trace_from && t >= next_trace && t < trace_to {
            next_trace = t + trace_every;
            let r = &race.racers[trace_slot as usize];
            // the car's own motion after the AI's line (#577 phase 8): the yaw rate (rad/s), the angle of its velocity
            // to its nose (degrees: a body turned in the air, a slide), the slide flag and a hull contact
            let c = &r.car;
            println!("  trace t={t:6.2} kmh={:6.1} gear {} wheels {} pos=({:.0},{:.0},{:.0}) {} | yaw {:+.3} slip {:+.1} slide {} hull {}", r.telemetry.kmh, r.telemetry.gear, r.telemetry.contacts, c.pos.x, c.pos.y, c.pos.z, r.ai.debug(), c.ang.y, c.vel.x.atan2(c.vel.z.abs().max(0.1)).to_degrees(), u8::from(c.sliding), u8::from(c.chassis_mat.is_some()));
            if r.ai.style() == AiStyle::Rivals {
                let rc = r.ai.racecraft();
                let nb = |n: Option<motor_sim::racecraft::Neighbour>| n.map_or("-".to_string(), |a| format!("slot {} {:+.0} m, {:+.1} m/s, {:+.1} m to the side", a.slot, a.along, a.closing, a.lateral));
                println!("        {}{} {} target {:?} threat {:?} plan: lane {:.1} pace {:.3} bias {:.1} cap {:.2} | ahead {} | left {} | right {}", rc.mode.name(), if rc.launching() { " (start)" } else { "" }, rc.side.name(), rc.target, rc.threat, rc.plan.lane_target, rc.plan.pace, rc.plan.brake_bias, rc.plan.pedal_cap, nb(rc.seen.ahead), nb(rc.seen.left), nb(rc.seen.right));
                // the steering law's terms (phase 8): the car's turning rate at full lock, the bend's and the correction's
                // turning, the most the tyres hold (rad/s), how much of the correction is on, the flight expected
                let s = &r.ai.terms;
                println!("        steering: turn {:.3} bend {:+.3} fix {:+.3} guard {:+.3} most {:.3} hold {:.2} pull {:.2} {}", s.turn, s.w_bend, s.w_fix, s.w_guard, s.w_most, s.hold, s.pull, s.flight.map_or("no flight ahead".to_string(), |f| format!("takeoff {:.2} air {:.2} lineturn {:+.3} aim {:+.3}", f.off_in, f.air, f.turn, f.aim)));
            }
        }
        // RIVALS: each attack as it starts and as it ends, each defending move and its end, each lapping car let through
        if show_attacks {
            for (i, r) in race.racers.iter().enumerate() {
                let (rc, was) = (r.ai.racecraft(), tallies[i]);
                let who = |s: Option<usize>| s.and_then(|s| race.racers.get(s)).map_or("?".to_string(), |o| format!("{} (slot {})", o.driver.nick, o.ai.traffic().slot));
                if rc.tally.attacks != was.attacks {
                    println!("{:>9}  {} (slot {i}) attacks {} on the {} at {:.0} km/h, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, who(rc.target), rc.side.name(), r.telemetry.kmh, r.ai.node());
                }
                if rc.tally.passes != was.passes {
                    println!("{:>9}  {} (slot {i}) has made the pass, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, r.ai.node());
                }
                if rc.tally.aborts != was.aborts {
                    println!("{:>9}  {} (slot {i}) gives the attack on {} up ({}), node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, who(rc.target), rc.gave_up.map_or("?", |g| g.name()), r.ai.node());
                }
                if rc.tally.defends != was.defends {
                    println!("{:>9}  {} (slot {i}) covers the {} against {} at {:.0} km/h, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, rc.side.name(), who(rc.threat), r.telemetry.kmh, r.ai.node());
                }
                if rc.tally.held != was.held || rc.tally.beaten != was.beaten {
                    println!("{:>9}  {} (slot {i}) defence {}, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, if rc.tally.held != was.held { "held" } else { "beaten" }, r.ai.node());
                }
                if rc.tally.slips != was.slips {
                    let kind = motor_sim::racecraft::Slip::ALL.into_iter().zip(rc.tally.slips.iter().zip(was.slips)).find(|(_, (now, then))| **now != *then).map_or("?", |(k, _)| k.name());
                    println!("{:>9}  {} (slot {i}) will make a mistake at the next corner: {kind} (pressure {:.2}) at {:.0} km/h, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, rc.pressure(), r.telemetry.kmh, r.ai.node());
                }
                if rc.tally.yields != was.yields {
                    println!("{:>9}  {} (slot {i}) has let a lapping car through, node {}", fmt_ms(race.clock_ms as u32), r.driver.nick, r.ai.node());
                }
                tallies[i] = rc.tally;
            }
        }
        if gaps_every > 0.0 && t >= next_gaps {
            next_gaps += gaps_every;
            println!("  gaps t={t:6.1}");
            let order = race.standings();
            for (pos, &i) in order.iter().enumerate() {
                let show = |g: Option<motor_sim::race::Gap>| match g {
                    Some(motor_sim::race::Gap::Time(ms)) => format!("+{}.{:03}", ms / 1000, ms % 1000),
                    Some(motor_sim::race::Gap::Laps(l)) => format!("+{l} LAP"),
                    None => "-".into(),
                };
                let lead = if pos > 0 { show(race.live_gap(order[0], i)) } else { "LEADER".into() };
                let next = if pos > 0 { show(race.live_gap(order[pos - 1], i)) } else { "-".into() };
                let m = if pos > 0 { race.distance_gap(order[pos - 1], i).map_or("-".into(), |d| format!("{d:.0} m")) } else { "-".into() };
                println!("    P{} slot {i}: to leader {lead:>9}  to car ahead {next:>9}  {m}", pos + 1);
            }
        }
        for i in 0..n {
            let p = &race.racers[i].progress;
            let newly_finished = p.finished_ms.is_some() && seen_lap[i] != u32::MAX;
            if seen_lap[i] != u32::MAX && (p.lap != seen_lap[i] || newly_finished) {
                let tag = if p.finished_ms.is_some() { "FINISH".to_string() } else { format!("lap {}", p.lap) };
                println!("{:>9}  car{:02} slot {i}: {tag}  last {}", fmt_ms(race.clock_ms as u32), race.racers[i].car_id,
                    p.last_lap_ms.map_or("-".into(), fmt_ms));
                seen_lap[i] = if p.finished_ms.is_some() { u32::MAX } else { p.lap };
            }
            if let Some(at) = p.eliminated_ms.filter(|_| !seen_out[i]) {
                seen_out[i] = true;
                println!("{:>9}  car{:02} slot {i}: OUT (lap {})", fmt_ms(at), race.racers[i].car_id, p.lap);
            }
            if p.last_checkpoint != seen_cp[i] {
                seen_cp[i] = p.last_checkpoint;
                // the gap to every car that was through this checkpoint first must equal the split difference
                if let Some((cp, at)) = p.last_checkpoint {
                    let idx = p.lap as usize * 4 + cp as usize + 1;
                    for j in 0..n {
                        let Some(tj) = race.racers[j].progress.splits.get(idx).copied().flatten().filter(|&tj| j != i && tj <= at) else { continue };
                        match race.live_gap(j, i) {
                            Some(motor_sim::race::Gap::Time(ms)) => {
                                gap_err = gap_err.max((ms as i64 - (at - tj) as i64).abs());
                                gap_n += 1;
                            }
                            _ => gap_skipped += 1,
                        }
                    }
                }
                if i == 0 {
                    let (cp, at) = p.last_checkpoint.unwrap();
                    println!("{:>9}  car{:02} slot 0: checkpoint {cp} (lap {})", fmt_ms(at), race.racers[0].car_id, p.lap);
                }
            }
            if p.wrong_way != wrong[i] {
                wrong[i] = p.wrong_way;
                println!("{:>9}  slot {i}: wrong way = {}", fmt_ms(race.clock_ms as u32), p.wrong_way);
            }
            // #593: a reset the game made (the stuck reset, a car that gets nowhere, a flip)
            if race.racers[i].respawns != seen_resp[i] {
                println!("{:>9}  slot {i}: put back by the game (reset {}) at node {}", fmt_ms(race.clock_ms as u32), race.racers[i].respawns, race.racers[i].ai.node());
                tracker.stats.rescues += race.racers[i].respawns - seen_resp[i];
                seen_resp[i] = race.racers[i].respawns;
            }
            // test-bench rescue for wedged bots
            stuck[i] = if race.started() && race.racers[i].telemetry.kmh.abs() < 5.0 && !p.done() { stuck[i] + dt } else { 0.0 };
            if stuck[i] > 4.0 {
                println!("{:>9}  slot {i}: respawn at node {} (route {}, {:+.1} m off its line)", fmt_ms(race.clock_ms as u32), race.racers[i].ai.node(), race.racers[i].ai.route(), race.racers[i].ai.offset);
                tracker.stats.rescues += 1;
                race.respawn(i);
                seen_resp[i] = race.racers[i].respawns;
                stuck[i] = 0.0;
            }
        }
    }
    if gaps_every > 0.0 {
        println!("\nlive gap vs checkpoint splits: max error {gap_err} ms over {gap_n} crossings ({gap_skipped} without a time gap)");
    }
    println!("\nRESULT (track {track}, {} laps):", race.laps);
    for (pos, &i) in race.standings().iter().enumerate() {
        let r = &race.racers[i];
        println!("  P{} car{:02} slot {i}: {}  best lap {}", pos + 1, r.car_id,
            r.progress.finished_ms.map_or(
                if r.progress.eliminated_ms.is_some() { format!("OUT (lap {})", r.progress.lap) } else { format!("DNF (lap {})", r.progress.lap) },
                fmt_ms),
            r.progress.best_lap_ms.map_or("-".into(), fmt_ms));
    }
    if !race.solids().is_empty() {
        println!("solid hits per slot: {solid_hits:?} (total {})", solid_hits.iter().sum::<u32>());
    }
    if show_stats {
        let st = tracker.finish(&race);
        println!("\nSTATS ({} AI): finishers {}/{}, position changes {} ({} after the first {START_S:.0} s), car contacts {}, spins {}, laps down at the flag {}, rescues {}, {:.1} s off the road", style.label(), st.finishers, st.cars, st.swaps, st.late_swaps, st.contacts, st.spins, st.laps_down, st.rescues, st.off_road_s);
        println!("       progress (#604): {} order flips, {:.2} % of moving frames with the race distance standing still, live-gap jitter {:.2} ms per frame", st.flips, st.stall_pct(), st.jitter());
        println!("       the start: {} contacts in the first {START_S:.0} s, {:.1} car-seconds abreast, the field spread over {:.0} m {SPREAD_S:.0} s after GO{}", st.early_contacts, st.abreast_s, st.spread, if stand_in_slot.is_some() { format!(", the stand-in made {:+} places by {STAND_IN_S:.0} s", st.stand_in_gain) } else { String::new() });
        println!("       off the grid per car: {:.2} m sideways in the first {SWERVE_S:.0} s, {:.2} of full lock at most in the first {LOCK_S:.0} s", st.swerve / st.cars.max(1) as f32, st.lock / st.cars.max(1) as f32);
        if style == AiStyle::Rivals {
            println!("       attacks {} started, {} completed, {} given up ({})", st.attacks, st.passes, st.aborts, why_line(&st.why, 1.0));
            println!("       defence: {} moves, {} held; {} lapping cars let through; {} switchbacks", st.defends, st.held, st.yields, st.switchbacks);
            println!("       mistakes: {}", slips_line(&st.slips, 1.0));
            println!("       alternative routes taken: {}", st.routes);
        }
        if stand_in_slot.is_some() {
            println!("       {}", stand_in_summary(std::slice::from_ref(&st)));
        }
    }
    if args.iter().any(|a| a == "--sheet") {
        print_sheet(&race);
    }
    Ok(())
}

/// REMASTER (#94): one line per car in finishing order, then the sums and orders checked against the race.
fn print_sheet(race: &Race) {
    let sheet = RaceSheet::build(race);
    let secs = |ms: u32| format!("{}.{:02}", ms / 1000, (ms % 1000) / 10);
    println!("\nSHEET ({} laps): grid>place, led, best (* fastest), then per lap: lap [S1 S2 S3] position", sheet.laps);
    let mut problems = 0;
    for (place, &slot) in sheet.order.iter().enumerate() {
        let c = &sheet.cars[slot];
        let laps: Vec<String> = (0..c.lap_ms.len())
            .map(|k| {
                let sec = c.sector_ms[k].map_or("-".into(), |s| format!("{} {} {}", secs(s[0]), secs(s[1]), secs(s[2])));
                format!("{} [{sec}] P{}", fmt_ms(c.lap_ms[k]), c.pos_at[k + 1])
            })
            .collect();
        let end = c.race_ms.map_or(c.out_lap.map_or("DNF".to_string(), |l| format!("OUT lap {l}")), fmt_ms);
        println!("  P{} slot {slot}: grid {}>{} led {} best {}{}  {end}  | {}", place + 1, c.grid, place + 1, c.led,
            c.best_lap.map_or("-".into(), fmt_ms), if c.fastest { "*" } else { "" }, laps.join("  "));
        // checks: laps add up to the race time, sectors to their lap, the best to the race's, the last place to the finishing order
        let mut bad = Vec::new();
        if c.race_ms.is_some_and(|t| c.lap_ms.iter().sum::<u32>() != t) {
            bad.push("laps do not sum to the race time");
        }
        if c.lap_ms.iter().zip(&c.sector_ms).any(|(l, s)| s.is_some_and(|s| s.iter().sum::<u32>() != *l)) {
            bad.push("sectors do not sum to the lap");
        }
        if c.sector_ms.iter().any(Option::is_none) {
            bad.push("a lap without sector times");
        }
        if c.best_lap != race.racers[slot].progress.best_lap_ms {
            bad.push("best lap differs from Progress");
        }
        if c.race_ms.is_some() && *c.pos_at.last().unwrap() as usize != place + 1 {
            bad.push("last position is not the finishing place");
        }
        for b in bad {
            println!("    PROBLEM: {b}");
            problems += 1;
        }
    }
    let fastest = sheet.cars.iter().filter(|c| c.fastest).count();
    let led: u32 = sheet.cars.iter().map(|c| c.led as u32).sum();
    println!("sheet check: {} ({problems} problems, {fastest} fastest lap(s), {led} laps led of {})", if problems == 0 && fastest == 1 { "OK" } else { "FAILED" }, sheet.laps);
}
