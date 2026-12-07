//! Rain (#744, our design; the original has no weather): where the rain water on the paved road collects and runs, and
//! how full each dip is as a wet race goes on.
//!
//! **The map** (`WaterMap`, built once when a race first turns wet, `Race::set_weather`): the paved road of the
//! collision mesh rasterised into a sparse grid of `WATER_CELL` cells. A grid column holds one cell per road layer, so a
//! bridge deck and the road under it stay apart (as in `Shelter`). A cell's bed is its face's height less a micro-relief
//! from the Remaster puddle noise (`noise`, wet.wgsl's twin), so flat road still gets small puddles. Each side of a cell
//! joins the neighbouring cell of its layer, meets a wall or a bank (the water stays on the road), or is a drain (the
//! ground beyond is lower: the water runs off).
//!
//! A priority flood from the drains inward (Barnes, Lehman, Mulla 2014, "Priority-Flood: An optimal depression-filling
//! and watershed-labeling algorithm for digital elevation models") gives the filled surface: a dip is the cells whose
//! filled height lies above their bed, a basin the connected cells of one dip. Water runs down the filled surface
//! (steepest of the four neighbours; on a flat or in a dip towards the cell the flood came from), which gives each cell
//! the road area draining through it (`acc`: how strong the stream is) and each basin its catchment (open road only:
//! `Shelter::open_at`, covered road catches no rain) and the basin it spills into when full. A road with no drain at all
//! (walls on every side) drains at its lowest cell [design choice: a storm drain].
//!
//! **The level** (`WaterState`): only the water volume of each basin changes, stepped on a fixed `WATER_TICK` from the
//! race clock (`Race::step`): the rain fills a basin by its catchment, a full one spills into the next in spill order
//! (upstream first) or off the road, and once the rain stops the standing water dries away. A wet race starts after
//! `WATER_WARMUP` minutes of rain. Everything depends on the track, the weather and the race clock alone (never on
//! wall-clock time, the cars or a graphics setting), so a replay and every network peer see the same water.
//!
//! APPROX: a basin fills as one level. Two pits inside one dip, apart from each other under a low saddle, fill together
//! instead of the one that catches the rain first; with the micro-relief's saddles of a centimetre or two it does not
//! show.

use crate::world::World;
use glam::{Vec2, Vec3};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

motor_tune::tunable! {
    /// Rain (#744): the size of the water map's cells (m). Smaller finds smaller dips and costs more to build (a
    /// quarter of the size, four times the cells). A race takes it when it first turns wet.
    /// range: 0.25..2
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_CELL: f32 = 0.5;
}

motor_tune::tunable! {
    /// Rain (#744): how deep the micro-relief of the road bed is (m): the Remaster puddle noise lowers the bed by up to
    /// this much, so flat road holds small puddles where the noise is high. A cambered road (2 % across) keeps almost
    /// none at 0.025. A race takes it when it first turns wet.
    /// range: 0..0.1
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_RELIEF: f32 = 0.025;
}

motor_tune::tunable! {
    /// Rain (#744): the size of the micro-relief's blobs (m; the scale of the Remaster's old noise puddles, #201). A race takes it when it
    /// first turns wet.
    /// range: 0.5..20
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_RELIEF_SCALE: f32 = 3.0;
}

motor_tune::tunable! {
    /// Rain (#744): the steepest paved face that counts as road for the water map, as the y of its normal (0.6 = 53°).
    /// A race takes it when it first turns wet.
    /// range: 0.3..0.99
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_MIN_NY: f32 = 0.6;
}

motor_tune::tunable! {
    /// Rain (#744): the largest step in height between two neighbouring cells of one road layer (m). Farther apart they
    /// are separate layers (a deck over a road, a kerb face too steep to be road).
    /// range: 0.05..2
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_STEP: f32 = 0.4;
}

motor_tune::tunable! {
    /// Rain (#744): a cell side with no road beyond is a wall (the water stays) when the collision mesh blocks a
    /// line this high above the bed across to the next cell, else a drain (lower ground: the water runs off).
    /// range: 0.02..1
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_WALL_TEST: f32 = 0.1;
}

motor_tune::tunable! {
    /// Rain (#744): a dip shallower than this when full holds no water (m): the road's float noise, not a puddle.
    /// range: 0..0.05
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_MIN_DIP: f32 = 0.002;
}

motor_tune::tunable! {
    /// Rain (#744): the deepest a puddle gets (m). A dip deeper than this (a walled valley, an underpass) has a gully at
    /// its lowest point that takes the water over this depth [design choice: real roads drain their low points; without
    /// it RedRock's canyon holds a lake 4 m deep]. A race takes it when it first turns wet.
    /// range: 0.02..2
    /// unit: m
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_GULLY: f32 = 0.12;
}

motor_tune::tunable! {
    /// Rain (#744): the water level's step (s of race time). The volumes change this often; the result of a step does
    /// not depend on it while it rains (fill and spill add up the same).
    /// range: 0.05..2
    /// unit: s
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_TICK: f32 = 0.25;
}

motor_tune::tunable! {
    /// Rain (#744): how hard heavy rain falls (mm per hour) [I: real heavy rain is 8-50; kept by the phase 5 tuning].
    /// range: 0..200
    /// unit: mm/h
    /// area: Physics/Wet
    pub WATER_RAIN: f32 = 20.0;
}

motor_tune::tunable! {
    /// Rain (#744): how hard light rain falls (mm per hour) [I: real light rain is under 2.5].
    /// range: 0..200
    /// unit: mm/h
    /// area: Physics/Wet
    pub WATER_LIGHT_RAIN: f32 = 6.0;
}

motor_tune::tunable! {
    /// Rain (#744): once the rain stops, how fast standing water goes (mm of depth per hour over the wet area: drying
    /// and soaking away together) [design choice: far quicker than real, so a puddle shrinks within a race].
    /// range: 0..2000
    /// unit: mm/h
    /// area: Physics/Wet
    pub WATER_DRY: f32 = 60.0;
}

motor_tune::tunable! {
    /// Rain (#744): a wet race starts after this much rain has fallen already (minutes at the race's rain), so its
    /// puddles are formed at the start and still grow during it [I: tuned in phase 5; after 10 minutes most dips were
    /// full from the start and the cars spent too long in water].
    /// range: 0..240
    /// unit: min
    /// applies: restart
    /// area: Physics/Wet
    pub WATER_WARMUP: f32 = 5.0;
}

