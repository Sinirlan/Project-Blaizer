//! REMASTER rain (#201 phase 2) [design choice, not in the original]: the wet road. The world triangles that lie on a
//! paved COL surface (`motor_sim::world::PAVED`: asphalt, concrete, sidewalk, kerbing) are drawn a second time over
//! the road in a wet race (wet.wgsl `fs_wet`, render.rs `Pass::Wet`), like the skid marks: the same vertices and
//! vertex shader give the same depth, so the depth test keeps the cars, walls and tunnels out, per sample under MSAA,
//! and the wet edges follow the road's own triangles. (A top-down road map cannot tell a car roof from the road under
//! it.) The classification is `scene::road_lines`'s: an upward-facing triangle whose centroid has paved ground within
//! `NEAR` metres.
//!
//! #201 phase 4e: with the race's centre line, each copied vertex carries its road coordinates in its `uv` (unused by
//! `fs_wet`): x the share of the lap (0..1, unwrapped across the finish line within a triangle), y the signed metres across
//! the line (`OFF_LINE` for a triangle off the line). `wet_puddle` lays its noise out in them, stretched along the road.

use crate::scene::Vertex;
use glam::{Vec2, Vec3};
use motor_sim::race::Centreline;

/// how far the paved COL surface may lie from a world triangle's centroid (m; `scene::road_lines` uses the same)
pub const NEAR: f32 = 0.3;
/// the least |n.y| of a road triangle (steeper ones are walls and kerb faces)
const MIN_UP: f32 = 0.7;

/// The triangles of `tris` (view space, game z negated, as `Scene::tris`) to draw wet: upward-facing, and
/// `paved_at(centroid)` (view space) says the ground there is paved. Copied unchanged; with per copy the index of the
/// triangle of `tris` it copies (#699: a hide box's cut, `Scene::wet_cut`).
pub fn wet_road(tris: &[Vertex], paved_at: impl Fn(Vec3) -> bool) -> (Vec<Vertex>, Vec<u32>) {
    let (mut out, mut src) = (Vec::new(), Vec::new());
    for (i, t) in tris.as_chunks::<3>().0.iter().enumerate() {
        let p: [Vec3; 3] = std::array::from_fn(|k| Vec3::from(t[k].pos));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n.y.abs() < MIN_UP {
            continue;
        }
        if paved_at((p[0] + p[1] + p[2]) / 3.0) {
            out.extend_from_slice(t);
            src.push(i as u32);
        }
    }
    (out, src)
}

/// `wet_road` over the sim's world: a ray from 0.5 m above to 0.5 m below the centroid finds a paved face within `NEAR`.
/// With the race's centre `line`, the copies carry their road coordinates (`road_coords`).
pub fn wet_road_of(tris: &[Vertex], world: &motor_sim::world::World, line: Option<&Centreline>) -> (Vec<Vertex>, Vec<u32>) {
    let flip = Vec3::new(1.0, 1.0, -1.0);
    let (mut out, src) = wet_road(tris, |c| {
        let c = c * flip;
        world.raycast(c + Vec3::Y * 0.5, c - Vec3::Y * 0.5).is_some_and(|h| world.materials.get(h.material).is_some_and(|m| m.paved) && (h.point.y - c.y).abs() < NEAR)
    });
    if let Some(line) = line {
        // (neighbouring triangles lie close together: each search starts at the last one's sample)
        let hint = std::cell::Cell::new(None);
        road_coords(&mut out, line.length, |p| {
            let (i, s) = line.nearest_hint(p * flip, hint.get(), HINT_REACH);
            hint.set(Some(i));
            let (at, dir) = line.at(s);
            (s, at, dir)
        });
    }
    (out, src)
}

/// REMASTER hide boxes (#699): the wet road `road` (with its source triangles `src`, `wet_road`) without the copies of the
/// world triangles `hidden` says a hide box hides (drawn with the world fill); None when it hides none of them.
pub fn cut(road: &[Vertex], src: &[u32], hidden: impl Fn(usize) -> bool) -> Option<Vec<Vertex>> {
    if src.len() * 3 != road.len() || !src.iter().any(|&t| hidden(t as usize)) {
        return None;
    }
    Some(road.as_chunks::<3>().0.iter().zip(src).filter(|&(_, &t)| !hidden(t as usize)).flat_map(|(v, _)| *v).collect())
}

/// how far from the hinted line sample a vertex may lie before the whole lap is searched (m)
const HINT_REACH: f32 = 25.0;

/// `uv.y` of a vertex off the line (`wet_puddle` keeps its world-space noise there)
pub const OFF_LINE: f32 = 1.0e4;
/// how far the nearest arc may jump within one triangle, times its longest edge, before the triangle counts as off the
/// line (its corners project onto different parts of the lap: a pit lane, a car park beside a hairpin)
const ARC_SPREAD: f32 = 3.0;

