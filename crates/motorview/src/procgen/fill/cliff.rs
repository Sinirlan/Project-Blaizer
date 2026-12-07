//! REMASTER world fill cliffs (#725, re-notes/12-world-fill.md 12.22): a mesa wall meshed along a smoothed curve, a
//! plateau behind its crest and a scree slope at its foot, strewn with slabs fallen off the rock layers and boulders.
//! CPU and deterministic: a seed always gives the same cliff.
//!
//! Each column across the curve follows one profile, from the scree toe up to the back slope's foot:
//! scree (concave, about 35°) → wall (leaning back about 80°) → cap rock (a lip over the wall) → crest → plateau →
//! back slope. Every column has the same rows, so the surface is one grid with smooth normals. The relief is pushed out
//! along the profile: buttresses and gullies along the curve, rock layers (ledges) level in world y, fine noise, and
//! talus cones under the gullies.
//!
//! Light [design choice]: the track's sun and ambient on each vertex's own normal (`World::lit`), scaled once per cliff
//! to the ground's baked light at its foot, so the relief shades round and the cliff sits at the world's brightness.
//! Copying the nearest 1998 vertex's colour (a hill's way) would be patchy over a wall this size.
//!
//! Material (phase 2, re-notes/09-remaster.md "Cliff material"): on the embedded rock (`Texture CLIFF`,
//! `Scene::cliff_layer`) every vertex carries the tag `CLIFF_ENV` + its share of gravel, and the shader mixes the rock
//! and the scree's gravel by it. On a track texture the cliff has no tag and is drawn as any fill piece.

use super::{CliffLook, Mesher, Rng, ScreeMark, Uv, CLIFF_ENV, CLIFF_TALUS_MAX, COLOUR_MAX};
use crate::lightsplit::CopyLight;
use crate::scene::Vertex;
use glam::{Quat, Vec3};

// [design choice, tuned by eye on track 2]
/// column spacing along the curve (m) for a short cliff; a long one gets wider columns (`BUDGET`)
const STEP: f32 = 1.0;
/// row spacing (m) down the wall
const ROW: f32 = 0.8;
/// triangles of the rock surface per cliff (the rubble comes on top, at most `RUBBLE_MAX` stones and `SLAB_MAX` slabs)
const BUDGET: usize = 60_000;
/// the wall leans back this many metres per metre of height (about 80°)
const LEAN: f32 = 0.18;
/// the cap rock: how far its edge stands out over the wall top (m), and how deep it is under the crest (m)
const LIP_OUT: f32 = 0.8;
const LIP_DEPTH: f32 = 1.2;
/// tan of the scree's angle of repose (about 35°)
const SCREE_SLOPE: f32 = 0.7;
/// the scree's height (m) at Talus 0: a fringe of stones along the foot
pub(super) const SCREE_MIN: f32 = 0.8;
/// the back slope from the plateau down to the ground: metres out per metre of drop
const BACK_RUN: f32 = 0.9;
const BACK_ROWS: usize = 3;
const RUBBLE_MAX: usize = 400;
const SLAB_MAX: usize = 120;
/// boulders under this radius (m) are a 6-sided blob instead of the 12-sided rock
const SMALL_STONE: f32 = 0.55;
// REMASTER cliff material (#725 phase 2) [design choice, tuned by eye on track 2]
/// the size (m) of the patches the gravel's share varies by
const GRAVEL_PATCH: f32 = 5.0;
/// the share of gravel at the wall's foot (dust, fading out over 1.8 m up the wall) and on a level ledge
const FOOT_DUST: f32 = 0.3;
const LEDGE_GRAVEL: f32 = 0.75;

/// The wall's lean, the cap rock's reach and the scree's slope, for `CliffLook::reach`.
pub(super) fn shape() -> (f32, f32, f32) {
    (LEAN, LIP_OUT, SCREE_SLOPE)
}

#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Scree,
    Wall,
    Lip,
    Top,
    Back,
}