/// No cell / basin.
const NONE: u32 = u32::MAX;
/// `down` of a cell whose water leaves the road (a drain side, or the storm drain of a road without one).
const OFF: u32 = u32::MAX - 1;
/// Two faces' samples of one column closer than this (m) are one layer (the faces meet there); the higher is kept.
const LAYER_MERGE: f32 = 0.3;
/// The micro-relief's finer noise: its size against `WATER_RELIEF_SCALE` and its share (the Remaster's old noise puddles'
/// 0.7 m and 3 m octaves, mixed 0.25, #201).
const RELIEF_DETAIL: f32 = 0.7 / 3.0;
const RELIEF_MIX: f32 = 0.25;
/// The most times the flood runs again for new gullies (each round drains the dips the last one found too deep).
const GULLY_ROUNDS: u32 = 16;
/// Neighbour order: +x, -x, +z, -z.
const SIDES: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// The rain rate of a weather, m/s of water depth (`WATER_RAIN` / `WATER_LIGHT_RAIN`); 0 dry.
pub fn rain_rate(wet: bool, light: bool) -> f32 {
    let mm_h = if !wet {
        0.0
    } else if light {
        WATER_LIGHT_RAIN.get()
    } else {
        WATER_RAIN.get()
    };
    mm_h.max(0.0) / 3_600_000.0
}

/// One basin: a dip of the road and what drains into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Basin {
    /// the water's height when the basin is full (game y, m): where it spills
    pub level: f32,
    /// its cells, and where their depths when full start in `WaterMap::full_sorted` / `prefix`
    pub cells: u32,
    first: u32,
    /// open road that drains into it (m², `Shelter::open_at`-weighted), its own cells included
    pub catchment: f32,
    /// the water it holds when full (m³)
    pub capacity: f32,
    /// the basin it spills into when full; `None` = off the road
    pub into: Option<u32>,
    /// a cell of it (the deepest), for the reports
    pub at: Vec3,
}

/// What the build found (motorview `--dump`, the measurement of #744).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WaterStats {
    /// paved faces rasterised
    pub faces: u32,
    pub cells: u32,
    /// cells above another of their column (a deck over a road)
    pub upper_layers: u32,
    pub basins: u32,
    /// cell sides that drain off the road / that meet a wall or a bank
    pub drain_sides: u32,
    pub wall_sides: u32,
    /// roads with no drain at all, drained at their lowest cell
    pub sinks: u32,
    /// dips deeper than `WATER_GULLY`, given a gully at their lowest cell
    pub gullies: u32,
    /// the road area (m²) and the water all basins hold when full (m³)
    pub road_m2: f32,
    pub capacity_m3: f32,
    /// the deepest dip when full (m)
    pub deepest: f32,
}

/// The track's water map (see the module): static, built once per track and weather setting.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterMap {
    cell: f32,
    /// grid rows from z index `z0` on: each the range of `ix` / `bed` .. its cells occupy (sorted by x, then y)
    z0: i32,
    rows: Vec<(u32, u32)>,
    ix: Vec<i32>,
    bed: Vec<f32>,
    /// how deep the water stands on the cell when its basin is full (m); 0 outside a basin
    full: Vec<f32>,
    basin: Vec<u32>,
    /// the way the water runs over the cell, a unit (x, z) vector in 1/127ths
    dir: Vec<[i8; 2]>,
    /// the open road that drains through the cell when every dip is full (m²): the stream's strength
    acc: Vec<f32>,
    pub basins: Vec<Basin>,
    /// basins in spill order: one spills only into a later one
    order: Vec<u32>,
    /// per basin (from `Basin::first`): its cells' depths when full, deepest first, and their running sums
    full_sorted: Vec<f32>,
    prefix: Vec<f32>,
    pub stats: WaterStats,
}

/// The water of a running race: the volume in each basin of the track's `WaterMap`. Part of the race's snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaterState {
    volume: Vec<f32>,
    /// how far each basin's water lies under its full level (m)
    drop: Vec<f32>,
    /// the rain falling now (m/s; `rain_rate`)
    rate: f32,
    /// steps of `WATER_TICK` run since the race's init (the countdown included)
    pub ticks: u32,
    /// totals since the reset (m³): rain caught by the basins, spilled off the road, dried away (the mass balance)
    pub rained: f64,
    pub spilled: f64,
    pub dried: f64,
}

/// wet.wgsl `wet_hash_cell`: the lattice value (0..1) of the whole cell `c`, pcg2d. The one CPU copy of the Remaster
/// noise (motorview's `procgen::road` test checks it against the shader's values).
pub fn hash_cell(c: Vec2) -> f32 {
    const M: u32 = 1664525;
    let mut v = [c.x as i32 as u32, c.y as i32 as u32].map(|x| x.wrapping_mul(M).wrapping_add(1013904223));
    for _ in 0..2 {
        v[0] = v[0].wrapping_add(v[1].wrapping_mul(M));
        v[1] = v[1].wrapping_add(v[0].wrapping_mul(M));
        v = v.map(|x| x ^ (x >> 16));
    }
    (v[0] >> 8) as f32 / 16_777_216.0
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// wet.wgsl `wet_noise`: smooth value noise, 0..1
pub fn noise(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let [a, b, c, d] = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE].map(|o| hash_cell(i + o));
    lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y)
}

/// How far the micro-relief lowers the bed at (x, z) (game coordinates, m): the puddle noise of the view-space point
/// (z negated), where the Remaster picture drew its puddles before the water map.
pub fn relief(x: f32, z: f32) -> f32 {
    let (k, xz) = (WATER_RELIEF_SCALE.get().max(0.01), Vec2::new(x, -z));
    let v = lerp(noise(xz / k), noise(xz / (k * RELIEF_DETAIL) + Vec2::new(17.3, 5.1)), RELIEF_MIX);
    WATER_RELIEF.get() * v
}

/// A float as a key that sorts like the float (`total_cmp`).
fn key(v: f32) -> u32 {
    let b = v.to_bits();
    if b >> 31 == 1 {
        !b
    } else {
        b | 0x8000_0000
    }
}

