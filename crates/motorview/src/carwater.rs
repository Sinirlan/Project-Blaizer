//! REMASTER rain, #770 phase 3 [design choice]: single water drops running over a car's body, simulated on the CPU.
//! Look-only and deterministic, by the rule of `grime::Lens`: Watcom's LCG, fixed 1/30 s substeps, nothing of it reaches the
//! sim, recordings or rewinds, and a restart, seek or jump clears it. `--debug carwater` shows it as lines.
//!
//! A car's body mesh is flattened into five orthographic charts (`Charts`: right, left, top, front, rear, in the order of
//! `grime::FACES`), 2 cm texels, each holding the outermost surface's height and normal. A drop (`Runner`) lives on one
//! chart as a point (u, v) in metres; its 3D position and the surface under it come from the texel. Forces act along the
//! surface: gravity, minus the car's own acceleration, and the air's shear. A drop sticks below a threshold that falls with
//! its size, runs when pushed harder, wanders a little, swallows what it meets, leaves part of its water behind, passes to
//! the next chart where the surface turns away from this one's plane and drips off where the body ends.
//!
//! Drawing (phase 4): every car with drops has an `Atlas`, two Rgba8 images of `ATLAS_W` x `ATLAS_H` texels holding its five
//! charts side by side (`AtlasBase`, texel 7 mm or more), which the body shader reads (shader.wgsl `car_runners`, group 1
//! binding 6; render.rs `CarWaterGpu` uploads the changed rows). State layer: R when a drop last passed (the slot's clock,
//! 1/16 s, 0 never: the still beads there are gone and grow back, and the drop's residue dries), G where in the texel it
//! passed, B its radius, A the chart's height there in the upper 7 bits (so a part under another one takes no water) and
//! in the lowest whether a drop or a stamp is within a texel of it (most of the body has none: the shader stops there).
//! Head layer: one drop per
//! texel, RG its place in the texel and its tail's length, B its radius, A the way it runs. Nothing is relaxed on the CPU:
//! the shader works out ages from the clock, and stamps older than `STAMP_KEEP` are zeroed from a queue.
//!
//! Frames: the mesh is in the car's view space (x right, y up, forward = -z, metres of the full-size model); the physics' body
//! frame is game space (forward +z), so vectors from it cross `FLIP`.

use crate::scene::Vertex;
use crate::world_edit::FLIP;
use glam::{Vec2, Vec3};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

motor_tune::tunable! {
    /// Remaster rain, running drops (#770): how many cars carry simulated drops at once: the followed car and the nearest
    /// others (every other wet car shows the still beads only). The atlas has layers for `ATLAS_SLOTS`.
    /// range: 0..4
    /// area: Graphics/Rain
    pub CAR_RUN_SLOTS: usize = 1;
    /// Remaster rain, running drops (#770): a car within this distance of the camera gets simulated drops.
    /// range: 2..60
    /// unit: m
    /// area: Graphics/Rain
    pub CAR_RUN_NEAR: f32 = 12.0;
    /// Remaster rain, running drops (#770): a car with drops loses them when it is further from the camera than this (more
    /// than `CAR_RUN_NEAR`, so a car at the edge does not flicker in and out).
    /// range: 2..80
    /// unit: m
    /// area: Graphics/Rain
    pub CAR_RUN_FAR: f32 = 16.0;
    /// Remaster rain, running drops (#770): the most drops on one car (new ones wait for room).
    /// range: 10..1000
    /// area: Graphics/Rain
    pub CAR_RUN_MAX: usize = 300;
    /// Remaster rain, running drops (#770): the drops the rain starts on one car per second when every face takes the rain
    /// at the standing roof's rate (the faces that take more or less scale it).
    /// range: 0..200
    /// unit: 1/s
    /// area: Graphics/Rain
    pub CAR_RUN_RATE: f32 = 40.0;
    /// Remaster rain, running drops (#770): the pull of gravity along the body.
    /// range: 0..30
    /// unit: m/s2
    /// area: Graphics/Rain
    pub CAR_RUN_GRAVITY: f32 = 9.81;
    /// Remaster rain, running drops (#770): the push along the surface that a 2.5 mm drop needs to start moving (3.4 is
    /// gravity on a 20 degree slope); a drop of radius r needs this times (2.5 mm / r)^2, so big drops run on gentle slopes.
    /// range: 0.1..20
    /// unit: m/s2
    /// area: Graphics/Rain
    pub CAR_RUN_GRIP: f32 = 3.4;
    /// Remaster rain, running drops (#770): the air speed along the surface at which the wind alone starts a 2.5 mm drop
    /// (the push grows with the square of the speed and falls with the drop's size).
    /// range: 5..80
    /// unit: m/s
    /// area: Graphics/Rain
    pub CAR_RUN_WIND: f32 = 22.0;
    /// Remaster rain, running drops (#770): the fastest a drop runs over the body.
    /// range: 0.1..5
    /// unit: m/s
    /// area: Graphics/Rain
    pub CAR_RUN_VMAX: f32 = 1.5;
    /// Remaster rain, running drops (#770): the seconds a car's drops are simulated ahead when it first gets them, so a car
    /// that comes into range is already wet.
    /// range: 0..10
    /// unit: s
    /// area: Graphics/Rain
    pub CAR_RUN_PREROLL: f32 = 3.0;
    /// Remaster rain, running drops (#772): the pre-roll substeps (1/30 s each) that the cars getting drops may run in one
    /// frame, all together, the cars in turn; until a car's pre-roll is done it shows its still beads. A big number runs
    /// it all in the frame the car gets its drops (a stutter of about 13 ms for one car).
    /// range: 1..400
    /// area: Graphics/Rain
    pub CAR_RUN_PREROLL_BUDGET: usize = 10;
    /// Remaster rain, running drops (#770): the water a running drop leaves behind per metre, as a share of a 2.5 mm
    /// drop's own (wider drops leave more); a drop that has lost most of its water dries up.
    /// range: 0..2
    /// area: Graphics/Rain
    pub CAR_RUN_TRAIL: f32 = 0.25;
    /// Remaster rain, running drops (#770): the water a standing drop collects from the rain per second at the standing
    /// roof's rate.
    /// range: 0..5
    /// unit: mm3/s
    /// area: Graphics/Rain
    pub CAR_RUN_GROW: f32 = 0.4;
    /// Remaster rain, running drops (#770): the seconds until the last still bead is back on a path a running drop swept
    /// (the first ones come back after 0.4 of it).
    /// range: 1..7
    /// unit: s
    /// area: Graphics/Rain
    pub CAR_SWEPT_REGROW: f32 = 6.0;
    /// Remaster rain, running drops (#770): the seconds the water a running drop leaves behind takes to dry.
    /// range: 0.5..7
    /// unit: s
    /// area: Graphics/Rain
    pub CAR_TRAIL_LIFE: f32 = 2.5;
}

/// The atlas of one car's running drops (phase 4): its size in texels, the same for every car, and the cars it has layers for.
pub const ATLAS_W: usize = 1024;
pub const ATLAS_H: usize = 704;
pub const ATLAS_SLOTS: usize = 4;
/// The renderer uploads the atlas in tiles: bands of `ATLAS_BAND` rows cut into `ATLAS_COLS` columns of `ATLAS_TILE` texels.
pub const ATLAS_BAND: usize = 8;
pub const ATLAS_TILE: usize = 128;
pub const ATLAS_COLS: usize = ATLAS_W / ATLAS_TILE;
/// The atlas's texel, m, for a car whose charts fit at it (a bigger car's texel grows until they do).
const ATLAS_TEXEL: f32 = 0.007;
/// Empty texels round each chart of the atlas.
const GUTTER: usize = 2;
/// The slot clock's ticks a second (shader.wgsl `car_stamp_age`); a stamp is its tick modulo 255, plus 1.
const CLOCK_HZ: f32 = 16.0;
/// A stamp older than this is zeroed, s: under half the clock's 255 ticks, and over the longest `CAR_SWEPT_REGROW`.
const STAMP_KEEP: f32 = 7.5;
/// A texel keeps its "water near" bit this long after the last drop or stamp near it, s: longer than `STAMP_KEEP`, and with
/// the sweep's second still under half the clock's round.
const NEAR_KEEP: f32 = 7.6;
/// The radius bytes are full at this radius, m (shader.wgsl `CARWET_HEAD_R`).
const HEAD_R: f32 = 0.008;
/// A surface leaning further from its chart's axis than this cosine (37 degrees) is stamped into the next chart too: the
/// shader reads the chart a pixel's normal follows most, which near an edge is not the one the drop is on.
const SEAM_COS: f32 = 0.8;
/// A drop that starts to run is drawn in full after this many seconds; its tail follows its speed over `TAIL_TAU`.
const SHOW_SECS: f32 = 0.2;
const TAIL_TAU: f32 = 0.15;

/// The charts' texel, m.
const TEXEL: f32 = 0.02;
/// The reference drop of the grip and wind tunables, m.
const R_REF: f32 = 0.0025;
/// A drop under this radius has dried up, m.
const R_MIN: f32 = 0.0008;
/// Collected rain stops growing a drop here, m (a flat roof's drops sit at about this size).
const R_MAX: f32 = 0.0045;
/// The radii a new drop starts with, m.
const R_NEW: [f32; 2] = [0.0010, 0.0022];
/// Rate of the substeps, s (`grime::Lens`'s).
const STEP: f32 = 1.0 / 30.0;
/// A moving drop's drag, 1/s: with the pull, its speed.
const DAMP: f32 = 6.0;
/// A running drop's friction against its start threshold.
const KINETIC: f32 = 0.6;
/// A drop wanders: its direction turns by up to this, rad/s, for the reference drop (smaller drops turn more).
const MEANDER: f32 = 0.9;
/// A surface that turns away from its chart's axis by more than this cosine passes the drop on (about 57 degrees).
const HAND_COS: f32 = 0.55;
/// The other chart must see the surface at least this much better than the one the drop leaves.
const HAND_GAIN: f32 = 0.05;
/// How far a drop's point may be from the other chart's surface to be on it, m.
const HAND_TOL: f32 = 0.06;
/// A surface whose normal points this far along gravity is an underside: the drop falls off.
const DRIP_COS: f32 = 0.4;
/// Drops closer than this share of their radii run together.
const MERGE: f32 = 0.8;
/// The car's acceleration is eased over this many seconds, then clamped to `ACC_MAX` m/s^2.
const ACC_TAU: f32 = 0.12;
const ACC_MAX: f32 = 25.0;
/// A standing drop that has sat this long is gone (it dried, or became one of the still beads), s.
const LIFE: f32 = 30.0;
/// The drops a car starts with, in seconds of the spawn rate (before the pre-roll).
const SEED_SECS: f32 = 8.0;
/// The debug traces are kept this long, s, and at most this many.
const TRACE_SECS: f32 = 8.0;
const TRACE_MAX: usize = 6000;
/// Slower than this a drop is standing, m/s.
const MOVE_EPS: f32 = 0.002;