/// The road coordinates of every vertex of `tris` (view space) on a line `len` metres long: `line_at(pos)` gives the arc
/// length of the line point nearest the vertex, that point and the line's direction there (game space). `uv.x` = share of
/// the lap, `uv.y` = signed metres across the line (to the right of its direction positive, measured level).
pub fn road_coords(tris: &mut [Vertex], len: f32, line_at: impl Fn(Vec3) -> (f32, Vec3, Vec3)) {
    let flip = Vec3::new(1.0, 1.0, -1.0);
    let len = len.max(1e-3);
    for t in tris.as_chunks_mut::<3>().0 {
        let mut c = [(0.0f32, 0.0f32); 3];
        for k in 0..3 {
            let p = Vec3::from(t[k].pos);
            let (s, at, dir) = line_at(p);
            let right = Vec3::new(dir.z, 0.0, -dir.x).normalize_or_zero();
            c[k] = (s, (p * flip - at).dot(right));
        }
        // unwrap across the finish line: each corner within half a lap of the first
        for k in 1..3 {
            let d = c[k].0 - c[0].0;
            if d > 0.5 * len {
                c[k].0 -= len;
            } else if d < -0.5 * len {
                c[k].0 += len;
            }
        }
        let edge = (0..3).map(|k| Vec3::from(t[k].pos).distance(Vec3::from(t[(k + 1) % 3].pos))).fold(0.0, f32::max);
        let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x.0), hi.max(x.0)));
        let off = hi - lo > ARC_SPREAD * edge.max(1.0);
        for (v, (s, across)) in t.iter_mut().zip(c) {
            v.uv = if off { [0.0, OFF_LINE] } else { [s / len, across] };
        }
    }
}

/// The road coordinates of `p` (game space) on `line`, as `road_coords` gives a vertex: x the share of the lap, y the signed
/// metres across the line (right of its direction positive, level). `hint`: the last call's sample (`Centreline::nearest_hint`),
/// updated.
pub fn road_at(line: &Centreline, p: Vec3, hint: &mut Option<usize>) -> Vec2 {
    let (i, s) = line.nearest_hint(p, *hint, HINT_REACH);
    *hint = Some(i);
    let (at, dir) = line.at(s);
    let right = Vec3::new(dir.z, 0.0, -dir.x).normalize_or_zero();
    Vec2::new(s / line.length.max(1e-3), (p - at).dot(right))
}

/// REMASTER rain (#656): the puddle noise's settings, wet.wgsl's `WET_PUDDLE_*` and `WET_BAND_*` constants (the Constants
/// page's overrides included; the GPU takes those at "Rebuild shaders").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuddleNoise {
    pub scale: f32,
    pub detail: f32,
    pub mix: f32,
    pub flat: f32,
    pub edge: f32,
    pub stretch: f32,
    pub near: f32,
    pub far: f32,
}

const PUDDLE_CONSTS: [&str; 8] = ["WET_PUDDLE_SCALE", "WET_PUDDLE_DETAIL", "WET_PUDDLE_MIX", "WET_PUDDLE_FLAT", "WET_PUDDLE_EDGE", "WET_BAND_STRETCH", "WET_BAND_NEAR", "WET_BAND_FAR"];

impl PuddleNoise {
    /// The values the wet road is drawn with now.
    pub fn current() -> PuddleNoise {
        static SOURCE: std::sync::OnceLock<[f32; 8]> = std::sync::OnceLock::new();
        let source = SOURCE.get_or_init(|| PUDDLE_CONSTS.map(|n| wgsl_const(include_str!("../wet.wgsl"), n).unwrap_or_else(|| panic!("wet.wgsl: no const {n}"))));
        let v: [f32; 8] = std::array::from_fn(|k| {
            motor_tune::wgsl::get("wet.wgsl", PUDDLE_CONSTS[k]).and_then(|s| motor_tune::catalog::parse_num(&s)).map_or(source[k], |x| x as f32)
        });
        PuddleNoise { scale: v[0], detail: v[1], mix: v[2], flat: v[3], edge: v[4], stretch: v[5], near: v[6], far: v[7] }
    }
}

/// The number of `const NAME: f32 = V;` in the WGSL `src`.
fn wgsl_const(src: &str, name: &str) -> Option<f32> {
    src.lines().find_map(|l| {
        let r = l.trim_start().strip_prefix("const ")?.strip_prefix(name)?;
        let v = r.strip_prefix(':')?.split_once('=')?.1.split(';').next()?;
        motor_tune::catalog::parse_num(v).map(|x| x as f32)
    })
}