/// The corners of a COL face: where its plane meets two of its edge planes inside all the others.
fn face_corners(col: &motor_data::col::Collision, f: &motor_data::col::Face) -> Vec<Vec3> {
    let p = |v: [f32; 4]| (Vec3::new(v[0], v[1], v[2]).as_dvec3(), v[3] as f64);
    let edges: Vec<(glam::DVec3, f64, f64)> = f
        .edge_slots()
        .filter_map(|e| col.edges.get(((e - 1) & 0x7fff) as usize).map(|&v| (p(v), if e & 0x8000 != 0 { -1.0 } else { 1.0 })))
        .map(|((n, d), s)| (n, d, s))
        .collect();
    let (n0, d0) = p(f.plane);
    let mut out = Vec::new();
    for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            let ((n1, d1, _), (n2, d2, _)) = (edges[i], edges[j]);
            let det = n0.dot(n1.cross(n2));
            if det.abs() < 1e-9 {
                continue;
            }
            let q = -(n1.cross(n2) * d0 + n2.cross(n0) * d1 + n0.cross(n1) * d2) / det;
            if edges.iter().all(|&(n, d, s)| (n.dot(q) + d) * s >= -0.02) {
                out.push(q.as_vec3());
            }
        }
    }
    out
}

/// The paved road of `world` as (x index, z index, bed y) samples of a `cell` grid, one per face over a cell centre,
/// and the faces taken.
fn road_samples(world: &World, cell: f32) -> (Vec<(i32, i32, f32)>, u32) {
    let (min_ny, mut out, mut faces) = (WATER_MIN_NY.get(), Vec::new(), 0);
    for f in &world.col.faces {
        let [nx, ny, nz, d] = f.plane;
        if ny < min_ny || !world.materials.get(world.material_of(f.material)).is_some_and(|m| m.paved) {
            continue;
        }
        let corners = face_corners(&world.col, f);
        if corners.len() < 3 {
            continue;
        }
        faces += 1;
        let (lo, hi) = corners.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), c| (lo.min(Vec2::new(c.x, c.z)), hi.max(Vec2::new(c.x, c.z))));
        let (x0, x1) = ((lo.x / cell - 0.5).ceil() as i32, (hi.x / cell - 0.5).floor() as i32);
        let (z0, z1) = ((lo.y / cell - 0.5).ceil() as i32, (hi.y / cell - 0.5).floor() as i32);
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                let (x, z) = ((ix as f32 + 0.5) * cell, (iz as f32 + 0.5) * cell);
                let y = -(nx * x + nz * z + d) / ny;
                if world.col.inside(f, [x, y, z]) {
                    out.push((ix, iz, y));
                }
            }
        }
    }
    (out, faces)
}

/// One priority flood (`WaterMap::from_samples`): the filled surface, the cell each was reached from, the order the
/// cells were taken in (`pop`: each cell's place in `popped`) and the roads given a storm drain (`sinks`).
struct Flood {
    filled: Vec<f32>,
    parent: Vec<u32>,
    pop: Vec<u32>,
    popped: Vec<u32>,
    sinks: u32,
}

/// The priority flood from the `drain` cells (at their bed) and the `gully` cells (`depth` over theirs); a road the
/// flood does not reach drains at its lowest cell (`by_bed` order), which becomes a drain.
fn flood(bed: &[f32], nb: &[[u32; 4]], drain: &mut [bool], gully: &[u32], depth: f32, by_bed: &[u32]) -> Flood {
    let n = bed.len();
    let mut filled = bed.to_vec();
    let (mut parent, mut seen, mut pop) = (vec![NONE; n], vec![false; n], vec![0u32; n]);
    let mut popped: Vec<u32> = Vec::with_capacity(n);
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
    for i in (0..n).filter(|&i| drain[i]) {
        seen[i] = true;
        heap.push(Reverse((key(filled[i]), i as u32)));
    }
    for &g in gully {
        let g = g as usize;
        if !seen[g] {
            seen[g] = true;
            filled[g] = bed[g] + depth;
            heap.push(Reverse((key(filled[g]), g as u32)));
        }
    }
    let (mut next_sink, mut sinks) = (0, 0);
    loop {
        while let Some(Reverse((_, i))) = heap.pop() {
            pop[i as usize] = popped.len() as u32;
            popped.push(i);
            for &j in &nb[i as usize] {
                if j != NONE && !seen[j as usize] {
                    let j = j as usize;
                    seen[j] = true;
                    filled[j] = filled[j].max(filled[i as usize]);
                    parent[j] = i;
                    heap.push(Reverse((key(filled[j]), j as u32)));
                }
            }
        }
        while next_sink < n && seen[by_bed[next_sink] as usize] {
            next_sink += 1;
        }
        let Some(&s) = by_bed.get(next_sink) else { break };
        seen[s as usize] = true;
        drain[s as usize] = true;
        sinks += 1;
        heap.push(Reverse((key(bed[s as usize]), s)));
    }
    Flood { filled, parent, pop, popped, sinks }
}

/// The lowest cell (by bed, then index) of every dip of `filled` deeper than `depth`: the connected cells under water
/// at one level.
fn too_deep(bed: &[f32], filled: &[f32], nb: &[[u32; 4]], depth: f32) -> Vec<u32> {
    let n = bed.len();
    let (mut done, mut out, mut stack) = (vec![false; n], Vec::new(), Vec::new());
    for s in 0..n {
        if done[s] || filled[s] <= bed[s] {
            continue;
        }
        let level = filled[s].to_bits();
        done[s] = true;
        stack.push(s);
        let mut low = s;
        while let Some(c) = stack.pop() {
            if (bed[c], c) < (bed[low], low) {
                low = c;
            }
            for &j in &nb[c] {
                let j = j as usize;
                if j != NONE as usize && !done[j] && filled[j] > bed[j] && filled[j].to_bits() == level {
                    done[j] = true;
                    stack.push(j);
                }
            }
        }
        if filled[low] - bed[low] > depth * 1.001 {
            out.push(low as u32);
        }
    }
    out
}

impl WaterMap {
    /// The map of a world's paved road (see the module). Deterministic: the same track and tunables give the same map,
    /// bit for bit.
    pub fn build(world: &World) -> WaterMap {
        let t0 = std::time::Instant::now();
        let cell = WATER_CELL.get().max(0.05);
        let (mut samples, faces) = road_samples(world, cell);
        for s in &mut samples {
            s.2 -= relief((s.0 as f32 + 0.5) * cell, (s.1 as f32 + 0.5) * cell);
        }
        let mut m = WaterMap::from_samples(cell, samples, |a, b| world.raycast(a, b).is_some(), |p| world.shelter.open_at(p));
        m.stats.faces = faces;
        log::info!(target: "phys", "water map: {} cells, {} basins, {} drain sides, built in {:.0} ms", m.stats.cells, m.stats.basins, m.stats.drain_sides, t0.elapsed().as_secs_f64() * 1000.0);
        m
    }