/// The texels `Charts::other` looks at around a point, nearest first.
const NEAR: [Vec2; 9] = [Vec2::new(0.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)];

/// One texel of a chart: the outermost surface seen along the chart's axis.
#[derive(Clone, Copy, Debug)]
pub struct Texel {
    /// the surface's distance along the chart's outward axis (`f32::NEG_INFINITY`: nothing there)
    pub h: f32,
    /// the outward unit normal (mesh frame)
    pub n: Vec3,
}

const EMPTY: Texel = Texel { h: f32::NEG_INFINITY, n: Vec3::ZERO };

/// One orthographic chart: a height field over a plane of the car.
#[derive(Clone, Debug)]
pub struct Chart {
    /// the outward axis (mesh frame)
    pub axis: Vec3,
    /// mesh axes (0 x, 1 y, 2 z) of the chart's u, v and height
    ax: [usize; 3],
    /// +1 when the outward axis is the positive one
    sign: f32,
    origin: Vec2,
    size: [usize; 2],
    tex: Vec<Texel>,
    /// the covered surface, m^2
    pub area: f32,
}

/// The five charts of one car body, in the order of `grime::FACES`: right, left, top, front, rear.
#[derive(Clone, Debug)]
pub struct Charts {
    pub c: [Chart; 5],
    /// where the charts lie in the car's atlas
    pub atlas: AtlasBase,
}

/// (u axis, v axis, height axis, sign) of the five charts, mesh axes.
const LAYOUT: [([usize; 3], f32); 5] = [([2, 1, 0], 1.0), ([2, 1, 0], -1.0), ([0, 2, 1], 1.0), ([0, 1, 2], -1.0), ([0, 1, 2], 1.0)];

impl Charts {
    /// The charts of a triangle list in the car's view space.
    pub fn build(mesh: &[Vertex]) -> Charts {
        let pts: Vec<Vec3> = mesh.iter().map(|v| Vec3::from(v.pos)).collect();
        let (lo, hi) = pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
        let c = std::array::from_fn(|i| {
            let (ax, sign) = LAYOUT[i];
            let mut axis = Vec3::ZERO;
            axis[ax[2]] = sign;
            let (lo, hi) = if pts.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (lo, hi) };
            let origin = Vec2::new(lo[ax[0]], lo[ax[1]]) - Vec2::splat(TEXEL);
            let size = [((hi[ax[0]] - lo[ax[0]]) / TEXEL).ceil() as usize + 3, ((hi[ax[1]] - lo[ax[1]]) / TEXEL).ceil() as usize + 3];
            let mut ch = Chart { axis, ax, sign, origin, size, tex: vec![EMPTY; size[0] * size[1]], area: 0.0 };
            for t in pts.as_chunks::<3>().0 {
                ch.raster(t[0], t[1], t[2]);
            }
            ch.smooth();
            ch.area = ch.tex.iter().filter(|t| t.h > f32::NEG_INFINITY).count() as f32 * TEXEL * TEXEL;
            ch
        });
        let (lo, hi) = if pts.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (lo, hi) };
        let atlas = AtlasBase::build(&c, lo, hi);
        Charts { c, atlas }
    }

    /// The texel under (u, v) of chart `c`, if the body is there.
    pub fn at(&self, c: usize, uv: Vec2) -> Option<Texel> {
        self.c[c].at(uv)
    }

    /// The surface point of chart `c` at `uv` (mesh frame), and its normal.
    pub fn point(&self, c: usize, uv: Vec2) -> Option<(Vec3, Vec3)> {
        let t = self.at(c, uv)?;
        Some((self.c[c].compose(uv, t.h), t.n))
    }

    /// The best other chart that sees the surface at `p` (mesh frame): its index, the point on its (u, v) plane and the
    /// alignment of its normal with its axis; the surface must be there within `HAND_TOL` and face the chart better than
    /// `min_align` + `HAND_GAIN`.
    fn other(&self, from: usize, p: Vec3, min_align: f32) -> Option<(usize, Vec2)> {
        let mut best: Option<(usize, Vec2, f32)> = None;
        for (i, ch) in self.c.iter().enumerate().filter(|(i, _)| *i != from) {
            let (uv, h) = ch.project(p);
            // the surface may end half a texel short of the point (a crease): look at the texels around it too
            let hit = NEAR.iter().map(|o| uv + *o * TEXEL).find_map(|q| ch.at(q).filter(|t| (t.h - h).abs() <= HAND_TOL).map(|t| (q, t)));
            let Some((q, t)) = hit else { continue };
            let align = t.n.dot(ch.axis);
            if align >= (min_align + HAND_GAIN).max(0.35) && best.is_none_or(|b| align > b.2) {
                best = Some((i, q, align));
            }
        }
        best.map(|b| (b.0, b.1))
    }
}

impl Chart {
    fn idx(&self, uv: Vec2) -> Option<usize> {
        let (x, y) = ((uv.x - self.origin.x) / TEXEL, (uv.y - self.origin.y) / TEXEL);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (i, j) = (x as usize, y as usize);
        (i < self.size[0] && j < self.size[1]).then(|| j * self.size[0] + i)
    }

    pub fn at(&self, uv: Vec2) -> Option<Texel> {
        self.idx(uv).map(|i| self.tex[i]).filter(|t| t.h > f32::NEG_INFINITY)
    }

    /// A mesh point from (u, v) and the height along the outward axis.
    fn compose(&self, uv: Vec2, h: f32) -> Vec3 {
        let mut p = Vec3::ZERO;
        p[self.ax[0]] = uv.x;
        p[self.ax[1]] = uv.y;
        p[self.ax[2]] = h * self.sign;
        p
    }

    /// (u, v) and the height along the outward axis of a mesh point.
    fn project(&self, p: Vec3) -> (Vec2, f32) {
        (Vec2::new(p[self.ax[0]], p[self.ax[1]]), p[self.ax[2]] * self.sign)
    }

    /// One triangle into the height field: the highest surface wins each texel centre it covers; a triangle too small to
    /// cover one stamps the texel of its centre.
    fn raster(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let n = (b - a).cross(c - a);
        let len = n.length();
        if len < 1e-9 {
            return;
        }
        let n = n / len * if n.dot(self.axis) < 0.0 { -1.0 } else { 1.0 };
        let (pa, ha) = self.project(a);
        let (pb, hb) = self.project(b);
        let (pc, hc) = self.project(c);
        let to_tex = |p: Vec2| (p - self.origin) / TEXEL;
        let (ta, tb, tc) = (to_tex(pa), to_tex(pb), to_tex(pc));
        let area = (tb - ta).perp_dot(tc - ta);
        let stamp = |me: &mut Chart, i: usize, j: usize, h: f32| {
            let t = &mut me.tex[j * me.size[0] + i];
            if h > t.h {
                *t = Texel { h, n };
            }
        };
        let lo = ta.min(tb).min(tc).floor().max(Vec2::ZERO);
        let hi = ta.max(tb).max(tc).ceil().min(Vec2::new(self.size[0] as f32, self.size[1] as f32));
        let mut any = false;
        if area.abs() > 1e-9 {
            for j in lo.y as usize..hi.y as usize {
                for i in lo.x as usize..hi.x as usize {
                    let q = Vec2::new(i as f32 + 0.5, j as f32 + 0.5);
                    let (w0, w1, w2) = ((tb - q).perp_dot(tc - q) / area, (tc - q).perp_dot(ta - q) / area, (ta - q).perp_dot(tb - q) / area);
                    if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                        any = true;
                        stamp(self, i, j, w0 * ha + w1 * hb + w2 * hc);
                    }
                }
            }
        }
        if !any {
            let m = (ta + tb + tc) / 3.0;
            if m.x >= 0.0 && m.y >= 0.0 && (m.x as usize) < self.size[0] && (m.y as usize) < self.size[1] {
                stamp(self, m.x as usize, m.y as usize, (ha + hb + hc) / 3.0);
            }
        }
    }

    /// The normals averaged over the covered neighbours on the same surface (3 x 3 texels, within 3 cm of height), so the
    /// body's facets do not push a drop about.
    fn smooth(&mut self) {
        let [w, h] = self.size;
        let src = self.tex.clone();
        for j in 1..h.saturating_sub(1) {
            for i in 1..w.saturating_sub(1) {
                let t = src[j * w + i];
                if t.h == f32::NEG_INFINITY {
                    continue;
                }
                let mut sum = Vec3::ZERO;
                for (dj, di) in (0..9).map(|k| (k / 3, k % 3)) {
                    let o = src[(j + dj - 1) * w + i + di - 1];
                    if o.h > f32::NEG_INFINITY && (o.h - t.h).abs() < 0.03 {
                        sum += o.n;
                    }
                }
                self.tex[j * w + i].n = sum.try_normalize().unwrap_or(t.n);
            }
        }
    }
}