/// One grid vertex before it is emitted: where it is, the zone, the side it faces, its texture v (m) and its colour factor.
#[derive(Clone, Copy)]
struct Cell {
    pos: Vec3,
    zone: Zone,
    /// the side the surface faces (for the normal's sign)
    face: Vec3,
    /// texture v in metres (world height on the wall; down the surface on the scree and the back slope)
    v: f32,
    shade: f32,
}

/// A hash of `(x, y)` under `seed`, in -1..1.
fn hash(seed: u32, x: i32, y: i32) -> f32 {
    let mut h = seed.wrapping_mul(0x9E37_79B9) ^ (x as u32).wrapping_mul(0x85EB_CA6B) ^ (y as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

/// Smooth value noise in -1..1.
fn noise(seed: u32, x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(x - xi), s(y - yi));
    let h = |dx: i32, dy: i32| hash(seed, xi as i32 + dx, yi as i32 + dy);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    lerp(lerp(h(0, 0), h(1, 0), sx), lerp(h(0, 1), h(1, 1), sx), sy)
}

/// Four octaves of `noise`, in about -1..1.
fn fbm(seed: u32, x: f32, y: f32) -> f32 {
    let (mut sum, mut amp, mut f) = (0.0, 0.5, 1.0);
    for o in 0..4 {
        sum += amp * noise(seed.wrapping_add(o * 101), x * f, y * f);
        amp *= 0.5;
        f *= 2.0;
    }
    sum / 0.9375
}

/// Brightness of a colour (Rec. 601 weights).
fn luma(c: [f32; 4]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

impl Mesher<'_> {
    /// REMASTER cliff (#725): see the module notes. `points` / `height` / `base` as `Shape::Cliff`; `layer` the rock,
    /// `top` the plateau's layer, `s` the UV scale (m per tile). Leaves the wall-top height at each point in `crest` and
    /// its scree mark in `scree` (#726).
    pub(super) fn cliff(&mut self, points: &[([f32; 2], Option<f32>)], height: f32, base: f32, look: &CliffLook, (layer, top): (f32, f32), s: f32) {
        // the control points in view space, at their wall-top height
        let ctrl: Vec<Vec3> = points.iter().map(|&([x, z], y)| Vec3::new(x, y.unwrap_or_else(|| self.w.ground(x, -z) + height), -z)).collect();
        self.crest = ctrl.iter().map(|v| v.y).collect();
        if ctrl.len() < 2 {
            return;
        }
        let seed = look.seed.wrapping_mul(7919).wrapping_add(17);
        let rough = look.rough.max(0.0);
        let depth = look.depth.max(1.0);
        let length: f32 = ctrl.windows(2).map(|w| w[0].with_y(0.0).distance(w[1].with_y(0.0))).sum();
        if length < 0.5 {
            return;
        }
        // the rows: as many per column everywhere, sized for the tallest wall and the widest scree
        let wall_max = ctrl.iter().map(|c| c.y - self.w.ground(c.x, c.z)).fold(2.0f32, f32::max);
        let talus_max = (0..ctrl.len()).map(|i| look.talus_of(i)).fold(0.0f32, f32::max);
        let n_wall = ((wall_max / ROW).ceil() as usize).clamp(4, 90);
        let n_scree = (((wall_max * talus_max).max(SCREE_MIN) / SCREE_SLOPE / (ROW * 1.5)).ceil() as usize).clamp(2, 24);
        let n_top = ((depth / (ROW * 3.0)).ceil() as usize).clamp(2, 16);
        let rows = n_scree + (n_wall + 1) + 2 + n_top + BACK_ROWS;
        let cols_max = (BUDGET / (2 * rows)).max(8);
        let step = STEP.max(length / cols_max as f32);
        let curve = super::super::aero::catmull_rom(&ctrl, step);
        let n = curve.len();
        if n < 2 {
            return;
        }
        // along the curve: arc length, outward direction (left of the drawing direction in game space; Flip: right)
        let mut along = vec![0.0f32; n];
        for j in 1..n {
            along[j] = along[j - 1] + curve[j].0.with_y(0.0).distance(curve[j - 1].0.with_y(0.0));
        }
        let mut out_dir = Vec::with_capacity(n);
        let mut last = Vec3::X;
        for j in 0..n {
            let (a, b) = (curve[j.saturating_sub(1)].0, curve[(j + 1).min(n - 1)].0);
            let d = (b - a).with_y(0.0).normalize_or_zero();
            // game left of d = (-dz, dx); in view space (z negated) that is (d.z, -d.x) of the view direction
            let o = if d == Vec3::ZERO { last } else { Vec3::new(d.z, 0.0, -d.x) * if look.flip { -1.0 } else { 1.0 } };
            last = o;
            out_dir.push(o);
        }
        let talus_at = |t: f32| {
            let k = (t.floor() as usize).min(points.len() - 1);
            let f = t - k as f32;
            let (a, b) = (look.talus_of(k), look.talus_of((k + 1).min(points.len() - 1)));
            (a + (b - a) * f).clamp(0.0, CLIFF_TALUS_MAX)
        };
        // the relief along the curve (m, before Rough): buttresses (+), gullies and narrow cracks (-), and the gully
        // share 0..1 (where talus cones gather)
        let ridge = |u: f32| 1.0 - noise(seed + 4, u / 9.0, 0.5).abs() * 1.6;
        let crack = |u: f32| (1.0 - noise(seed + 12, u / 3.5, 0.5).abs() * 7.0).max(0.0);
        let buttress = |u: f32, y: f32| 4.0 * noise(seed + 3, u / 26.0, 0.5) + 2.6 * (ridge(u) - 0.4) - 1.6 * crack(u) + 1.0 * noise(seed + 5, u / 10.0, y / 12.0);
        let gully = |u: f32| (0.6 - ridge(u)).clamp(0.0, 1.0) / 0.6;
        // a rock layer's height: the tallest wall over the number of layers; the layers are level in world y
        let band = (wall_max / look.strata.max(1.0)).max(1.5);
        let strata = |u: f32, y: f32| {
            let ph = y / band + 0.3 * noise(seed + 1, u / 40.0, 0.5);
            let fr = ph - ph.floor();
            let amp = 0.7 + 0.5 * hash(seed + 2, ph.floor() as i32, 0);
            amp * (fr.powi(4) * 1.4 - 0.3)
        };
        let y_wall_of = |y_top: f32| y_top - LIP_DEPTH;
        let t_wall = |y_wall: f32, y: f32| LIP_OUT * 0.4 + (y_wall - y) * LEAN;

        // the ground at three places per column (the wall foot, the scree toe, behind the back slope), smoothed along the
        // curve: `World::ground` is the lowest vertex near a point and jumps (past the world's edge it is the nearest
        // vertex of anything), and every scree row reading it made spikes
        let mut feet = Vec::with_capacity(n);
        for j in 0..n {
            let (c, place) = curve[j];
            let o = out_dir[j];
            let ground = |t: f32| self.w.ground(c.x + o.x * t, c.z + o.z * t);
            let talus = talus_at(place);
            let y_wall = y_wall_of(c.y);
            let guess = (c.y - ground(0.0)).max(2.0);
            let g0 = ground(t_wall(y_wall, c.y - guess * (1.0 - talus)));
            let scree_h = (talus * (c.y - g0).max(2.0)).max(SCREE_MIN);
            let toe = ground(t_wall(y_wall, g0 + scree_h) + scree_h / SCREE_SLOPE * 1.2);
            let back = ground(-(depth + (c.y - ground(-depth)).max(1.0) * BACK_RUN));
            feet.push([g0, toe, back]);
        }
        let reach = ((8.0 / step).ceil() as usize).max(1);
        let smooth: Vec<[f32; 3]> = (0..n)
            .map(|j| {
                let (a, b) = (j.saturating_sub(reach), (j + reach).min(n - 1));
                let k = (b - a + 1) as f32;
                std::array::from_fn(|i| feet[a..=b].iter().map(|f| f[i]).sum::<f32>() / k)
            })
            .collect();

        // the ends: the wall top sinks towards the foot over `taper` m (a ridge's end, not a cut profile); 0 = cut
        let total = along[n - 1];
        let taper = look.taper.max(0.0).min(total * 0.45);
        let end = |u: f32| if taper <= 0.0 { 1.0 } else {
            let x = ((u.min(total - u)) / taper).clamp(0.0, 1.0);
            0.12 + 0.88 * x * x * (3.0 - 2.0 * x)
        };

        // the grid
        let mut grid: Vec<Vec<Cell>> = Vec::with_capacity(n);
        let mut foot = Vec::with_capacity(n);
        for j in 0..n {
            let (c, place) = curve[j];
            let (o, u) = (out_dir[j], along[j]);
            let at = |t: f32, y: f32| Vec3::new(c.x + o.x * t, y, c.z + o.z * t);
            let talus = talus_at(place);
            let [g0, toe, gb] = smooth[j];
            let y_top = g0 + (c.y - g0) * end(u);
            let y_wall = y_wall_of(y_top);
            let h_wall = (y_top - g0).max(2.0);
            let y_scree = (g0 + (talus * h_wall).max(SCREE_MIN)).min(y_wall - 0.5);
            let scree_h = (y_scree - g0).max(0.1);
            // the toe never above the scree top (a cliff on a slope that rises in front of it)
            let toe = toe.min(y_scree - 0.3);
            let t_foot = t_wall(y_wall, y_scree);
            let run = scree_h / SCREE_SLOPE * 1.2;
            let bump = buttress(u, y_scree);
            let gul = gully(u);
            foot.push((toe, scree_h));
            let mut col = Vec::with_capacity(rows);
            // scree, toe first (f = 1 at the toe, towards 0 at the wall), concave, between the smoothed foot and toe;
            // talus cones under the gullies
            for i in 0..n_scree {
                let f = 1.0 - i as f32 / n_scree as f32;
                let t = t_foot + run * f;
                let mut y = toe + base * f + (y_scree - toe) * (1.0 - f).powf(1.6);
                y += rough * (1.4 * gul * (1.0 - f) * (scree_h / 4.0).min(1.0) + 0.25 * fbm(seed + 7, u / 2.0, t / 2.0) * (1.0 - f * 0.7));
                let push = rough * bump * (1.0 - f).powi(2);
                let slope = (o + Vec3::Y * 1.4).normalize();
                col.push(Cell { pos: at(t + push, y), zone: Zone::Scree, face: slope, v: 0.0, shade: 1.07 + 0.05 * fbm(seed + 8, u / 3.0, t / 3.0) });
            }
            // wall, scree top to wall top
            for i in 0..=n_wall {
                let y = y_scree + (y_wall - y_scree) * i as f32 / n_wall as f32;
                // the ledges and the fine relief fade out over a metre at the foot and the top
                let fade = ((y - y_scree) / 1.5).clamp(0.0, 1.0) * ((y_wall - y) / 1.0).clamp(0.0, 1.0);
                let push = rough * (buttress(u, y) + fade * (strata(u, y) + 0.45 * fbm(seed + 9, u / 2.7, y / 2.7)));
                let dark = 0.2 * gul + 0.18 * crack(u) + 0.15 * (1.0 - ((y - y_scree) / 2.5).clamp(0.0, 1.0));
                let shade = (1.0 + 0.08 * noise(seed + 6, 0.5, y / 1.9) - dark).max(0.4);
                col.push(Cell { pos: at(t_wall(y_wall, y) + push, y), zone: Zone::Wall, face: o, v: y, shade });
            }
            // the cap rock's edge, then the crest
            let lip = rough * (buttress(u, y_top) + 0.3 * fbm(seed + 10, u / 2.0, 0.5));
            col.push(Cell { pos: at(LIP_OUT + lip, y_top - LIP_DEPTH * 0.35), zone: Zone::Lip, face: o, v: y_top - LIP_DEPTH * 0.35, shade: 1.03 });
            col.push(Cell { pos: at(lip * 0.8, y_top), zone: Zone::Lip, face: (o + Vec3::Y).normalize(), v: y_top, shade: 1.03 });
            // plateau, the relief fading in from the edge
            for i in 1..=n_top {
                let t = -depth * i as f32 / n_top as f32;
                let edge = (t / 4.0).exp();
                let y = y_top + rough * 0.4 * fbm(seed + 11, u / 6.0, t / 6.0) * (1.0 - edge);
                col.push(Cell { pos: at(t + lip * edge, y), zone: Zone::Top, face: Vec3::Y, v: y_top, shade: 1.0 });
            }
            // back slope down to the (smoothed) ground behind
            let t_back = -(depth + (y_top - gb).max(1.0) * BACK_RUN);
            for i in 1..=BACK_ROWS {
                let f = i as f32 / BACK_ROWS as f32;
                let t = -depth + (t_back + depth) * f;
                let y = y_top + (gb + base - y_top) * f.powf(1.25);
                col.push(Cell { pos: at(t, y), zone: Zone::Back, face: (Vec3::Y - o).normalize(), v: 0.0, shade: 0.95 });
            }
            // texture v down the surface on the scree (from the scree top's height) and the back slope (from the crest)
            let wall0 = n_scree;
            let mut acc = col[wall0].pos.y;
            for i in (0..wall0).rev() {
                acc -= col[i].pos.distance(col[i + 1].pos);
                col[i].v = acc;
            }
            let back0 = rows - BACK_ROWS - 1;
            let mut acc = y_top;
            for i in back0 + 1..rows {
                acc -= col[i].pos.distance(col[i - 1].pos);
                col[i].v = acc;
            }
            grid.push(col);
        }
        // the editor's scree handles (#726): per point, wall row 0 of its column; the wall height before the end taper
        // [design choice: a handle at a tapered end keeps the full travel, like the crest handle above it]
        self.scree = (0..ctrl.len())
            .map(|i| {
                let off = |j: &usize| (curve[*j].1 - i as f32).abs();
                let j = (0..n).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(0);
                let (top, foot) = (grid[j][n_scree].pos, smooth[j][0]);
                ScreeMark { top: [top.x, top.y, -top.z], foot, wall: (ctrl[i].y - foot).max(2.0) }
            })
            .collect();

        // smooth normals from the grid, facing each vertex's side
        let normal = |j: usize, k: usize| {
            let (j0, j1) = (j.saturating_sub(1), (j + 1).min(n - 1));
            let (k0, k1) = (k.saturating_sub(1), (k + 1).min(rows - 1));
            let a = grid[j1][k].pos - grid[j0][k].pos;
            let b = grid[j][k1].pos - grid[j][k0].pos;
            let nn = a.cross(b).normalize_or_zero();
            let face = grid[j][k].face;
            if nn == Vec3::ZERO { face } else if nn.dot(face) < 0.0 { -nn } else { nn }
        };
        let normals: Vec<Vec<Vec3>> = (0..n).map(|j| (0..rows).map(|k| normal(j, k)).collect()).collect();
        // REMASTER cliff material (#725 phase 2) [design choice, tuned by eye on track 2]: the share of gravel at each
        // vertex (0 rock .. 1 gravel). The scree is gravel, but rock shows through at the wall foot and where it is
        // steep, and more gravel lies under the gullies; the wall is rock, but for the dust at its foot and the gravel
        // on its ledges; the plateau (without a `Top` texture) is a patchy mix, rock at its edge
        let step_of = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let top0 = rows - BACK_ROWS - n_top;
        let weight = |j: usize, k: usize| {
            let cell = &grid[j][k];
            let flat = step_of(0.45, 0.8, normals[j][k].y);
            let patch = fbm(seed + 13, (cell.pos.x + cell.pos.y * 0.7) / GRAVEL_PATCH, (cell.pos.z + cell.pos.y * 0.7) / GRAVEL_PATCH);
            let w = match cell.zone {
                Zone::Scree => {
                    let ramp = step_of(0.0, 0.4, 1.0 - k as f32 / n_scree as f32);
                    (0.25 + 0.75 * ramp) * (0.4 + 0.6 * flat) + 0.3 * patch * (1.0 - 0.6 * ramp) + 0.15 * gully(along[j])
                }
                Zone::Wall => {
                    let foot = FOOT_DUST * (1.0 - step_of(0.0, 1.8, cell.pos.y - grid[j][n_scree].pos.y));
                    let w = foot.max(LEDGE_GRAVEL * step_of(0.5, 0.8, normals[j][k].y));
                    w + 0.25 * patch * (w * 4.0).min(1.0)
                }
                Zone::Lip => 0.0,
                Zone::Top => (0.45 + 0.4 * patch) * step_of(0.0, 0.35, (k + 1 - top0) as f32 / n_top as f32),
                Zone::Back => 0.3 + 0.5 * flat + 0.2 * patch,
            };
            w.clamp(0.0, 1.0)
        };
        let weights: Vec<Vec<f32>> = (0..n).map(|j| (0..rows).map(|k| weight(j, k)).collect()).collect();
        // the cliff's light level: the ground's baked light at its foot against the sun-and-ambient formula there
        let k_light = {
            let (c0, o0) = (curve[0].0, out_dir[0]);
            let p = Vec3::new(c0.x + o0.x * 3.0, foot[0].0 + 0.1, c0.z + o0.z * 3.0);
            let (baked, formula) = (self.w.light(p, Vec3::Y).0, self.w.lit(Vec3::Y).0);
            (luma(baked) / luma(formula).max(1e-3)).clamp(0.5, 1.6)
        };
        let tint = Vec3::from(look.tint).max(Vec3::ZERO) * k_light;
        // texture u: from the distance along each row over the surface (the tapered ends and the relief do not stretch it)
        let mut run = vec![vec![0.0f32; rows]; n];
        for j in 1..n {
            for k in 0..rows {
                run[j][k] = run[j - 1][k] + grid[j][k].pos.distance(grid[j - 1][k].pos);
            }
        }
        // (phase 2) one u per column, the mean of the wall's rows: a u of its own per row sheared the texture between
        // rows of unlike relief, a herringbone along the quads' diagonals once the texture has detail
        let wall_rows = n_scree..=n_scree + n_wall;
        let u_col: Vec<f32> = run.iter().map(|r| r[wall_rows.clone()].iter().sum::<f32>() / (n_wall + 1) as f32).collect();
        let uv = |j: usize, _k: usize, cell: &Cell, plateau: bool| if plateau { [cell.pos.x / s, cell.pos.z / s] } else { [u_col[j] / s, -cell.v / s] };
        for j in 0..n - 1 {
            for k in 0..rows - 1 {
                let q = [(j, k), (j + 1, k), (j + 1, k + 1), (j, k + 1)];
                let plateau = grid[j][k].zone == Zone::Top && grid[j][k + 1].zone == Zone::Top;
                let l = if plateau { top } else { layer };
                // the tag: on the rock the share of gravel with it; the scree's (all gravel) or none as the layer says
                let tag = self.mat_env(l);
                let rock = tag > 0.0 && tag < CLIFF_ENV + 0.5;
                let env = q.map(|(a, b)| if rock { CLIFF_ENV + weights[a][b] } else { tag });
                let v = q.map(|(a, b)| (grid[a][b], normals[a][b], uv(a, b, &grid[a][b], plateau)));
                // the diagonal along the shorter span keeps folds sharp
                let tris = if v[0].0.pos.distance(v[2].0.pos) <= v[1].0.pos.distance(v[3].0.pos) { [[0, 1, 2], [0, 2, 3]] } else { [[0, 1, 3], [1, 2, 3]] };
                for t in tris {
                    self.lit_tri(t.map(|i| v[i].0.pos), t.map(|i| v[i].1), t.map(|i| v[i].2), t.map(|i| v[i].0.shade), (l, t.map(|i| env[i])), tint);
                }
            }
        }
        // end caps: the profile closed along the ground, flat
        for (j, sign) in [(0usize, -1.0f32), (n - 1, 1.0)] {
            let (c, o) = (curve[j].0, out_dir[j]);
            let tangent = Vec3::new(-o.z, 0.0, o.x) * if look.flip { -1.0 } else { 1.0 };
            let cap: Vec<Vec3> = grid[j].iter().map(|cell| cell.pos).collect();
            let flat: Vec<[f32; 2]> = cap.iter().map(|p| [(*p - c).dot(o), p.y]).collect();
            let hint = tangent * sign;
            for t in super::triangulate(&flat) {
                let p = t.map(|i| cap[i]);
                let nn = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                let nn = if nn.dot(hint) < 0.0 { -nn } else { nn };
                self.lit_tri(p, [nn; 3], t.map(|i| [flat[i][0] / s, -flat[i][1] / s]), [0.9; 3], (layer, [self.mat_env(layer); 3]), tint);
            }
        }
        self.rubble(&grid, &normals, &along, &out_dir, &foot, n_scree, look, (seed, band, length), layer, tint, s);
    }

    /// One triangle with per-vertex normals `nrm`, lit by the track's sun and ambient on each (`World::lit`) × `shade` ×
    /// `tint`; turned so its winding agrees with the normals. `env`: each corner's tag (the cliff material's, or 0).
    fn lit_tri(&mut self, p: [Vec3; 3], nrm: [Vec3; 3], uv: [[f32; 2]; 3], shade: [f32; 3], (layer, env): (f32, [f32; 3]), tint: Vec3) {
        let (mut p, mut nrm, mut uv, mut shade, mut env) = (p, nrm, uv, shade, env);
        let flat = (p[1] - p[0]).cross(p[2] - p[0]);
        if flat.length_squared() < 1e-10 {
            return;
        }
        if flat.dot(nrm[0] + nrm[1] + nrm[2]) < 0.0 {
            p.swap(1, 2);
            nrm.swap(1, 2);
            uv.swap(1, 2);
            shade.swap(1, 2);
            env.swap(1, 2);
        }
        for k in 0..3 {
            let (c, share): ([f32; 4], CopyLight) = self.w.lit(nrm[k]);
            let m = tint * shade[k];
            let color = [(c[0] * m.x).clamp(0.0, COLOUR_MAX), (c[1] * m.y).clamp(0.0, COLOUR_MAX), (c[2] * m.z).clamp(0.0, COLOUR_MAX), 1.0];
            self.out.push(Vertex { pos: p[k].into(), uv: uv[k], color, layer, normal: nrm[k].into(), env: env[k] });
            self.shares.push(share);
        }
    }

    /// The fallen rock on the scree: slabs broken off the layers near the wall foot and in the gully mouths, and boulders
    /// that grow larger down the slope (the big ones roll furthest) and gather under the gullies, some past the toe.
    #[allow(clippy::too_many_arguments)]
    fn rubble(&mut self, grid: &[Vec<Cell>], normals: &[Vec<Vec3>], along: &[f32], out_dir: &[Vec3], foot: &[(f32, f32)], n_scree: usize, look: &CliffLook, (seed, band, length): (u32, f32, f32), layer: f32, tint: Vec3, s: f32) {
        let amount = look.rubble.max(0.0);
        let size = look.rubble_size.max(0.05);
        let n = grid.len();
        if amount <= 0.0 || n < 2 {
            return;
        }
        let mean_scree = foot.iter().map(|f| f.1).sum::<f32>() / n as f32;
        let mut rng = Rng(seed.wrapping_mul(2_654_435_761) | 1);
        // a point on the scree at column j, f = 0 at the wall foot .. 1 at the toe
        let on_scree = |j: usize, f: f32| {
            let r = (1.0 - f.clamp(0.0, 1.0)) * n_scree as f32;
            let k = (r.floor() as usize).min(n_scree - 1);
            let w = r - k as f32;
            (grid[j][k].pos.lerp(grid[j][k + 1].pos, w), normals[j][k].lerp(normals[j][k + 1], w).normalize_or(Vec3::Y))
        };
        let gully_at = |j: usize| (0.6 - (1.0 - noise(seed + 4, along[j] / 8.0, 0.5).abs() * 1.6)).clamp(0.0, 1.0) / 0.6;
        let pick = |rng: &mut Rng| loop {
            let j = ((rng.next() * n as f32) as usize).min(n - 1);
            if rng.next() < 0.35 + 0.65 * gully_at(j) {
                break j;
            }
        };
        // (phase 2) lit as the wall is, each face by the sun and ambient on its own normal: one top-lit colour shaded
        // by the face's tilt left the slabs and boulders dark beside the wall
        self.sunlit = Some(tint * 1.02);
        // slabs: blocks a layer thick, tilted and half sunk, near the wall
        let slabs = ((amount * length / 16.0 * (0.4 + (mean_scree / 6.0).min(1.5))).round() as usize).min(SLAB_MAX);
        for _ in 0..slabs {
            let j = pick(&mut rng);
            let (p, nrm) = on_scree(j, rng.next() * 0.45);
            let w = (size * band * rng.range(0.45, 0.9)).clamp(0.8, 7.0);
            let (h, d) = (w * rng.range(0.3, 0.55), w * rng.range(0.55, 0.95));
            // lying on the slope (half way to its normal), then turned and tipped a little; a third of it buried
            let lie = Quat::from_rotation_arc(Vec3::Y, (Vec3::Y + nrm).normalize_or(Vec3::Y));
            let q = lie * Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU)) * Quat::from_rotation_x(rng.range(-0.25, 0.25)) * Quat::from_rotation_z(rng.range(-0.25, 0.25));
            let centre = p - nrm * (h * 0.2);
            let mut corner = [[[Vec3::ZERO; 2]; 2]; 2];
            for (ix, sx) in [-0.5f32, 0.5].into_iter().enumerate() {
                for (iy, sy) in [-0.5f32, 0.5].into_iter().enumerate() {
                    for (iz, sz) in [-0.5f32, 0.5].into_iter().enumerate() {
                        let jit = |rng: &mut Rng| 1.0 + rng.range(-0.15, 0.15);
                        corner[ix][iy][iz] = centre + q * Vec3::new(sx * w * jit(&mut rng), sy * h * jit(&mut rng), sz * d * jit(&mut rng));
                    }
                }
            }
            let c = corner;
            // five faces (the bottom is buried)
            let faces = [
                [c[0][1][0], c[1][1][0], c[1][1][1], c[0][1][1]],
                [c[0][0][0], c[1][0][0], c[1][1][0], c[0][1][0]],
                [c[1][0][1], c[0][0][1], c[0][1][1], c[1][1][1]],
                [c[0][0][1], c[0][0][0], c[0][1][0], c[0][1][1]],
                [c[1][0][0], c[1][0][1], c[1][1][1], c[1][1][0]],
            ];
            for f in faces {
                let mid = (f[0] + f[1] + f[2] + f[3]) / 4.0;
                self.quad(f, Uv::World(s).face(f), layer, Some(mid - centre));
            }
        }
        // boulders
        let stones = ((amount * length * (0.3 + (mean_scree / 6.0).min(1.5) * 1.2)).round() as usize).min(RUBBLE_MAX);
        for _ in 0..stones {
            let j = pick(&mut rng);
            let f = rng.next().powf(0.7);
            let scale = (foot[j].1 / 6.0).clamp(0.5, 1.5);
            let r = size * (0.25 + 0.9 * f.powf(1.5)) * rng.range(0.6, 1.25) * scale;
            let (mut p, mut nrm) = on_scree(j, f);
            // some roll past the toe onto the ground
            if rng.next() < 0.15 {
                let (toe, _) = on_scree(j, 1.0);
                let q = toe + out_dir[j] * rng.range(0.5, 4.0) * r.max(0.5);
                p = Vec3::new(q.x, foot[j].0, q.z);
                nrm = Vec3::Y;
            }
            let at = p + nrm * r * 0.25;
            let radii = Vec3::new(r, r * rng.range(0.55, 0.8), r * rng.range(0.75, 1.0));
            self.turn = Some((at, Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU))));
            if r >= SMALL_STONE {
                self.rock(at, radii, &mut rng, (layer, Uv::World(s)));
            } else {
                self.blob(at, radii, 0.2, 6, &mut rng, (layer, Uv::World(s)));
            }
            self.turn = None;
        }
        self.sunlit = None;
    }
}