    /// The map of bed samples (x index, z index, bed y) on a `cell` grid. `wall(a, b)`: whether something solid stands
    /// across the line `a -> b` (a cell side without road beyond); `open(p)`: how open to the sky the road at `p` is.
    pub fn from_samples(cell: f32, mut samples: Vec<(i32, i32, f32)>, wall: impl Fn(Vec3, Vec3) -> bool, open: impl Fn(Vec3) -> f32) -> WaterMap {
        // cells: sorted by row, x, height; a column's samples closer than LAYER_MERGE are one layer (the highest)
        samples.sort_by(|a, b| (a.1, a.0).cmp(&(b.1, b.0)).then(a.2.total_cmp(&b.2)));
        let mut cells: Vec<(i32, i32, f32)> = Vec::with_capacity(samples.len());
        for s in samples {
            match cells.last_mut() {
                Some(l) if (l.0, l.1) == (s.0, s.1) && s.2 - l.2 < LAYER_MERGE => l.2 = s.2,
                _ => cells.push(s),
            }
        }
        let n = cells.len();
        let mut m = WaterMap {
            cell,
            z0: cells.first().map_or(0, |c| c.1),
            rows: Vec::new(),
            ix: cells.iter().map(|c| c.0).collect(),
            bed: cells.iter().map(|c| c.2).collect(),
            full: vec![0.0; n],
            basin: vec![NONE; n],
            dir: vec![[0; 2]; n],
            acc: vec![0.0; n],
            basins: Vec::new(),
            order: Vec::new(),
            full_sorted: Vec::new(),
            prefix: Vec::new(),
            stats: WaterStats { cells: n as u32, ..Default::default() },
        };
        let rows = cells.last().map_or(0, |c| (c.1 - m.z0 + 1) as usize);
        m.rows = vec![(0, 0); rows];
        let mut i = 0;
        while i < n {
            let (z, s) = (cells[i].1, i);
            while i < n && cells[i].1 == z {
                i += 1;
            }
            m.rows[(z - m.z0) as usize] = (s as u32, i as u32);
        }
        // a row without cells is the empty range where the next starts, so the rows' ends never go down
        let mut end = 0;
        for r in &mut m.rows {
            if r.0 == r.1 {
                *r = (end, end);
            } else {
                end = r.1;
            }
        }
        for k in 1..n {
            if (cells[k].0, cells[k].1) == (cells[k - 1].0, cells[k - 1].1) {
                m.stats.upper_layers += 1;
            }
        }
        m.stats.road_m2 = n as f32 * cell * cell;

        // the four sides of each cell: a neighbour of its layer, a wall, or a drain
        let step = WATER_STEP.get();
        let mut nb = vec![[NONE; 4]; n];
        let mut drain = vec![false; n];
        for (i, &(x, z, y)) in cells.iter().enumerate() {
            for (k, &(dx, dz)) in SIDES.iter().enumerate() {
                if let Some(j) = m.layer(x + dx, z + dz, y, step) {
                    nb[i][k] = j as u32;
                    continue;
                }
                let a = Vec3::new((x as f32 + 0.5) * cell, y + WATER_WALL_TEST.get(), (z as f32 + 0.5) * cell);
                if wall(a, a + Vec3::new(dx as f32, 0.0, dz as f32) * cell) {
                    m.stats.wall_sides += 1;
                } else {
                    m.stats.drain_sides += 1;
                    drain[i] = true;
                }
            }
        }

        // priority flood from the drains (ties by cell index); a road with no drain drains at its lowest cell. A dip
        // deeper than WATER_GULLY gets a gully at its lowest cell (an overflow WATER_GULLY over its bed) and the flood runs
        // again, until no dip is deeper
        let mut by_bed: Vec<u32> = (0..n as u32).collect();
        by_bed.sort_by(|&a, &b| m.bed[a as usize].total_cmp(&m.bed[b as usize]).then(a.cmp(&b)));
        let gully_depth = WATER_GULLY.get().max(0.001);
        let mut gully: Vec<u32> = Vec::new();
        let mut round = 0;
        let fl = loop {
            let fl = flood(&m.bed, &nb, &mut drain, &gully, gully_depth, &by_bed);
            m.stats.sinks += fl.sinks;
            let deep = too_deep(&m.bed, &fl.filled, &nb, gully_depth);
            round += 1;
            if deep.is_empty() || round == GULLY_ROUNDS {
                break fl;
            }
            gully.extend(deep);
        };
        m.stats.gullies = gully.len() as u32;
        let Flood { filled, parent, pop, popped, .. } = fl;
        let mut off = drain.clone();
        for &g in &gully {
            off[g as usize] = true;
        }

        // where the water runs: off the road at a drain, else the lowest neighbour below on the filled surface, else
        // (a flat, a dip) towards the cell the flood came from
        let mut down = vec![OFF; n];
        for i in 0..n {
            if off[i] {
                continue;
            }
            let lower = nb[i].iter().filter(|&&j| j != NONE && filled[j as usize] < filled[i]).min_by(|&&a, &&b| filled[a as usize].total_cmp(&filled[b as usize]).then(a.cmp(&b)));
            down[i] = lower.copied().unwrap_or(parent[i]);
        }
        for i in 0..n {
            let (x, z) = (cells[i].0, cells[i].1);
            // the slope of the filled surface by its neighbours (one-sided at an edge)
            let f = |k: usize| (nb[i][k] != NONE).then(|| filled[nb[i][k] as usize]);
            let diff = |p: Option<f32>, q: Option<f32>| match (p, q) {
                (Some(p), Some(q)) => (p - q) / (2.0 * cell),
                (Some(p), None) => (p - filled[i]) / cell,
                (None, Some(q)) => (filled[i] - q) / cell,
                (None, None) => 0.0,
            };
            let g = Vec2::new(diff(f(0), f(1)), diff(f(2), f(3)));
            let d = if g.length() > 1e-4 {
                -g.normalize()
            } else if down[i] != OFF {
                let j = down[i] as usize;
                Vec2::new((cells[j].0 - x) as f32, (cells[j].1 - z) as f32).normalize_or_zero()
            } else {
                // off the road through its first drain side
                (0..4).find(|&k| nb[i][k] == NONE).map_or(Vec2::ZERO, |k| Vec2::new(SIDES[k].0 as f32, SIDES[k].1 as f32))
            };
            m.dir[i] = [(d.x * 127.0).round() as i8, (d.y * 127.0).round() as i8];
        }

        // basins: the connected cells under water when full, one level each; a dip shallower than WATER_MIN_DIP is none
        let min_dip = WATER_MIN_DIP.get();
        let mut nbasin = 0u32;
        let mut stack = Vec::new();
        let mut members: Vec<u32> = Vec::new();
        for s in 0..n {
            if m.basin[s] != NONE || filled[s] <= m.bed[s] {
                continue;
            }
            let level = filled[s];
            m.basin[s] = nbasin;
            stack.push(s as u32);
            members.clear();
            while let Some(c) = stack.pop() {
                members.push(c);
                for &j in &nb[c as usize] {
                    if j != NONE && m.basin[j as usize] == NONE && filled[j as usize] > m.bed[j as usize] && filled[j as usize].to_bits() == level.to_bits() {
                        m.basin[j as usize] = nbasin;
                        stack.push(j);
                    }
                }
            }
            let deepest = members.iter().map(|&c| level - m.bed[c as usize]).fold(0.0f32, f32::max);
            if deepest < min_dip {
                for &c in &members {
                    m.basin[c as usize] = OFF;
                }
                continue;
            }
            members.sort_unstable();
            let mut depths: Vec<f32> = members.iter().map(|&c| level - m.bed[c as usize]).collect();
            depths.sort_by(|a, b| b.total_cmp(a));
            let first = m.full_sorted.len() as u32;
            let mut sum = 0.0f32;
            for &d in &depths {
                sum += d;
                m.full_sorted.push(d);
                m.prefix.push(sum);
            }
            let low = *members.iter().min_by(|&&a, &&b| m.bed[a as usize].total_cmp(&m.bed[b as usize]).then(a.cmp(&b))).unwrap_or(&members[0]) as usize;
            m.basins.push(Basin {
                level,
                cells: members.len() as u32,
                first,
                catchment: 0.0,
                capacity: sum * cell * cell,
                into: None,
                at: Vec3::new((cells[low].0 as f32 + 0.5) * cell, m.bed[low], (cells[low].1 as f32 + 0.5) * cell),
            });
            for &c in &members {
                m.full[c as usize] = level - m.bed[c as usize];
            }
            nbasin += 1;
        }
        for b in &mut m.basin {
            if *b == OFF {
                *b = NONE;
            }
        }

        // the rain on each cell, carried downstream (upstream cells were popped later): `acc` through everything,
        // a basin's catchment up to it
        let rain: Vec<f32> = (0..n).map(|i| cell * cell * open(m.centre(i)).clamp(0.0, 1.0)).collect();
        let mut run = rain.clone();
        m.acc.copy_from_slice(&rain);
        let mut catchment = vec![0.0f32; m.basins.len()];
        for &i in popped.iter().rev() {
            let i = i as usize;
            if down[i] != OFF {
                let a = m.acc[i];
                m.acc[down[i] as usize] += a;
            }
            if m.basin[i] != NONE {
                catchment[m.basin[i] as usize] += run[i];
            } else if down[i] != OFF {
                let r = run[i];
                run[down[i] as usize] += r;
            }
        }
        for (b, c) in m.basins.iter_mut().zip(catchment) {
            b.catchment = c;
        }

        // where a full basin spills: the first basin downstream of its outlet (the exit popped first), or off the road
        let mut reach = vec![NONE; n];
        for &i in &popped {
            let i = i as usize;
            if down[i] != OFF {
                let d = down[i] as usize;
                reach[i] = if m.basin[d] != NONE { m.basin[d] } else { reach[d] };
            }
        }
        let mut exit = vec![(u32::MAX, NONE); m.basins.len()];
        for i in 0..n {
            let b = m.basin[i];
            if b == NONE {
                continue;
            }
            if down[i] == OFF {
                // a gully: the basin overflows off the road there
                if pop[i] < exit[b as usize].0 {
                    exit[b as usize] = (pop[i], NONE);
                }
                continue;
            }
            if m.basin[down[i] as usize] == b {
                continue;
            }
            let d = down[i] as usize;
            let to = if m.basin[d] != NONE { m.basin[d] } else { reach[d] };
            if pop[d] < exit[b as usize].0 {
                exit[b as usize] = (pop[d], to);
            }
        }
        for (b, &(_, to)) in m.basins.iter_mut().zip(&exit) {
            b.into = (to != NONE).then_some(to);
        }
        m.order = (0..m.basins.len() as u32).collect();
        m.order.sort_by_key(|&b| (Reverse(exit[b as usize].0), b));
        m.stats.basins = m.basins.len() as u32;
        m.stats.capacity_m3 = m.basins.iter().map(|b| b.capacity).sum();
        m.stats.deepest = m.full.iter().copied().fold(0.0, f32::max);
        m
    }