/// The charts of the racers' bodies, one per grid slot (the Remaster body where the scene has one, else the original), shared
/// between the slots that carry the same model (`Session::set_wheels`).
pub fn charts_of(scene: &crate::scene::Scene, n: usize) -> Vec<Option<Arc<Charts>>> {
    // each distinct mesh once (by its fingerprint), built on its own thread: a session loads them for every race
    let meshes: Vec<Option<(u64, &[Vertex])>> = (0..n)
        .map(|i| {
            let mesh = i * crate::scene::CAR_MESHES;
            let verts = scene.remaster_cars.get(mesh).filter(|v| !v.is_empty()).or_else(|| scene.cars.get(mesh)).filter(|v| !v.is_empty())?;
            Some((fingerprint(verts), verts.as_slice()))
        })
        .collect();
    let mut unique: Vec<(u64, &[Vertex])> = Vec::new();
    for (k, v) in meshes.iter().flatten() {
        if !unique.iter().any(|u| u.0 == *k) {
            unique.push((*k, v));
        }
    }
    let built: Vec<(u64, Arc<Charts>)> = std::thread::scope(|sc| {
        let jobs: Vec<_> = unique.iter().map(|&(k, v)| sc.spawn(move || (k, Arc::new(Charts::build(v))))).collect();
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    });
    meshes.iter().map(|m| m.and_then(|(k, _)| built.iter().find(|b| b.0 == k).map(|b| b.1.clone()))).collect()
}

/// A cheap name for a mesh: its length and 97 of its vertices (FNV-1a).
fn fingerprint(v: &[Vertex]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ v.len() as u64;
    for k in 0..=96 {
        for f in v[k * (v.len() - 1) / 96].pos {
            h = (h ^ f.to_bits() as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// Where a car model's five charts lie in its atlas, and what does not change in it (phase 4): built once with the charts.
#[derive(Clone, Debug)]
pub struct AtlasBase {
    /// the atlas's texel, m
    pub texel: f32,
    /// the body's box (mesh frame): its low corner and its size
    pub lo: Vec3,
    pub size: Vec3,
    /// per chart the atlas texel of the box's low (u, v) corner, and the chart's size in texels
    pub origin: [[usize; 2]; 5],
    pub dims: [[usize; 2]; 5],
    /// the atlas rows in use
    pub rows: usize,
    /// per atlas texel the chart's height there, in the upper 7 bits: 1 (the box's far side) .. 127 (its near side), 0
    /// nothing (the lowest bit is the atlas's "water near" flag)
    height: Vec<u8>,
}

impl AtlasBase {
    fn build(c: &[Chart; 5], lo: Vec3, hi: Vec3) -> AtlasBase {
        let size = (hi - lo).max(Vec3::splat(1e-3));
        // the top chart in the first column; beside it the two sides, then nose and tail next to each other
        let mut texel = ATLAS_TEXEL;
        let (origin, dims, rows) = loop {
            let n = |a: usize| (size[a] / texel).ceil() as usize + 1;
            let (nx, ny, nz) = (n(0), n(1), n(2));
            let x0 = 2 * GUTTER + nx;
            let y = |k: usize| GUTTER + k * (ny + GUTTER);
            let origin = [[x0, y(0)], [x0, y(1)], [GUTTER, GUTTER], [x0, y(2)], [x0 + nx + GUTTER, y(2)]];
            let dims = [[nz, ny], [nz, ny], [nx, nz], [nx, ny], [nx, ny]];
            let far = |k: usize| (0..5).map(|i| origin[i][k] + dims[i][k]).max().unwrap_or(0) + GUTTER;
            if far(0) <= ATLAS_W && far(1) <= ATLAS_H {
                break (origin, dims, far(1));
            }
            texel *= 1.04;
        };
        let mut base = AtlasBase { texel, lo, size, origin, dims, rows, height: vec![0; ATLAS_W * ATLAS_H] };
        for (i, ch) in c.iter().enumerate() {
            // the height along the chart's outward axis, as a share of the box
            let h0 = if ch.sign > 0.0 { lo[ch.ax[2]] } else { -hi[ch.ax[2]] };
            let low = Vec2::new(lo[ch.ax[0]], lo[ch.ax[1]]);
            for v in 0..dims[i][1] {
                for u in 0..dims[i][0] {
                    if let Some(t) = ch.at(low + Vec2::new(u as f32 + 0.5, v as f32 + 0.5) * texel) {
                        let share = ((t.h - h0) / size[ch.ax[2]]).clamp(0.0, 1.0);
                        base.height[(origin[i][1] + v) * ATLAS_W + origin[i][0] + u] = (1 + (share * 126.0).round() as u8) << 1;
                    }
                }
            }
        }
        base
    }

    /// Where the point (u, v) (m) of chart `c` is in the atlas, in texels.
    pub fn at(&self, c: usize, uv: Vec2) -> Vec2 {
        let ax = LAYOUT[c].0;
        Vec2::new(self.origin[c][0] as f32, self.origin[c][1] as f32) + (uv - Vec2::new(self.lo[ax[0]], self.lo[ax[1]])) / self.texel
    }

    /// The atlas texel under `p` (`at`), if it is one of chart `c`'s.
    pub fn idx(&self, c: usize, p: Vec2) -> Option<usize> {
        let (x, y) = (p.x.floor() - self.origin[c][0] as f32, p.y.floor() - self.origin[c][1] as f32);
        (x >= 0.0 && y >= 0.0 && (x as usize) < self.dims[c][0] && (y as usize) < self.dims[c][1]).then(|| (self.origin[c][1] + y as usize) * ATLAS_W + self.origin[c][0] + x as usize)
    }
}

/// The atlases made so far: each gets its own number, so the renderer knows a layer's content is another car's now.
static ATLAS_ID: AtomicU64 = AtomicU64::new(1);

/// The stamp of slot time `t`: its clock tick modulo 255, plus 1 (0 is "never").
fn clock_byte(t: f32) -> u8 {
    1 + ((t * CLOCK_HZ) as u32 % 255) as u8
}

/// A radius as the atlas holds it (1 at least: 0 is "none").
fn radius_byte(r: f32) -> u8 {
    ((r / HEAD_R).clamp(0.0, 1.0) * 255.0).round().max(1.0) as u8
}

/// One car's running drops as the body shader reads them (phase 4; the layers are described at the top of the file).
pub struct Atlas {
    /// its own number (`ATLAS_ID`)
    pub id: u64,
    /// the rows in use (`AtlasBase::rows`)
    pub rows: usize,
    /// the two layers, `ATLAS_W` x `ATLAS_H` Rgba8
    pub state: Vec<u8>,
    pub heads: Vec<u8>,
    /// counts the steps that changed a texel; per layer and tile (band x `ATLAS_COLS` + column) the version that last
    /// changed it
    pub version: u32,
    pub tiles: [Vec<u32>; 2],
    dirty: bool,
    /// the state texels stamped, oldest first: texel, stamp, slot time
    stamps: VecDeque<(u32, u8, f32)>,
    /// the head layer's texels in use and what they hold, by texel
    head_list: Vec<(u32, [u8; 4])>,
    /// per texel the stamp of the last time a drop or a stamp was within a texel of it (0: not within `NEAR_KEEP`); the
    /// state layer's "water near" bit is set where this is not 0. Swept for old ones once a second (`swept`)
    near: Vec<u8>,
    swept: f32,
}

impl std::fmt::Debug for Atlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Atlas {{ id {}, version {}, {} stamps, {} heads }}", self.id, self.version, self.stamps.len(), self.head_list.len())
    }
}

impl Atlas {
    fn new(base: &AtlasBase) -> Atlas {
        let mut state = vec![0u8; ATLAS_W * ATLAS_H * 4];
        // (the rows under `rows` hold no chart: their heights are 0)
        for (px, h) in state.as_chunks_mut::<4>().0.iter_mut().zip(&base.height).take(base.rows * ATLAS_W) {
            px[3] = *h;
        }
        let tiles = vec![1; ATLAS_H.div_ceil(ATLAS_BAND) * ATLAS_COLS];
        Atlas { id: ATLAS_ID.fetch_add(1, Ordering::Relaxed), rows: base.rows, state, heads: vec![0; ATLAS_W * ATLAS_H * 4], version: 1, tiles: [tiles.clone(), tiles], dirty: false, stamps: VecDeque::new(), head_list: Vec::new(), near: vec![0; ATLAS_W * ATLAS_H], swept: 0.0 }
    }

    fn mark(&mut self, layer: usize, texel: usize) {
        self.tiles[layer][texel / ATLAS_W / ATLAS_BAND * ATLAS_COLS + texel % ATLAS_W / ATLAS_TILE] = self.version + 1;
        self.dirty = true;
    }

    /// There is water at texel `i` at the stamp `clock`: it and the texels round it carry the "water near" bit from now on.
    fn flag(&mut self, i: usize, clock: u8) {
        for o in &NEAR {
            let j = (i as isize + o.y as isize * ATLAS_W as isize + o.x as isize) as usize;
            if j >= self.near.len() || self.near[j] == clock {
                continue;
            }
            self.near[j] = clock;
            if self.state[j * 4 + 3] & 1 == 0 {
                self.state[j * 4 + 3] |= 1;
                self.mark(0, j);
            }
        }
    }

    /// The end of a step: what it changed is one more version.
    fn commit(&mut self) {
        if std::mem::take(&mut self.dirty) {
            self.version += 1;
        }
    }

    /// A drop of radius `r` at (u, v) of chart `c` at slot time `t`: its texel is swept now and holds its residue; the
    /// texels its width reaches are swept too.
    fn stamp(&mut self, base: &AtlasBase, c: usize, uv: Vec2, r: f32, t: f32) {
        let p = base.at(c, uv);
        let Some(i) = base.idx(c, p) else { return };
        let clock = clock_byte(t);
        let off = (((p.x.fract() * 16.0) as u8).min(15) << 4) | ((p.y.fract() * 16.0) as u8).min(15);
        let new = [clock, off, radius_byte(r)];
        if self.state[i * 4..i * 4 + 3] != new {
            if self.state[i * 4] != clock {
                self.stamps.push_back((i as u32, clock, t));
                self.flag(i, clock);
            }
            self.state[i * 4..i * 4 + 3].copy_from_slice(&new);
            self.mark(0, i);
        }
        let reach = r / base.texel;
        if reach > 0.5 {
            for o in &NEAR[1..] {
                let q = p.floor() + *o + Vec2::splat(0.5);
                if q.distance(p) > reach {
                    continue;
                }
                if let Some(j) = base.idx(c, q).filter(|&j| self.state[j * 4] != clock) {
                    self.stamps.push_back((j as u32, clock, t));
                    self.state[j * 4] = clock;
                    self.mark(0, j);
                }
            }
        }
    }

    /// `stamp` along the way from `a` to `b` (after `a`), every half texel.
    fn stamp_path(&mut self, base: &AtlasBase, c: usize, a: Vec2, b: Vec2, r: f32, t: f32) {
        let n = (a.distance(b) / base.texel * 2.0).ceil().clamp(1.0, 64.0) as usize;
        for k in 1..=n {
            self.stamp(base, c, a.lerp(b, k as f32 / n as f32), r, t);
        }
    }

    /// The stamps older than `STAMP_KEEP` at slot time `t` are gone (unless the texel was stamped again since); once a
    /// second the "water near" bits that nothing has renewed for `NEAR_KEEP` go too.
    fn expire(&mut self, t: f32) {
        if (t - self.swept).abs() >= 1.0 {
            self.swept = t;
            let now = clock_byte(t) as i32;
            for j in 0..self.rows * ATLAS_W {
                if self.near[j] != 0 && (now - self.near[j] as i32).rem_euclid(255) as f32 > NEAR_KEEP * CLOCK_HZ {
                    self.near[j] = 0;
                    self.state[j * 4 + 3] &= !1;
                    self.mark(0, j);
                }
            }
        }
        while let Some(&(i, stamp, at)) = self.stamps.front() {
            if t - at <= STAMP_KEEP {
                break;
            }
            self.stamps.pop_front();
            let px = i as usize * 4;
            if self.state[px] == stamp {
                self.state[px..px + 3].fill(0);
                self.mark(0, i as usize);
            }
        }
    }

    /// The head layer holds `list` (texel, value) and nothing else; where two drops share a texel the bigger one is kept.
    /// Only the texels that differ from the last call are written.
    fn set_heads(&mut self, mut list: Vec<(u32, [u8; 4])>, clock: u8) {
        list.sort_by_key(|e| (e.0, std::cmp::Reverse(e.1[2])));
        list.dedup_by_key(|e| e.0);
        for (i, _) in std::mem::take(&mut self.head_list) {
            if list.binary_search_by_key(&i, |e| e.0).is_err() {
                self.heads[i as usize * 4..i as usize * 4 + 4].fill(0);
                self.mark(1, i as usize);
            }
        }
        for &(i, v) in &list {
            let px = i as usize * 4;
            self.flag(i as usize, clock);
            if self.heads[px..px + 4] != v {
                self.heads[px..px + 4].copy_from_slice(&v);
                self.mark(1, i as usize);
            }
        }
        self.head_list = list;
    }

    /// How many state texels carry a stamp (about: one stamped twice counts twice) and how many drops have a head.
    pub fn counts(&self) -> (usize, usize) {
        (self.stamps.len(), self.head_list.len())
    }
}

/// What the renderer needs to draw one car's running drops (`CarWater::draws`, `Frame::car_water`).
#[derive(Clone, Debug)]
pub struct CarWaterDraw {
    pub car: usize,
    /// which pair of the texture's layers is this car's (`Slot::layer`)
    pub layer: u8,
    /// shader.wgsl `Globals::car_chart`: [0] the box's low corner, w 1 / texel; [1] the box's size, w the slot's clock;
    /// [2] the atlas origins of the right and left charts; [3] of the top and nose charts; [4] xy of the tail chart, z
    /// `CAR_SWEPT_REGROW`, w `CAR_TRAIL_LIFE`
    pub chart: [[f32; 4]; 5],
    pub atlas: Arc<Mutex<Atlas>>,
}

/// One drop on the body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Runner {
    /// the chart it is on (`Charts::c`)
    pub chart: u8,
    /// where, in metres on that chart's (u, v) plane
    pub uv: Vec2,
    /// its radius, m
    pub r: f32,
    /// its velocity along the surface, m/s, mesh frame (zero: standing)
    pub vel: Vec3,
    /// its own number, for the look of the drop (phase 4)
    pub seed: u32,
    /// seconds since it started
    pub age: f32,
    /// how much of it is drawn (0: it has never run, it is one of the still beads; 1 after `SHOW_SECS` of running)
    pub shown: f32,
    /// its tail: its speed as a share of the fastest, eased
    pub tail: f32,
    /// the way it last ran, unit, mesh frame
    pub heading: Vec3,
}

/// What the physics tells the water about one car (`Session::water_inputs`), in the car's body frame (game axes) unless said.
#[derive(Clone, Debug, Default)]
pub struct CarIn {
    /// the car's origin, world (game space)
    pub pos: Vec3,
    /// the way gravity pulls, unit, body frame
    pub down: Vec3,
    pub vel: Vec3,
    pub ang: Vec3,
    /// the air's velocity over the body (`-vel`)
    pub wind: Vec3,
    /// how wet the paint is (0 dry)
    pub wet: f32,
    /// how much of the rain reaches the car (0 under cover)
    pub rain: f32,
    /// how fast each face takes rain (`grime::bead_rates`; the order of the charts)
    pub rates: [f32; 5],
    /// the charts of its body; none: no drops
    pub charts: Option<Arc<Charts>>,
}

/// What the substeps need, mesh frame.
#[derive(Clone, Debug)]
struct Kin {
    down: Vec3,
    acc: Vec3,
    wind: Vec3,
    rain: f32,
    rates: [f32; 5],
}

/// The tunables, read once a step.
struct Params {
    grip: f32,
    wind: f32,
    gravity: f32,
    vmax: f32,
    trail: f32,
    grow: f32,
    max: usize,
    rate: f32,
}

impl Params {
    fn read() -> Params {
        Params {
            grip: CAR_RUN_GRIP.get().max(1e-3),
            wind: CAR_RUN_WIND.get().max(0.1),
            gravity: CAR_RUN_GRAVITY.get(),
            vmax: CAR_RUN_VMAX.get().max(0.01),
            trail: CAR_RUN_TRAIL.get().max(0.0),
            grow: CAR_RUN_GROW.get().max(0.0) * 1e-9,
            max: CAR_RUN_MAX.get(),
            rate: CAR_RUN_RATE.get().max(0.0),
        }
    }
}

/// What has happened to one car's drops (`--dump`, the tests).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub spawned: u32,
    pub merged: u32,
    pub dripped: u32,
    pub dried: u32,
    /// the water the drops left behind, in units of a 2.5 mm drop (phase 4 draws it as the trail)
    pub shed: f32,
}