/// wet.wgsl `wet_hash_cell`: the lattice value (0..1) of the whole cell `c`, pcg2d.
fn hash_cell(c: Vec2) -> f32 {
    const M: u32 = 1664525;
    let mut v = [c.x as i32 as u32, c.y as i32 as u32].map(|x| x.wrapping_mul(M).wrapping_add(1013904223));
    for _ in 0..2 {
        v[0] = v[0].wrapping_add(v[1].wrapping_mul(M));
        v[1] = v[1].wrapping_add(v[0].wrapping_mul(M));
        v = v.map(|x| x ^ (x >> 16));
    }
    (v[0] >> 8) as f32 / 16_777_216.0
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// wet.wgsl `wet_noise`
fn noise(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let [a, b, c, d] = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE].map(|o| hash_cell(i + o));
    mix(mix(a, b, u.x), mix(c, d, u.x), u.y)
}

/// wet.wgsl `wet_noise_lap`: cells along x wrap after `n`
fn noise_lap(q: Vec2, n: f32) -> f32 {
    let i = q.floor();
    let f = q - i;
    let u = f * f * (3.0 - 2.0 * f);
    let x0 = i.x - n * (i.x / n).floor();
    let x1 = if x0 + 1.0 >= n { 0.0 } else { x0 + 1.0 };
    let a = hash_cell(Vec2::new(x0, i.y));
    let b = hash_cell(Vec2::new(x1, i.y));
    let c = hash_cell(Vec2::new(x0, i.y + 1.0));
    let d = hash_cell(Vec2::new(x1, i.y + 1.0));
    mix(mix(a, b, u.x), mix(c, d, u.x), u.y)
}