    /// The cell of column (x, z) nearest the height `y`, within `reach`.
    fn layer(&self, x: i32, z: i32, y: f32, reach: f32) -> Option<usize> {
        let r = self.rows.get(usize::try_from(z - self.z0).ok()?)?;
        let (s, e) = (r.0 as usize, r.1 as usize);
        let row = &self.ix[s..e];
        let a = s + row.partition_point(|&v| v < x);
        let b = s + row.partition_point(|&v| v <= x);
        (a..b).map(|i| (i, (self.bed[i] - y).abs())).filter(|&(_, d)| d <= reach).min_by(|p, q| p.1.total_cmp(&q.1)).map(|(i, _)| i)
    }

    /// The centre of cell `i` on its bed (game coordinates).
    fn centre(&self, i: usize) -> Vec3 {
        let z = self.z0 + self.rows.partition_point(|r| r.1 as usize <= i) as i32;
        Vec3::new((self.ix[i] as f32 + 0.5) * self.cell, self.bed[i], (z as f32 + 0.5) * self.cell)
    }

    /// The cell at `p` (game coordinates): the column under it, its layer nearest `p.y` within `Shelter`'s reach.
    fn cell_at(&self, p: Vec3) -> Option<usize> {
        let (x, z) = ((p.x / self.cell).floor() as i32, (p.z / self.cell).floor() as i32);
        self.layer(x, z, p.y, crate::shelter::LAYER_REACH)
    }

    pub fn cell_size(&self) -> f32 {
        self.cell
    }