/// One segment of a drop's path, for the debug lines.
#[derive(Clone, Copy, Debug)]
pub struct Trace {
    pub a: Vec3,
    pub b: Vec3,
    /// the surface's normal there
    pub n: Vec3,
    pub r: f32,
    pub t: f32,
}

/// One car's drops.
#[derive(Debug)]
pub struct Slot {
    pub car: usize,
    pub runners: Vec<Runner>,
    pub counts: Counts,
    pub charts: Arc<Charts>,
    /// which pair of the renderer's texture layers this car has (0..`ATLAS_SLOTS`), and what goes into them
    pub layer: u8,
    pub atlas: Arc<Mutex<Atlas>>,
    /// the segments the drops ran (`CarWater::trace` only), oldest first
    pub trace: VecDeque<Trace>,
    rng: u32,
    /// the car's acceleration, body frame, eased (game axes)
    acc: Vec3,
    last_vel: Option<Vec3>,
    /// spawns owed (fractions carry over)
    owed: f32,
    t: f32,
    trace_on: bool,
    /// the pre-roll under way (#772): the car's motion it runs with, frozen at the start, and the substeps still to run;
    /// none: done, the slot is drawn and stepped
    pre: Option<(Kin, usize)>,
}

/// Every car's running drops: the slots, which cars have them.
#[derive(Debug, Default)]
pub struct CarWater {
    pub slots: Vec<Slot>,
    /// motorview `--car-accel X,Z`: every car's acceleration as this, whatever it does (m/s^2, body frame, game axes)
    pub force_accel: Option<Vec3>,
    /// keep the paths for the debug lines
    pub trace: bool,
}

impl CarWater {
    /// No car has drops (a restart, a seek, a jump).
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    /// The slot of car `car`.
    pub fn slot(&self, car: usize) -> Option<&Slot> {
        self.slots.iter().find(|s| s.car == car)
    }

    /// What the renderer draws the drops from, per car that has them (`FrameParts::water`).
    pub fn draws(&self) -> Vec<CarWaterDraw> {
        self.slots.iter().filter(|s| s.ready()).map(Slot::draw).collect()
    }

    /// One step of `dt` seconds with the camera at `eye` (game space) and the followed car `focus`: the cars that should
    /// have drops get them (the followed car and those within `CAR_RUN_NEAR`, at most `CAR_RUN_SLOTS`, leaving at
    /// `CAR_RUN_FAR`), the others lose theirs; every slot's drops move.
    pub fn step(&mut self, dt: f32, cars: &[CarIn], focus: usize, eye: Vec3) {
        self.step_slots(dt, cars, focus, eye, CAR_RUN_SLOTS.get());
    }