/// REMASTER rain (#656): how much of the ground at `p` (view space, as the wet road's vertices) stands in a puddle, 0..1,
/// as wet.wgsl `wet_puddle` draws it (its CPU copy: a change there comes here too). `ny`: the ground's normal y; `road`: its
/// road coordinates (`road_at`); `amount`: the look's puddles (`WeatherLook::puddles`); `lap`: the lap the road coordinates
/// span (`Scene::wet_lap`, 0 = none). Without the tyres' film (`wet_film`: a puddle a wheel just drove through) and shelter.
pub fn puddle_at(k: &PuddleNoise, amount: f32, lap: f32, p: Vec3, ny: f32, road: Vec2) -> f32 {
    if amount <= 0.0 {
        return 0.0;
    }
    let xz = Vec2::new(p.x, p.z);
    let mut v = mix(noise(xz / k.scale), noise(xz / k.detail + Vec2::new(17.3, 5.1)), k.mix);
    if lap > 0.0 {
        let on = 1.0 - smoothstep(k.near, k.far, road.y.abs());
        if on > 0.0 {
            let n1 = (lap / (k.scale * k.stretch)).round().max(1.0);
            let n2 = (lap / (k.detail * k.stretch)).round().max(1.0);
            let b1 = noise_lap(Vec2::new(road.x * n1, road.y / k.scale), n1);
            let b2 = noise_lap(Vec2::new(road.x * n2, road.y / k.detail + 5.1), n2);
            v = mix(v, mix(b1, b2, k.mix), on);
        }
    }
    let th = 1.0 - 0.5 * amount.clamp(0.0, 1.0) + 0.025;
    smoothstep(th - 0.5 * k.edge, th + 0.5 * k.edge, v) * smoothstep(k.flat, 0.995, ny)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #656: the puddle hash is wet.wgsl's pcg2d (values from an independent Python port), negative cells included; the
    /// constants come out of wet.wgsl; the band noise wraps with the lap; no puddles without the look's amount or on a slope.
    #[test]
    fn puddle_noise_matches_the_shader() {
        for (c, want) in [((0.0, 0.0), 0.097_231_924), ((1.0, 0.0), 0.616_393_15), ((-3.0, 7.0), 0.966_399_2), ((12345.0, -678.0), 0.538_717_15)] {
            assert_eq!(hash_cell(Vec2::new(c.0, c.1)), want, "{c:?}");
        }
        assert_eq!(wgsl_const(include_str!("../wet.wgsl"), "WET_PUDDLE_SCALE"), Some(3.0));
        let k = PuddleNoise::current();
        assert!(k.scale > 0.0 && k.detail > 0.0 && k.far > k.near, "{k:?}");
        let n = 37.0;
        for q in [Vec2::new(0.3, 1.7), Vec2::new(36.6, -2.2)] {
            assert!((noise_lap(q, n) - noise_lap(q + Vec2::new(n, 0.0), n)).abs() < 1e-4);
        }
        // a lap's worth of road coordinates down the middle of the road: some of it a puddle, not all
        let mask: Vec<f32> = (0..2000).map(|i| puddle_at(&k, 0.5, 1000.0, Vec3::new(i as f32, 0.0, 0.0), 1.0, Vec2::new(i as f32 / 2000.0, 1.0))).collect();
        let wet = mask.iter().filter(|&&m| m > 0.5).count();
        assert!(wet > 50 && wet < 1500, "{wet} of 2000 in a puddle");
        assert!(mask.iter().all(|&m| (0.0..=1.0).contains(&m)));
        assert_eq!(puddle_at(&k, 0.0, 1000.0, Vec3::ZERO, 1.0, Vec2::ZERO), 0.0);
        assert!((0..2000).all(|i| puddle_at(&k, 0.5, 1000.0, Vec3::ZERO, 0.9, Vec2::new(i as f32 / 2000.0, 0.0)) == 0.0));
    }

    fn tri(p: [[f32; 3]; 3]) -> [Vertex; 3] {
        p.map(|pos| Vertex { pos, uv: [0.0; 2], color: [1.0; 4], layer: 0.0, normal: [0.0, 1.0, 0.0], env: 0.0 })
    }

    /// Flat triangles over paved ground are kept whole (either winding); walls and unpaved ground are left out.
    #[test]
    fn keeps_paved_up_facing_triangles() {
        let road = tri([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let road_cw = tri([[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]);
        let wall = tri([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let grass = tri([[10.0, 0.0, 0.0], [11.0, 0.0, 0.0], [10.0, 0.0, 1.0]]);
        let tris: Vec<Vertex> = [road, road_cw, wall, grass].concat();
        let (wet, src) = wet_road(&tris, |c| c.x < 5.0);
        assert_eq!(wet.len(), 6);
        assert_eq!(src, [0, 1]);
        let bytes = |v: &[Vertex]| bytemuck::cast_slice::<Vertex, u8>(v).to_vec();
        assert_eq!(bytes(&wet[..3]), bytes(&road));
        assert_eq!(bytes(&wet[3..]), bytes(&road_cw));
        // #699: a hidden source leaves its copy out of the cut; hiding none of them makes no cut
        assert!(cut(&wet, &src, |t| t == 2).is_none());
        let kept = cut(&wet, &src, |t| t == 0).expect("a hidden road triangle cuts the wet road");
        assert_eq!(bytes(&kept), bytes(&road_cw));
        assert_eq!(cut(&wet, &src, |t| t < 2).map(|v| v.len()), Some(0));
    }

    /// A straight line along game +z, 100 m a lap (view z = -game z): road coordinates are the share of the lap and the
    /// metres to the right; a triangle across the finish line is unwrapped; one whose corners land on far-apart arcs is
    /// marked off the line.
    #[test]
    fn road_coords_unwrap_the_lap_and_mark_off_line() {
        let line = |p: Vec3| {
            let g = p * Vec3::new(1.0, 1.0, -1.0);
            let s = g.z.rem_euclid(100.0);
            (s, Vec3::new(0.0, 0.0, s), Vec3::Z)
        };
        // game (x, z) -> view (x, -z)
        let at = |x: f32, z: f32| [x, 0.0, -z];
        let mut tris: Vec<Vertex> = [tri([at(1.0, 10.0), at(2.0, 10.0), at(1.0, 11.0)]), tri([at(-1.0, 99.5), at(1.0, 99.5), at(0.0, 100.5)]), tri([at(0.0, 10.0), at(1.0, 10.0), at(0.0, 60.0)])].concat();
        road_coords(&mut tris, 100.0, line);
        let uv = |k: usize| tris[k].uv;
        assert!((uv(0)[0] - 0.10).abs() < 1e-5 && (uv(0)[1] - 1.0).abs() < 1e-5);
        assert!((uv(1)[1] - 2.0).abs() < 1e-5 && (uv(2)[0] - 0.11).abs() < 1e-5);
        // across the finish line: 0.995, 0.995, 1.005 (not 0.005)
        assert!((uv(5)[0] - 1.005).abs() < 1e-4, "{:?}", uv(5));
        // 50 m of arc over a 50 m triangle edge stays on the line; a 1 m triangle spanning 50 m of arc would not
        assert!(uv(8)[1] < OFF_LINE);
        let mut far: Vec<Vertex> = tri([at(0.0, 10.0), at(1.0, 10.0), at(0.0, 10.5)]).to_vec();
        road_coords(&mut far, 100.0, |p| if p.x > 0.5 { (60.0, Vec3::new(0.0, 0.0, 60.0), Vec3::Z) } else { line(p) });
        assert!(far.iter().all(|v| v.uv == [0.0, OFF_LINE]));
    }
}