    /// The level of a basin as its drop under the full level (m) for a volume (m³), and how many of its cells are wet.
    fn drop_for(&self, b: usize, v: f32) -> (f32, usize) {
        let bs = &self.basins[b];
        let (first, n, a) = (bs.first as usize, bs.cells as usize, self.cell * self.cell);
        let d = &self.full_sorted[first..first + n];
        let p = &self.prefix[first..first + n];
        if v <= 0.0 {
            return (d[0], 0);
        }
        if v >= bs.capacity {
            return (0.0, n);
        }
        // the volume when the level reaches the bed of cell k (cells 0..k wet): a (P_k - k D_k), rising with k
        let at = |k: usize| {
            let pk = if k == 0 { 0.0 } else { p[k - 1] };
            let dk = if k == n { 0.0 } else { d[k] };
            a * (pk - k as f32 * dk)
        };
        let (mut lo, mut hi) = (0usize, n);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if at(mid) < v {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let wet = (lo + 1).min(n);
        (((p[wet - 1] - v / a) / wet as f32).clamp(0.0, d[0]), wet)
    }

    /// An empty road at the race's init (`ticks` steps already gone: a race that turns wet in the middle starts there).
    pub fn empty_state(&self, ticks: u32) -> WaterState {
        let drop = (0..self.basins.len()).map(|b| self.drop_for(b, 0.0).0).collect();
        WaterState { volume: vec![0.0; self.basins.len()], drop, ticks, ..Default::default() }
    }

    /// `WATER_WARMUP` minutes of rain at `rate` fallen on an empty road: a wet race's water at its init.
    pub fn warm_state(&self, rate: f32) -> WaterState {
        let mut s = self.empty_state(0);
        if rate > 0.0 {
            self.step(&mut s, rate, WATER_WARMUP.get().max(0.0) * 60.0);
            (s.rained, s.spilled, s.dried) = (0.0, 0.0, 0.0);
        }
        s
    }

    /// `dt` seconds of rain at `rate` (m/s): the basins fill by their catchment and spill when full, upstream first;
    /// without rain the standing water dries at `WATER_DRY`.
    pub fn step(&self, s: &mut WaterState, rate: f32, dt: f32) {
        if s.volume.len() != self.basins.len() {
            *s = self.empty_state(s.ticks);
        }
        s.rate = rate;
        if rate > 0.0 {
            for (v, b) in s.volume.iter_mut().zip(&self.basins) {
                let add = rate * b.catchment * dt;
                *v += add;
                s.rained += add as f64;
            }
        } else {
            let dry = WATER_DRY.get().max(0.0) / 3_600_000.0 * dt * self.cell * self.cell;
            for b in 0..self.basins.len() {
                if s.volume[b] > 0.0 {
                    let wet = self.drop_for(b, s.volume[b]).1;
                    let lose = (dry * wet as f32).min(s.volume[b]);
                    s.volume[b] -= lose;
                    s.dried += lose as f64;
                }
            }
        }
        for &b in &self.order {
            let (b, cap) = (b as usize, self.basins[b as usize].capacity);
            if s.volume[b] > cap {
                let over = s.volume[b] - cap;
                s.volume[b] = cap;
                match self.basins[b].into {
                    Some(t) => s.volume[t as usize] += over,
                    None => s.spilled += over as f64,
                }
            }
        }
        for b in 0..self.basins.len() {
            s.drop[b] = self.drop_for(b, s.volume[b]).0;
        }
    }

    fn depth_of(&self, s: &WaterState, i: usize) -> f32 {
        let b = self.basin[i];
        if b == NONE {
            return 0.0;
        }
        s.drop.get(b as usize).map_or(0.0, |&d| (self.full[i] - d).max(0.0))
    }

    /// How deep the water stands on the road at `p` (game coordinates, a wheel's contact point; m): bilinear over the
    /// four cells round `p`, each the layer nearest `p.y` (none = 0). Exactly 0.0 where none of them holds water.
    pub fn depth_at(&self, s: &WaterState, p: Vec3) -> f32 {
        let (u, w) = (p.x / self.cell - 0.5, p.z / self.cell - 0.5);
        let (fx, fz) = (u.floor(), w.floor());
        let (tx, tz) = (u - fx, w - fz);
        let c = |dx: i32, dz: i32| {
            let (x, z) = (fx as i32 + dx, fz as i32 + dz);
            self.layer(x, z, p.y, crate::shelter::LAYER_REACH).map_or(0.0, |i| self.depth_of(s, i))
        };
        let (c00, c10, c01, c11) = (c(0, 0), c(1, 0), c(0, 1), c(1, 1));
        if c00 == 0.0 && c10 == 0.0 && c01 == 0.0 && c11 == 0.0 {
            return 0.0;
        }
        let a = c00 + (c10 - c00) * tx;
        let b = c01 + (c11 - c01) * tx;
        a + (b - a) * tz
    }

    /// The water running over the road at `p`: the way it runs (a unit (x, z) vector, zero off the map) and how much
    /// (m³/s: the rain falling now on the open road that drains through there, every dip taken as full).
    pub fn flow_at(&self, s: &WaterState, p: Vec3) -> (Vec2, f32) {
        match self.cell_at(p) {
            Some(i) => (Vec2::new(self.dir[i][0] as f32, self.dir[i][1] as f32) / 127.0, s.rate * self.acc[i]),
            None => (Vec2::ZERO, 0.0),
        }
    }

    /// Every cell: its centre on the bed, the water's depth there, its flow direction and the road area draining
    /// through it (m²) (the debug view).
    pub fn cells<'a>(&'a self, s: &'a WaterState) -> impl Iterator<Item = (Vec3, f32, Vec2, f32)> + 'a {
        let mut z = self.z0;
        let mut row = 0usize;
        (0..self.bed.len()).map(move |i| {
            while self.rows[row].1 as usize <= i {
                row += 1;
                z += 1;
            }
            let p = Vec3::new((self.ix[i] as f32 + 0.5) * self.cell, self.bed[i], (z as f32 + 0.5) * self.cell);
            (p, self.depth_of(s, i), Vec2::new(self.dir[i][0] as f32, self.dir[i][1] as f32) / 127.0, self.acc[i])
        })
    }

    /// The cells of the grid columns `ix0 .. ix0 + n` by rows `iz0 .. iz0 + n` (cell indices, game x and z), one per
    /// column: the layer whose bed is nearest `y` (the Remaster wet road's window, #744 phase 2). Calls `f` with the
    /// column's offset in the window (x, z), its bed, its basin (`None` outside one), its flow direction (a unit (x, z)
    /// vector in 1/127ths) and the road area draining through it (m², `flow_at`).
    pub fn window(&self, ix0: i32, iz0: i32, n: u32, y: f32, mut f: impl FnMut(u32, u32, f32, Option<u32>, [i8; 2], f32)) {
        let (n, last) = (n as i32, ix0.saturating_add(n as i32));
        for dz in 0..n {
            let Some(&(s, e)) = usize::try_from(iz0 + dz - self.z0).ok().and_then(|r| self.rows.get(r)) else { continue };
            let (s, e) = (s as usize, e as usize);
            let mut i = s + self.ix[s..e].partition_point(|&v| v < ix0);
            while i < e && self.ix[i] < last {
                // the column's layers lie together (sorted by x, then y): the one nearest `y`
                let x = self.ix[i];
                let mut best = i;
                while i < e && self.ix[i] == x {
                    if (self.bed[i] - y).abs() < (self.bed[best] - y).abs() {
                        best = i;
                    }
                    i += 1;
                }
                let basin = (self.basin[best] != NONE).then_some(self.basin[best]);
                f((x - ix0) as u32, dz as u32, self.bed[best], basin, self.dir[best], self.acc[best]);
            }
        }
    }

    /// The share of the road with at least `min` m of water standing on it (0..1).
    pub fn wet_share(&self, s: &WaterState, min: f32) -> f32 {
        if self.bed.is_empty() {
            return 0.0;
        }
        (0..self.bed.len()).filter(|&i| self.depth_of(s, i) >= min).count() as f32 / self.bed.len() as f32
    }
}

impl WaterState {
    /// The water held by all basins (m³).
    pub fn stored(&self) -> f64 {
        self.volume.iter().map(|&v| v as f64).sum()
    }