    /// `step` with the number of cars that get drops given (the tests use it, so they do not depend on the tuned `CAR_RUN_SLOTS`).
    fn step_slots(&mut self, dt: f32, cars: &[CarIn], focus: usize, eye: Vec3, slots: usize) {
        let (near, far, max) = (CAR_RUN_NEAR.get(), CAR_RUN_FAR.get().max(CAR_RUN_NEAR.get()), slots.min(ATLAS_SLOTS));
        let dist = |i: usize| (cars[i].pos - eye).length();
        let eligible = |i: usize| cars.get(i).is_some_and(|c| c.charts.is_some() && c.wet > 0.0);
        self.slots.retain(|s| eligible(s.car) && (s.car == focus || dist(s.car) <= far));
        let slotted = |w: &CarWater, i: usize| w.slots.iter().any(|s| s.car == i);
        let mut want: Vec<usize> = (0..cars.len()).filter(|&i| eligible(i) && !slotted(self, i) && (i == focus || dist(i) <= near)).collect();
        want.sort_by(|&a, &b| ((a != focus) as u8, dist(a)).partial_cmp(&((b != focus) as u8, dist(b))).unwrap_or(std::cmp::Ordering::Equal));
        for i in want {
            if self.slots.len() >= max {
                // the followed car takes the place of the farthest other one
                let Some(out) = (i == focus).then(|| self.slots.iter().enumerate().max_by(|a, b| dist(a.1.car).total_cmp(&dist(b.1.car))).map(|(k, _)| k)).flatten() else { break };
                self.slots.swap_remove(out);
            }
            let mut s = Slot::new(i, cars[i].charts.clone().expect("eligible"));
            s.layer = (0..ATLAS_SLOTS as u8).find(|l| self.slots.iter().all(|o| o.layer != *l)).unwrap_or(0);
            s.preroll_start(&cars[i]);
            self.slots.push(s);
        }
        self.slots.sort_by_key(|s| s.car);
        // (#772) the pre-rolls of the new slots share a budget of substeps a frame, in slot order: no frame pays for all
        let mut budget = CAR_RUN_PREROLL_BUDGET.get().max(1);
        for s in self.slots.iter_mut().filter(|s| !s.ready()) {
            budget -= s.preroll_run(budget);
            if budget == 0 {
                break;
            }
        }
        if dt > 0.0 {
            for s in self.slots.iter_mut().filter(|s| s.ready()) {
                s.trace_on = self.trace;
                s.step(dt, &cars[s.car], self.force_accel);
            }
        }
    }
}

impl Slot {
    pub fn new(car: usize, charts: Arc<Charts>) -> Slot {
        let atlas = Arc::new(Mutex::new(Atlas::new(&charts.atlas)));
        Slot { car, runners: Vec::new(), counts: Counts::default(), charts, layer: 0, atlas, trace: VecDeque::new(), rng: 0x9e37_79b9u32 ^ (car as u32).wrapping_mul(2_654_435_761), acc: Vec3::ZERO, last_vel: None, owed: 0.0, t: 0.0, trace_on: false, pre: None }
    }

    /// 0..1, Watcom's `rand` (fx.rs)
    fn rnd(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((self.rng >> 16) & 0x7fff) as f32 / 32768.0
    }

    /// The slot's clock for the shader, in ticks of 1 / `CLOCK_HZ` s modulo 255 (`clock_byte` is its whole part, plus 1).
    pub fn clock(&self) -> f32 {
        (self.t * CLOCK_HZ) % 255.0
    }

    fn draw(&self) -> CarWaterDraw {
        let b = &self.charts.atlas;
        let o = |c: usize, k: usize| b.origin[c][k] as f32;
        let (regrow, trail) = (CAR_SWEPT_REGROW.get().clamp(0.1, STAMP_KEEP - 0.5), CAR_TRAIL_LIFE.get().clamp(0.1, STAMP_KEEP - 0.5));
        let chart = [[b.lo.x, b.lo.y, b.lo.z, 1.0 / b.texel], [b.size.x, b.size.y, b.size.z, self.clock()], [o(0, 0), o(0, 1), o(1, 0), o(1, 1)], [o(2, 0), o(2, 1), o(3, 0), o(3, 1)], [o(4, 0), o(4, 1), regrow, trail]];
        CarWaterDraw { car: self.car, layer: self.layer, chart, atlas: self.atlas.clone() }
    }

    /// The end of a step, into the atlas: every shown drop's head (near an edge in the next chart too), old stamps out.
    fn finish(&self, atlas: &mut Atlas) {
        let base = &self.charts.atlas;
        let mut list = Vec::new();
        for d in self.runners.iter().filter(|d| d.shown > 0.0) {
            let mut put = |c: usize, uv: Vec2| {
                let p = base.at(c, uv);
                let Some(i) = base.idx(c, p) else { return };
                // the way it runs in the chart's plane, in 256ths of a turn; its tail in 15ths; its place in 64ths of a texel
                let ax = LAYOUT[c].0;
                let turn = (d.heading[ax[1]].atan2(d.heading[ax[0]]) / std::f32::consts::TAU).rem_euclid(1.0);
                let tail = (d.tail.clamp(0.0, 1.0) * 15.0).round() as u8;
                let (ox, oy) = (((p.x.fract() * 64.0) as u8).min(63), ((p.y.fract() * 64.0) as u8).min(63));
                list.push((i as u32, [(ox << 2) | (tail >> 2), (oy << 2) | (tail & 3), radius_byte(d.r * d.shown), ((turn * 256.0) as u32).min(255) as u8]));
            };
            let c = d.chart as usize;
            put(c, d.uv);
            if let Some((p, _)) = self.charts.point(c, d.uv).filter(|(_, n)| n.dot(self.charts.c[c].axis) < SEAM_COS) {
                if let Some((c2, uv2)) = self.charts.other(c, p, -1.0) {
                    put(c2, uv2);
                }
            }
        }
        atlas.set_heads(list, clock_byte(self.t));
        atlas.expire(self.t);
        atlas.commit();
    }

    /// The drops a car starts with: a spread of sizes, then `CAR_RUN_PREROLL` seconds of the rain and the car's own motion.
    /// This seeds them; `preroll_run` does the seconds (#772: a few substeps a frame, the slot is not drawn until done).
    fn preroll_start(&mut self, car: &CarIn) {
        let p = Params::read();
        let k = self.kin(car);
        let n = ((p.rate * car.rain * SEED_SECS) as usize).min(p.max);
        for _ in 0..n {
            let r = R_NEW[0] + self.rnd() * (2.6e-3 - R_NEW[0]);
            self.spawn_one(&k, r);
        }
        self.counts.spawned = 0;
        self.pre = Some((k, (CAR_RUN_PREROLL.get().max(0.0) / STEP) as usize));
        if self.pre.as_ref().is_some_and(|p| p.1 == 0) {
            self.preroll_run(0);
        }
    }

    /// Up to `n` substeps of the pre-roll with the motion it started with (the same drops whatever the chunks); the number
    /// run. The last one puts the drops into the atlas and the slot is ready.
    fn preroll_run(&mut self, n: usize) -> usize {
        let Some((k, left)) = self.pre.take() else { return 0 };
        let p = Params::read();
        let cell = self.atlas.clone();
        let mut atlas = cell.lock().unwrap_or_else(|e| e.into_inner());
        let run = n.min(left);
        for _ in 0..run {
            self.substep(STEP, &k, &p, &mut atlas);
        }
        if left > run {
            self.pre = Some((k, left - run));
        } else {
            self.finish(&mut atlas);
            self.trace.clear();
            self.counts = Counts::default();
        }
        run
    }

    /// The pre-roll is done (a slot of `Slot::new` has none): the drops are drawn and stepped.
    pub fn ready(&self) -> bool {
        self.pre.is_none()
    }

    /// The car's motion as the drops feel it: gravity, the acceleration (eased) and the air, in the mesh's frame.
    fn kin(&self, car: &CarIn) -> Kin {
        Kin { down: car.down * FLIP, acc: self.acc * FLIP, wind: car.wind * FLIP, rain: car.rain, rates: car.rates }
    }

    /// One step of `dt` seconds (frame time): the car's acceleration is taken from its velocity (`dv/dt + ang x vel`, body
    /// frame, eased over `ACC_TAU` and clamped), then the drops move in substeps of at most 1/30 s.
    pub fn step(&mut self, dt: f32, car: &CarIn, force: Option<Vec3>) {
        let target = match (force, self.last_vel) {
            (Some(a), _) => a,
            (None, Some(last)) => (car.vel - last) / dt.max(1e-4) + car.ang.cross(car.vel),
            (None, None) => Vec3::ZERO,
        };
        self.last_vel = Some(car.vel);
        let ease = if force.is_some() { 1.0 } else { 1.0 - (-dt / ACC_TAU).exp() };
        self.acc = (self.acc + (target - self.acc) * ease).clamp_length_max(ACC_MAX);
        let (p, k) = (Params::read(), self.kin(car));
        let cell = self.atlas.clone();
        let mut atlas = cell.lock().unwrap_or_else(|e| e.into_inner());
        let mut left = dt;
        while left > 1e-6 {
            let h = left.min(STEP);
            self.substep(h, &k, &p, &mut atlas);
            left -= h;
        }
        self.finish(&mut atlas);
    }

    /// A new drop at a random place of the chart the rain falls on most, if the body is there and the surface does not face
    /// down.
    fn spawn_one(&mut self, k: &Kin, r: f32) -> bool {
        let w: [f32; 5] = std::array::from_fn(|i| self.charts.c[i].area * k.rates[i].max(0.0));
        let total: f32 = w.iter().sum();
        if total <= 0.0 {
            return false;
        }
        let mut pick = self.rnd() * total;
        let c = (0..5).find(|&i| {
            pick -= w[i];
            pick < 0.0
        });
        let c = c.unwrap_or(4);
        let charts = self.charts.clone();
        let ch = &charts.c[c];
        for _ in 0..8 {
            let uv = ch.origin + Vec2::new(self.rnd() * ch.size[0] as f32, self.rnd() * ch.size[1] as f32) * TEXEL;
            let Some(t) = ch.at(uv) else { continue };
            if t.n.dot(ch.axis) < 0.6 || t.n.dot(k.down) > 0.1 {
                continue;
            }
            let seed = (self.rnd() * 32768.0) as u32 * 32768 + (self.rnd() * 32768.0) as u32;
            self.runners.push(Runner { chart: c as u8, uv, r, seed, ..Default::default() });
            self.counts.spawned += 1;
            return true;
        }
        false
    }

    fn substep(&mut self, h: f32, k: &Kin, p: &Params, atlas: &mut Atlas) {
        self.t += h;
        let charts = self.charts.clone();
        let mut i = 0;
        while i < self.runners.len() {
            match self.move_one(self.runners[i], h, k, p, &charts, atlas) {
                Some(d) => {
                    self.runners[i] = d;
                    i += 1;
                }
                None => {
                    self.runners.swap_remove(i);
                }
            }
        }
        self.merge();
        // the rain starts new drops where it falls
        if k.rain > 0.0 {
            let area: f32 = charts.c.iter().map(|c| c.area).sum();
            let take: f32 = charts.c.iter().zip(k.rates).map(|(c, r)| c.area * r.max(0.0)).sum();
            if area > 0.0 {
                self.owed += p.rate * k.rain * take / area * h;
            }
            while self.owed >= 1.0 {
                self.owed -= 1.0;
                // a full car gives up its oldest standing drop (phase 4: it is one of the still beads again)
                if self.runners.len() >= p.max {
                    let old = (0..self.runners.len()).filter(|&i| self.runners[i].vel == Vec3::ZERO).max_by(|&a, &b| self.runners[a].age.total_cmp(&self.runners[b].age));
                    if let Some(i) = old {
                        self.runners.swap_remove(i);
                    }
                }
                if self.runners.len() < p.max {
                    let r = R_NEW[0] + self.rnd() * (R_NEW[1] - R_NEW[0]);
                    self.spawn_one(k, r);
                }
            }
        } else {
            self.owed = 0.0;
        }
        let t = self.t;
        while self.trace.front().is_some_and(|s| t - s.t > TRACE_SECS) || self.trace.len() > TRACE_MAX {
            self.trace.pop_front();
        }
    }

    /// One drop for `h` seconds; None when it is gone (dried up, dripped off the body). Where it runs it is stamped into
    /// `atlas`.
    fn move_one(&mut self, mut d: Runner, h: f32, k: &Kin, p: &Params, charts: &Charts, atlas: &mut Atlas) -> Option<Runner> {
        let ch = &charts.c[d.chart as usize];
        let here = ch.at(d.uv)?;
        let n = here.n;
        d.age += h;
        if n.dot(k.down) > DRIP_COS {
            self.counts.dripped += 1;
            return None;
        }
        // the rain a standing drop collects
        if k.rain > 0.0 && d.r < R_MAX {
            let v = d.r.powi(3) + p.grow * k.rates[d.chart as usize] * k.rain * h;
            d.r = v.cbrt().min(R_MAX);
        }
        // along the surface: gravity less the car's acceleration, and the air's shear
        let drive = k.down * p.gravity - k.acc;
        let mut a = drive - n * drive.dot(n);
        let flow = k.wind - n * k.wind.dot(n);
        let sp = flow.length();
        let thr = p.grip * (R_REF / d.r).powi(2);
        if sp > 1e-3 {
            a += flow / sp * (p.grip * (R_REF / d.r) * (sp / p.wind).powi(2));
        }
        let al = a.length();
        let speed = d.vel.length();
        if speed < MOVE_EPS {
            d.vel = if al > thr { a / al * (al - thr) * h } else { Vec3::ZERO };
        } else {
            let old = d.vel;
            d.vel += (a - d.vel / speed * KINETIC * thr - d.vel * DAMP) * h;
            if d.vel.dot(old) <= 0.0 {
                d.vel = Vec3::ZERO;
            }
        }
        let ease = 1.0 - (-h / TAIL_TAU).exp();
        if d.vel == Vec3::ZERO {
            d.tail -= d.tail * ease;
            return (d.age < LIFE).then_some(d).or_else(|| {
                self.counts.dried += 1;
                None
            });
        }
        // it wanders, and stays on the surface and under the speed limit
        let turn = (self.rnd() - 0.5) * 2.0 * MEANDER * (R_REF / d.r).min(2.0) * h;
        let (s, c) = turn.sin_cos();
        d.vel = d.vel * c + n.cross(d.vel) * s;
        d.vel -= n * d.vel.dot(n);
        d.vel = d.vel.clamp_length_max(p.vmax);
        // (drawn from now on, its tail as long as it is fast)
        let fast = d.vel.length();
        d.shown = (d.shown + h / SHOW_SECS).min(1.0);
        d.tail += (fast / p.vmax - d.tail) * ease;
        if fast > 0.0 {
            d.heading = d.vel / fast;
        }
        // the way it moves leaves water behind: the drop shrinks
        let step = d.vel * h;
        let lost = step.length() * p.trail * R_REF.powi(3) * (d.r / R_REF);
        self.counts.shed += lost / R_REF.powi(3);
        let v = d.r.powi(3) - lost;
        if v <= R_MIN.powi(3) {
            self.counts.dried += 1;
            return None;
        }
        d.r = v.cbrt();
        // along the chart's plane; where the surface leaves it, over to the chart that sees it better
        let new = d.uv + Vec2::new(step[ch.ax[0]], step[ch.ax[1]]);
        let from = ch.compose(d.uv, here.h);
        let to = match ch.at(new) {
            Some(t) => ch.compose(new, t.h),
            None => from + step,
        };
        // its way into the atlas: the beads on it are swept, its residue stays (near an edge in the next chart too)
        let base = &charts.atlas;
        atlas.stamp_path(base, d.chart as usize, d.uv, new, d.r, self.t);
        if n.dot(ch.axis) < SEAM_COS {
            match (charts.other(d.chart as usize, from, -1.0), charts.other(d.chart as usize, to, -1.0)) {
                (Some((a, ua)), Some((b, ub))) if a == b => atlas.stamp_path(base, b, ua, ub, d.r, self.t),
                (_, Some((b, ub))) => atlas.stamp(base, b, ub, d.r, self.t),
                _ => {}
            }
        }
        let align = ch.at(new).map(|t| t.n.dot(ch.axis));
        if align.is_none_or(|a| a < HAND_COS) {
            if let Some((c2, uv2)) = charts.other(d.chart as usize, to, align.unwrap_or(0.0)) {
                d.chart = c2 as u8;
                d.uv = uv2;
            } else if align.is_none() {
                self.counts.dripped += 1;
                return None;
            } else {
                d.uv = new;
            }
        } else {
            d.uv = new;
        }
        if self.trace_on {
            let c = &charts.c[d.chart as usize];
            let end = c.at(d.uv).map_or(to, |t| c.compose(d.uv, t.h));
            self.trace.push_back(Trace { a: from, b: end, n, r: d.r, t: self.t });
        }
        Some(d)
    }