    /// The water in basin `b` (m³).
    pub fn volume(&self, b: usize) -> f32 {
        self.volume.get(b).copied().unwrap_or(0.0)
    }

    /// The rain falling now (m/s).
    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// How far each basin's water lies under its full level (m): basin `b`'s water stands at `Basin::level - drops()[b]`
    /// (the Remaster wet road's levels, #744 phase 2). Empty before the first step of a map.
    pub fn drops(&self) -> &[f32] {
        &self.drop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: f32 = 0.5;

    /// A `w` x `h` cell patch with the bed `f(x, z)` (metres from the patch's corner), drains on every edge.
    fn patch(w: i32, h: i32, f: impl Fn(f32, f32) -> f32) -> Vec<(i32, i32, f32)> {
        (0..h).flat_map(|z| (0..w).map(move |x| (x, z))).map(|(x, z)| (x, z, f((x as f32 + 0.5) * C, (z as f32 + 0.5) * C))).collect()
    }

    fn open_map(s: Vec<(i32, i32, f32)>) -> WaterMap {
        WaterMap::from_samples(C, s, |_, _| false, |_| 1.0)
    }

    /// A walled patch: no side drains (the lowest cell is the storm drain).
    fn walled_map(s: Vec<(i32, i32, f32)>) -> WaterMap {
        WaterMap::from_samples(C, s, |_, _| true, |_| 1.0)
    }

    /// A bowl of radius `r` (m) and depth `d` at `c`, on flat ground.
    fn bowl(c: Vec2, r: f32, d: f32) -> impl Fn(f32, f32) -> f32 {
        move |x, z| -d * (1.0 - (Vec2::new(x, z) - c).length_squared() / (r * r)).max(0.0)
    }

    #[test]
    fn a_flat_plane_holds_no_water_and_drains() {
        let m = open_map(patch(20, 20, |_, _| 0.0));
        assert_eq!((m.stats.cells, m.stats.basins, m.stats.sinks), (400, 0, 0));
        let mut s = m.warm_state(rain_rate(true, false));
        m.step(&mut s, rain_rate(true, false), 10.0);
        assert_eq!(m.depth_at(&s, Vec3::new(5.0, 0.0, 5.0)), 0.0);
        // a film runs everywhere: every cell drains some road
        let (_, q) = m.flow_at(&s, Vec3::new(5.0, 0.0, 5.0));
        assert!(q > 0.0);
    }

    #[test]
    fn a_slope_drains_downhill() {
        // 5 % down towards -x, walls along z so it runs along x only
        let m = WaterMap::from_samples(C, patch(40, 6, |x, _| 0.05 * x), |a, b| b.z != a.z || b.x > a.x, |_| 1.0);
        assert_eq!(m.stats.basins, 0);
        let s = m.empty_state(0);
        let (d, _) = m.flow_at(&s, Vec3::new(10.0, 0.5, 1.5));
        assert!(d.x < -0.99, "{d}");
        // the stream grows downhill: the cells near the low edge drain the whole slope above them
        let acc = |x: f32| m.cells(&s).filter(|c| (c.0.x - x).abs() < 0.01).map(|c| c.3).sum::<f32>();
        assert!(acc(0.25) > 5.0 * acc(17.25), "{} {}", acc(0.25), acc(17.25));
    }

    #[test]
    fn a_bowl_fills_and_spills_to_its_neighbour() {
        // a strip 6 m wide with walls along it, draining only at its +x end: a bowl on a terrace 0.2 m up, then road
        // falling gently to the end with a second bowl across it. The terrace's bowl spills down into the other one.
        let hi = bowl(Vec2::new(5.0, 3.0), 3.0, 0.1);
        let lo = bowl(Vec2::new(15.0, 3.0), 3.0, 0.1);
        let ground = move |x: f32, z: f32| if x < 10.0 { 0.2 + hi(x, z) } else { 0.02 * (20.0 - x) / 10.0 + lo(x, z) };
        let m = WaterMap::from_samples(C, patch(40, 12, ground), |a, b| b.x <= a.x, |_| 1.0);
        assert_eq!((m.stats.basins, m.stats.sinks), (2, 0), "{:?}", m.basins);
        let up = m.basins.iter().position(|b| b.level > 0.1).unwrap();
        let down = 1 - up;
        assert_eq!((m.basins[up].into, m.basins[down].into), (Some(down as u32), None));
        // the order spills the upper basin first
        assert_eq!(m.order, vec![up as u32, down as u32]);
        let mut s = m.empty_state(0);
        let rate = 1e-3;
        // fill the upper one past full: it holds its capacity, the rest goes down
        let need = m.basins[up].capacity / (rate * m.basins[up].catchment);
        m.step(&mut s, rate, need * 1.5);
        assert_eq!(s.volume(up), m.basins[up].capacity);
        assert!(s.volume(down) > rate * m.basins[down].catchment * need * 1.5 || s.volume(down) == m.basins[down].capacity);
        let centre = Vec3::new(5.0, 0.2 - 0.1, 3.0);
        assert!((m.depth_at(&s, centre) - 0.1).abs() < 0.01, "{}", m.depth_at(&s, centre));
        // half the capacity stands lower than full (a paraboloid: 1/sqrt 2 of the depth), and higher than nothing
        let mut h = m.empty_state(0);
        m.step(&mut h, rate, need * 0.5);
        let d = m.depth_at(&h, centre);
        assert!(d > 0.05 && d < 0.09, "{d}");
        // dries out once the rain stops
        for _ in 0..2000 {
            m.step(&mut h, 0.0, 60.0);
        }
        assert_eq!(m.depth_at(&h, centre), 0.0);
    }

    #[test]
    fn the_water_adds_up() {
        let m = open_map(patch(60, 30, |x, z| 0.01 * x + bowl(Vec2::new(8.0, 7.0), 4.0, 0.08)(x, z) + bowl(Vec2::new(20.0, 7.0), 3.0, 0.05)(x, z)));
        assert!(m.stats.basins >= 2);
        let mut s = m.empty_state(0);
        let rate = rain_rate(true, false) * 50.0;
        for _ in 0..4000 {
            m.step(&mut s, rate, 0.25);
        }
        for _ in 0..400 {
            m.step(&mut s, 0.0, 5.0);
        }
        let (stored, total) = (s.stored(), s.rained);
        assert!(s.spilled > 0.0 && s.dried > 0.0 && total > 0.0);
        assert!(((stored + s.spilled + s.dried) - total).abs() < 1e-4 * total, "{stored} + {} + {} != {total}", s.spilled, s.dried);
        // a catchment never exceeds the road
        let sum: f32 = m.basins.iter().map(|b| b.catchment).sum();
        assert!(sum <= m.stats.road_m2 * 1.0001);
    }

    #[test]
    fn two_builds_are_equal_bit_for_bit() {
        let f = |x: f32, z: f32| 0.02 * (x * 0.7).sin() + 0.015 * (z * 1.3).cos() + 0.003 * x;
        let (a, b) = (open_map(patch(50, 50, f)), open_map(patch(50, 50, f)));
        assert_eq!(a, b);
        // the samples' order does not matter
        let mut rev = patch(50, 50, f);
        rev.reverse();
        assert_eq!(open_map(rev), a);
        let (mut sa, mut sb) = (a.warm_state(1e-5), b.warm_state(1e-5));
        a.step(&mut sa, 1e-5, 0.25);
        b.step(&mut sb, 1e-5, 0.25);
        assert_eq!(sa, sb);
    }

    #[test]
    fn layers_stay_apart() {
        // a road at 0 with a bowl, and a flat deck 6 m over half of it
        let mut s = patch(20, 20, bowl(Vec2::new(5.0, 5.0), 3.0, 0.1));
        s.extend(patch(10, 20, |_, _| 6.0));
        let m = open_map(s);
        assert_eq!((m.stats.cells, m.stats.upper_layers), (600, 200));
        assert_eq!(m.stats.basins, 1);
        let mut w = m.empty_state(0);
        m.step(&mut w, 1e-3, 1e5);
        // the road under the deck holds the bowl's water; the deck over it is dry
        assert!(m.depth_at(&w, Vec3::new(5.0, -0.1, 5.0)) > 0.05);
        assert_eq!(m.depth_at(&w, Vec3::new(5.0, 6.0, 5.0)), 0.0);
        // the deck's cells join only each other
        let deck: Vec<_> = m.cells(&w).filter(|c| c.0.y > 5.0).collect();
        assert_eq!(deck.len(), 200);
        // #744 phase 2: a window takes per column the layer nearest its height, and only the columns inside it
        for (y, deck_cols) in [(6.0, 8 * 12), (0.0, 0)] {
            let mut seen = 0;
            let mut on_deck = 0;
            m.window(2, 4, 12, y, |x, z, bed, basin, _, _| {
                assert!(x < 12 && z < 12);
                seen += 1;
                if bed > 5.0 {
                    on_deck += 1;
                    assert!(basin.is_none());
                }
            });
            assert_eq!((seen, on_deck), (144, deck_cols), "window at y {y}");
        }
        let level = m.basins[0].level - w.drops()[0];
        assert!((m.depth_at(&w, Vec3::new(5.25, -0.1, 5.25)) - (level - m.basins[0].at.y)).abs() < 0.02);
    }

    #[test]
    fn a_deep_dip_fills_only_to_its_gully() {
        let m = open_map(patch(20, 20, bowl(Vec2::new(5.0, 5.0), 4.0, 1.0)));
        assert_eq!((m.stats.basins, m.stats.gullies), (1, 1));
        let b = &m.basins[0];
        assert!((b.level - (b.at.y + WATER_GULLY.get())).abs() < 1e-5 && b.into.is_none(), "{b:?}");
        assert!((m.stats.deepest - WATER_GULLY.get()).abs() < 1e-5);
        // full, it stands at the gully's depth at the bottom and overflows off the road
        let mut s = m.empty_state(0);
        m.step(&mut s, 1e-3, 1e5);
        assert!((m.depth_at(&s, b.at) - WATER_GULLY.get()).abs() < 0.01);
        assert!(s.spilled > 0.0);
    }

    #[test]
    fn a_walled_road_drains_at_its_lowest_cell() {
        let m = walled_map(patch(10, 10, |x, z| 0.01 * (x + z)));
        assert_eq!((m.stats.sinks, m.stats.drain_sides, m.stats.basins), (1, 0, 0));
    }

    #[test]
    fn the_puddle_noise_is_the_shaders() {
        for (c, want) in [((0.0, 0.0), 0.097_231_924), ((1.0, 0.0), 0.616_393_15), ((-3.0, 7.0), 0.966_399_2), ((12345.0, -678.0), 0.538_717_15)] {
            assert_eq!(hash_cell(Vec2::new(c.0, c.1)), want, "{c:?}");
        }
        assert!((0..100).all(|i| (0.0..=WATER_RELIEF.get()).contains(&relief(i as f32 * 0.37, i as f32 * -1.1))));
    }
}