    /// Drops that touch run together: the volumes add, the place and the velocity are the volumes' mean.
    fn merge(&mut self) {
        let mut i = 0;
        while i < self.runners.len() {
            let mut j = i + 1;
            while j < self.runners.len() {
                let (a, b) = (self.runners[i], self.runners[j]);
                if a.chart == b.chart && a.uv.distance(b.uv) < (a.r + b.r) * MERGE {
                    let (va, vb) = (a.r.powi(3), b.r.powi(3));
                    let m = &mut self.runners[i];
                    m.r = (va + vb).cbrt();
                    m.uv = (a.uv * va + b.uv * vb) / (va + vb);
                    m.vel = (a.vel * va + b.vel * vb) / (va + vb);
                    m.age = a.age.max(b.age);
                    if vb > va {
                        m.seed = b.seed;
                    }
                    self.runners.swap_remove(j);
                    self.counts.merged += 1;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }

    /// How many drops run and how many stand.
    pub fn moving(&self) -> (usize, usize) {
        let m = self.runners.iter().filter(|d| d.vel != Vec3::ZERO).count();
        (m, self.runners.len() - m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vtx(p: Vec3) -> Vertex {
        Vertex { pos: p.into(), uv: [0.0; 2], color: [1.0; 4], layer: -1.0, normal: [0.0; 3], env: 0.0 }
    }

    fn quad(m: &mut Vec<Vertex>, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        m.extend([a, b, c, a, c, d].map(vtx));
    }

    /// A box 1.8 wide (x), 4.4 long (z, the nose at -2.2) from y 0.2 to 1.2: a bare car body.
    fn body() -> Vec<Vertex> {
        let (x, z) = (0.9, 2.2);
        let (y0, y1) = (0.2, 1.2);
        let v = |sx: f32, y: f32, sz: f32| Vec3::new(sx * x, y, sz * z);
        let mut m = Vec::new();
        quad(&mut m, v(-1.0, y1, -1.0), v(1.0, y1, -1.0), v(1.0, y1, 1.0), v(-1.0, y1, 1.0));
        quad(&mut m, v(-1.0, y0, -1.0), v(-1.0, y0, 1.0), v(1.0, y0, 1.0), v(1.0, y0, -1.0));
        quad(&mut m, v(1.0, y0, -1.0), v(1.0, y0, 1.0), v(1.0, y1, 1.0), v(1.0, y1, -1.0));
        quad(&mut m, v(-1.0, y0, -1.0), v(-1.0, y1, -1.0), v(-1.0, y1, 1.0), v(-1.0, y0, 1.0));
        quad(&mut m, v(-1.0, y0, -1.0), v(1.0, y0, -1.0), v(1.0, y1, -1.0), v(-1.0, y1, -1.0));
        quad(&mut m, v(-1.0, y0, 1.0), v(-1.0, y1, 1.0), v(1.0, y1, 1.0), v(1.0, y0, 1.0));
        m
    }

    /// The body with a windscreen: a plane rising 0.4 m over 0.8 m towards the tail (a 27 degree slope) over the roof.
    fn with_screen() -> Vec<Vertex> {
        let mut m = body();
        // above the roof, hiding it under the ramp's own height range
        let (x, y0, y1) = (0.6, 1.2, 1.6);
        quad(&mut m, Vec3::new(-x, y0, -0.4), Vec3::new(x, y0, -0.4), Vec3::new(x, y1, 0.4), Vec3::new(-x, y1, 0.4));
        m
    }

    fn car(charts: &Arc<Charts>, rain: f32) -> CarIn {
        CarIn { down: Vec3::NEG_Y, wet: 1.0, rain, rates: [1.0; 5], charts: Some(charts.clone()), ..Default::default() }
    }

    /// A slot with one drop of radius `r` at the mesh point `p` of chart `chart`.
    fn with_drop(charts: &Arc<Charts>, chart: usize, p: Vec3, r: f32) -> Slot {
        let mut s = Slot::new(0, charts.clone());
        let ch = &charts.c[chart];
        s.runners.push(Runner { chart: chart as u8, uv: ch.project(p).0, r, seed: 1, ..Default::default() });
        s
    }

    fn run(s: &mut Slot, c: &CarIn, force: Option<Vec3>, secs: f32) {
        for _ in 0..(secs * 60.0) as usize {
            s.step(1.0 / 60.0, c, force);
        }
    }

    /// The point a drop is at, mesh frame.
    fn at(s: &Slot, i: usize) -> Vec3 {
        let d = s.runners[i];
        s.charts.point(d.chart as usize, d.uv).expect("on the body").0
    }

    const RIGHT: usize = 0;
    const TOP: usize = 2;

    #[test]
    fn charts_see_the_body() {
        let ch = Charts::build(&body());
        let (p, n) = ch.point(TOP, Vec2::new(0.0, 0.0)).expect("roof");
        assert!((p.y - 1.2).abs() < 1e-4 && n.dot(Vec3::Y) > 0.99, "{p} {n}");
        let (p, n) = ch.point(RIGHT, Vec2::new(0.0, 0.7)).expect("side");
        assert!((p.x - 0.9).abs() < 1e-4 && n.dot(Vec3::X) > 0.99);
        let (p, n) = ch.point(3, Vec2::new(0.0, 0.7)).expect("nose");
        assert!((p.z + 2.2).abs() < 1e-4 && n.dot(Vec3::NEG_Z) > 0.99);
        assert!(ch.point(TOP, Vec2::new(3.0, 0.0)).is_none(), "nothing beside the car");
        let roof = 1.8 * 4.4;
        assert!((ch.c[TOP].area - roof).abs() < 0.3, "roof area {}", ch.c[TOP].area);
    }

    /// At rest a drop on a side runs down it; a small one stays; the same drop on the flat roof stays.
    #[test]
    fn a_drop_runs_down_a_side_at_rest() {
        let ch = Arc::new(Charts::build(&body()));
        let c = car(&ch, 0.0);
        let mut s = with_drop(&ch, RIGHT, Vec3::new(0.9, 1.0, 0.0), 0.004);
        let y0 = at(&s, 0).y;
        run(&mut s, &c, None, 0.5);
        assert!(!s.runners.is_empty() && at(&s, 0).y < y0 - 0.15, "{:?}", s.runners);
        assert!((at(&s, 0).x - 0.9).abs() < 1e-3 && s.runners[0].vel.length() <= CAR_RUN_VMAX.get() + 1e-4);
        // a small drop holds on the side (its threshold is above gravity), a big one on the flat roof does not run either
        let mut small = with_drop(&ch, RIGHT, Vec3::new(0.9, 1.0, 0.0), 0.0012);
        run(&mut small, &c, None, 1.0);
        assert_eq!(small.runners[0].vel, Vec3::ZERO);
        assert!((at(&small, 0).y - 1.0).abs() < 0.03);
        let mut roof = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.004);
        run(&mut roof, &c, None, 1.0);
        assert_eq!(roof.runners[0].vel, Vec3::ZERO);
    }

    /// At 200 km/h (the air at 55 m/s along the body, towards the tail) a drop runs back over the bonnet and up the screen.
    #[test]
    fn at_speed_drops_run_back_and_up_the_screen() {
        let ch = Arc::new(Charts::build(&with_screen()));
        let mut c = car(&ch, 0.0);
        c.vel = Vec3::new(0.0, 0.0, 55.0);
        c.wind = -c.vel;
        let mut roof = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, -1.5), 0.0025);
        let z0 = at(&roof, 0).z;
        run(&mut roof, &c, None, 0.5);
        assert!(at(&roof, 0).z > z0 + 0.2, "back over the bonnet: {:?}", roof.runners);
        let mut screen = with_drop(&ch, TOP, Vec3::new(0.0, 1.4, 0.0), 0.0025);
        let before = at(&screen, 0);
        run(&mut screen, &c, None, 0.3);
        let now = at(&screen, 0);
        assert!(now.z > before.z + 0.1 && now.y > before.y + 0.03, "up the screen: {before} -> {now}");
        // the wind alone does not move the same drop at a crawl (5 m/s)
        let mut slow = car(&ch, 0.0);
        slow.wind = Vec3::new(0.0, 0.0, -5.0);
        let mut d = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, -1.5), 0.0025);
        run(&mut d, &slow, None, 1.0);
        assert_eq!(d.runners[0].vel, Vec3::ZERO);
    }

    /// Braking pushes the water forward, a corner sideways; the drop on a flat roof only moves with the push.
    #[test]
    fn braking_and_cornering_push_the_water() {
        let ch = Arc::new(Charts::build(&body()));
        let c = car(&ch, 0.0);
        // game axes: the car brakes at 10 m/s^2 (acceleration -z), forward is -z of the mesh
        let mut s = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.004);
        run(&mut s, &c, Some(Vec3::new(0.0, 0.0, -10.0)), 0.5);
        assert!(at(&s, 0).z < -0.05, "forward: {}", at(&s, 0));
        // accelerating to the right (a left turn pushes the car's mass right, the water left)
        let mut s = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.004);
        run(&mut s, &c, Some(Vec3::new(8.0, 0.0, 0.0)), 0.5);
        assert!(at(&s, 0).x < -0.05, "sideways: {}", at(&s, 0));
        // accelerating pushes it back
        let mut s = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.004);
        run(&mut s, &c, Some(Vec3::new(0.0, 0.0, 8.0)), 0.5);
        assert!(at(&s, 0).z > 0.05, "back: {}", at(&s, 0));
    }

    /// A drop pushed over the roof's edge goes on down the side, then off the body's lower edge.
    #[test]
    fn a_drop_passes_over_the_edge_and_drips_off() {
        let ch = Arc::new(Charts::build(&body()));
        let c = car(&ch, 0.0);
        let mut s = with_drop(&ch, TOP, Vec3::new(0.7, 1.2, 0.0), 0.005);
        let mut seen = [false; 5];
        for _ in 0..240 {
            s.step(1.0 / 60.0, &c, Some(Vec3::new(-9.0, 0.0, 0.0)));
            if let Some(d) = s.runners.first() {
                seen[d.chart as usize] = true;
            }
        }
        assert!(seen[TOP] && seen[RIGHT], "left the roof by the right side: {seen:?}");
        assert!(s.runners.is_empty() && s.counts.dripped + s.counts.dried >= 1, "{:?} {:?}", s.runners, s.counts);
    }

    #[test]
    fn touching_drops_run_together() {
        let ch = Arc::new(Charts::build(&body()));
        let mut s = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.002);
        s.runners.push(Runner { uv: s.runners[0].uv + Vec2::new(0.002, 0.0), ..s.runners[0] });
        let v = 2.0 * 0.002f32.powi(3);
        s.merge();
        assert_eq!(s.runners.len(), 1);
        assert!((s.runners[0].r.powi(3) - v).abs() < 1e-12 && s.counts.merged == 1);
    }

    /// The same inputs give the same drops, bit for bit; rain starts them, none starts none.
    #[test]
    fn the_same_rain_gives_the_same_drops() {
        let ch = Arc::new(Charts::build(&with_screen()));
        let go = |rain: f32| {
            let mut w = CarWater::default();
            let mut c = car(&ch, rain);
            c.pos = Vec3::new(2.0, 0.0, 0.0);
            for k in 0..180 {
                c.vel = Vec3::new(0.0, 0.0, 30.0 + (k as f32 * 0.1).sin() * 5.0);
                c.wind = -c.vel;
                w.step(1.0 / 60.0, std::slice::from_ref(&c), 0, Vec3::ZERO);
            }
            w
        };
        let (a, b) = (go(1.0), go(1.0));
        let key = |w: &CarWater| w.slots[0].runners.iter().map(|d| (d.chart, d.uv.x.to_bits(), d.uv.y.to_bits(), d.r.to_bits(), d.vel.x.to_bits(), d.seed)).collect::<Vec<_>>();
        assert!(!key(&a).is_empty());
        assert_eq!(key(&a), key(&b));
        assert!(a.slots[0].runners.len() <= CAR_RUN_MAX.get());
        // under cover nothing starts, and a pre-rolled car has no drops
        assert!(go(0.0).slots[0].runners.is_empty());
    }

    /// The atlas texel of the mesh point `p` on chart `c`.
    fn texel(ch: &Charts, c: usize, p: Vec3) -> usize {
        ch.atlas.idx(c, ch.atlas.at(c, ch.c[c].project(p).0)).expect("in the chart")
    }

    fn locked(s: &Slot) -> std::sync::MutexGuard<'_, Atlas> {
        s.atlas.lock().unwrap()
    }

    /// The five charts lie apart in the atlas, at 7 mm a texel for a car of this size, and each knows its height.
    #[test]
    fn the_atlas_holds_the_five_charts() {
        let ch = Charts::build(&body());
        let b = &ch.atlas;
        assert!((b.texel - ATLAS_TEXEL).abs() < 1e-6 && b.rows <= ATLAS_H, "texel {} rows {}", b.texel, b.rows);
        for i in 0..5 {
            for j in 0..i {
                let apart = (0..2).any(|k| b.origin[i][k] >= b.origin[j][k] + b.dims[j][k] + GUTTER || b.origin[j][k] >= b.origin[i][k] + b.dims[i][k] + GUTTER);
                assert!(apart, "charts {i} and {j} overlap: {:?} {:?}", b.origin, b.dims);
            }
        }
        // the roof is the top of the box, the side its far right; beside the car there is nothing
        assert_eq!(b.height[texel(&ch, TOP, Vec3::new(0.0, 1.2, 0.0))], 254);
        assert_eq!(b.height[texel(&ch, RIGHT, Vec3::new(0.9, 0.7, 0.0))], 254);
        assert_eq!(b.height[ATLAS_W * (ATLAS_H - 1)], 0);
        // a longer car still fits, at a bigger texel
        let long: Vec<Vertex> = body().into_iter().map(|v| vtx(Vec3::from(v.pos) * Vec3::new(1.0, 1.0, 1.4))).collect();
        let b = Charts::build(&long).atlas;
        assert!(b.texel > ATLAS_TEXEL && b.rows <= ATLAS_H, "texel {} rows {}", b.texel, b.rows);
    }

    /// A drop that runs down a side sweeps the texels on its way and leaves its residue there; its head is where it is;
    /// the stamps go when they are old. A drop that never ran has no head and stamps nothing.
    #[test]
    fn a_running_drop_is_stamped_into_the_atlas() {
        let ch = Arc::new(Charts::build(&body()));
        let c = car(&ch, 0.0);
        let start = Vec3::new(0.9, 1.0, 0.0);
        let mut s = with_drop(&ch, RIGHT, start, 0.004);
        let v0 = locked(&s).version;
        run(&mut s, &c, None, 0.5);
        let now = at(&s, 0);
        let (i_mid, i_now, i_far) = (texel(&ch, RIGHT, (start + now) / 2.0), texel(&ch, RIGHT, now), texel(&ch, RIGHT, Vec3::new(0.9, 1.0, 1.0)));
        {
            let a = locked(&s);
            assert!(a.version > v0);
            assert!(a.state[i_mid * 4] != 0 && a.state[i_mid * 4 + 2] != 0, "swept, with residue: {:?}", &a.state[i_mid * 4..i_mid * 4 + 4]);
            assert_eq!(a.state[i_mid * 4 + 3], 255, "the height stays, with the water-near bit");
            assert_eq!(a.state[(i_mid + 1) * 4 + 3], 255, "the texel beside the path knows of it too");
            assert_eq!(a.state[i_far * 4..i_far * 4 + 4], [0, 0, 0, 254], "nothing ran there");
            assert_eq!(a.counts().1, 1);
            assert!(a.heads[i_now * 4 + 2] > 0, "the head is under the drop");
            // it runs down: the plane's v is the car's y, so a quarter turn back (3/4 of 256)
            assert!((a.heads[i_now * 4 + 3] as i32 - 192).abs() <= 2, "direction {}", a.heads[i_now * 4 + 3]);
            // only the tiles it touched changed
            let tile = |i: usize| i / ATLAS_W / ATLAS_BAND * ATLAS_COLS + i % ATLAS_W / ATLAS_TILE;
            assert!(a.tiles[0][tile(i_mid)] > v0 && a.tiles[1][tile(i_now)] > v0);
            assert_eq!(a.tiles[0][tile(texel(&ch, TOP, Vec3::new(0.0, 1.2, 0.0)))], v0);
        }
        // once it is gone and the stamps are old the layers are empty again (but for the height)
        s.runners.clear();
        run(&mut s, &c, None, NEAR_KEEP + 1.2);
        let a = locked(&s);
        assert_eq!(a.counts(), (0, 0));
        assert!(a.state.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0] && p[3] & 1 == 0) && a.heads.iter().all(|b| *b == 0));
        drop(a);
        // a drop that holds on the flat roof is one of the still beads: no head, no stamp
        let mut roof = with_drop(&ch, TOP, Vec3::new(0.0, 1.2, 0.0), 0.004);
        run(&mut roof, &c, None, 1.0);
        assert_eq!(locked(&roof).counts(), (0, 0));
    }

    /// Near the roof's edge a drop on a leaning surface is stamped into the next chart too.
    #[test]
    fn a_drop_near_an_edge_is_in_both_charts() {
        // a roof that falls away to the right at 45 degrees over the last 0.3 m
        let mut m = body();
        quad(&mut m, Vec3::new(0.6, 1.5, -1.0), Vec3::new(0.9, 1.2, -1.0), Vec3::new(0.9, 1.2, 1.0), Vec3::new(0.6, 1.5, 1.0));
        let ch = Arc::new(Charts::build(&m));
        let c = car(&ch, 0.0);
        let p = Vec3::new(0.7, 1.4, 0.0);
        let mut s = with_drop(&ch, TOP, p, 0.004);
        run(&mut s, &c, None, 0.2);
        let now = at(&s, 0);
        assert!(now.x > p.x + 0.01, "it runs down the slope: {now}");
        let a = locked(&s);
        let mid = (p + now) / 2.0;
        assert!(a.state[texel(&ch, TOP, mid) * 4] != 0 && a.state[texel(&ch, RIGHT, mid) * 4] != 0, "the path in both charts");
        assert_eq!(a.counts().1, 2, "the head in both charts");
    }

    /// The same inputs give the same atlas, byte for byte.
    #[test]
    fn the_same_rain_gives_the_same_atlas() {
        let ch = Arc::new(Charts::build(&with_screen()));
        let go = || {
            let mut w = CarWater::default();
            let mut c = car(&ch, 1.0);
            for k in 0..240 {
                c.vel = Vec3::new(0.0, 0.0, 40.0 + (k as f32 * 0.1).sin() * 5.0);
                c.wind = -c.vel;
                w.step(1.0 / 60.0, std::slice::from_ref(&c), 0, Vec3::ZERO);
            }
            let a = locked(&w.slots[0]);
            (a.state.clone(), a.heads.clone(), a.counts(), w.draws()[0].chart)
        };
        let (a, b) = (go(), go());
        assert!(a.2 .0 > 0 && a.2 .1 > 0, "drops ran: {:?}", a.2);
        assert!(a == b);
    }

    /// The pre-roll in chunks gives the very drops of the pre-roll in one go (#772), and a slot is not drawn until it is done.
    #[test]
    fn a_split_preroll_is_the_same_as_one_go() {
        let ch = Arc::new(Charts::build(&body()));
        let c = car(&ch, 1.0);
        let mut whole = Slot::new(0, ch.clone());
        whole.preroll_start(&c);
        whole.preroll_run(usize::MAX);
        let mut split = Slot::new(0, ch.clone());
        split.preroll_start(&c);
        let mut frames = 0;
        while !split.ready() {
            assert!(split.preroll_run(7) <= 7);
            frames += 1;
        }
        assert!(frames > 1, "one chunk: {frames}");
        assert!(whole.ready() && whole.runners == split.runners && whole.counts == split.counts);
        assert!(!whole.runners.is_empty());
        let (a, b) = (locked(&whole), locked(&split));
        assert!(a.state == b.state && a.heads == b.heads);
    }

    /// With a budget a frame, new slots are not drawn until their pre-roll is done, and are drawn after.
    #[test]
    fn new_slots_wait_for_their_preroll() {
        let ch = Arc::new(Charts::build(&body()));
        let cars: Vec<CarIn> = (0..2).map(|i| CarIn { pos: Vec3::new(0.0, 0.0, 2.0 * i as f32 + 1.0), ..car(&ch, 1.0) }).collect();
        let mut w = CarWater::default();
        w.step_slots(1.0 / 60.0, &cars, 0, Vec3::ZERO, ATLAS_SLOTS);
        assert_eq!(w.slots.len(), 2);
        assert!(w.draws().len() < 2, "after one frame");
        for _ in 0..200 {
            w.step_slots(1.0 / 60.0, &cars, 0, Vec3::ZERO, ATLAS_SLOTS);
        }
        assert_eq!(w.draws().len(), 2);
    }

    /// The followed car and the cars within the near distance get drops, the farthest give way, and a car leaves at the far one.
    #[test]
    fn the_slots_follow_the_camera() {
        let ch = Arc::new(Charts::build(&body()));
        let cars: Vec<CarIn> = (0..8).map(|i| CarIn { pos: Vec3::new(0.0, 0.0, 2.0 * i as f32 + 1.0), ..car(&ch, 1.0) }).collect();
        let mut w = CarWater::default();
        w.step_slots(1.0 / 60.0, &cars, 6, Vec3::ZERO, ATLAS_SLOTS);
        let have: Vec<usize> = w.slots.iter().map(|s| s.car).collect();
        assert_eq!(have.len(), ATLAS_SLOTS);
        assert!(have.contains(&6), "the followed car: {have:?}");
        // the others are the nearest (cars 0, 1, 2; car 3 is 7 m out but the slots are full)
        assert_eq!(have, vec![0, 1, 2, 6]);
        // each has its own pair of the texture's layers
        let mut layers: Vec<u8> = w.slots.iter().map(|s| s.layer).collect();
        layers.sort();
        assert_eq!(layers, vec![0, 1, 2, 3]);
        // with one slot (the shipped default) only the followed car gets drops
        let mut one = CarWater::default();
        one.step_slots(1.0 / 60.0, &cars, 6, Vec3::ZERO, 1);
        assert_eq!(one.slots.iter().map(|s| s.car).collect::<Vec<_>>(), vec![6]);
        // a dry car gets none
        let mut dry = cars.clone();
        dry.iter_mut().for_each(|c| c.wet = 0.0);
        let mut w = CarWater::default();
        w.step_slots(1.0 / 60.0, &dry, 0, Vec3::ZERO, ATLAS_SLOTS);
        assert!(w.slots.is_empty());
    }
}
