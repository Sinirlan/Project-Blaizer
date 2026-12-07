//! REMASTER (#77 phase 2): the spoke blur disc of a generated rim. The original's wheels blur by swapping
//! the alloy texture for a pre-blurred one (CLASSIC 0x40ca90, `scene::Scene::wheel_blur`); the 3D spoke
//! rims have no such texture, so a thin translucent disc over the spokes shows the wheel's face averaged
//! over a turn, and the renderer fades it in with the spin rate (`drive::wheel_disc_strength`).
//!
//! [design choice] The disc is built in the wheel's rest pose and drawn turned back by the spin angle like
//! the calipers (shader.wgsl `unspin`): a blurred face is the same at every angle, and a disc that keeps
//! still can show the caliper through the blur where the caliper sits. Built from the finished wheel mesh:
//! a face-on raster keeps the front-most outward triangle per cell, of the spinning parts and of the
//! caliper; each ring of the disc takes the mean of the spinning parts over the ring, with the caliper
//! in front of the parts behind it where it sits. Opacity follows how mixed the ring is (all metal or all
//! floor needs no blur: the sharp wheel shows), `WHEEL_DISC_MIX`.

use super::{CALIPER_ENV, METAL_ENV, WheelSpec};
use crate::scene::Vertex;

motor_tune::tunable! {
    /// REMASTER spoke blur disc (#77 phase 2): a ring whose metal share is this far from all metal or all
    /// gap is fully covered by the disc; less mixed rings get less of it [design choice].
    /// range: 0.01..0.5
    /// applies: reload
    /// area: Graphics/Effects
    WHEEL_DISC_MIX: f32 = 0.2;
}

/// face-on raster cells across the rim's diameter (about 3 mm on a 0.25 m rim)
const GRID: usize = 160;
/// vertex rings from the hub to the rim radius, before merging
const RINGS: usize = 20;
/// segments round the axle (the caliper's outline)
const SEGMENTS: usize = 24;
/// how far the disc sits over the highest spinning part of its ring, m
const LIFT: f32 = 0.002;
/// a ring is merged away when its neighbours give its colour and opacity within this (gamma space, about
/// 10/255), and its height within `LIFT`
const MERGE_TOL: f32 = 0.04;

/// one raster cell's front-most triangle: its outward height (side · x), colour and whether it is rim metal
#[derive(Clone, Copy)]
struct Hit {
    out: f32,
    rgb: [f32; 3],
    metal: bool,
}

/// one vertex of the disc before meshing
#[derive(Clone, Copy, Default)]
struct Pt {
    rgba: [f32; 4],
}

/// The spoke blur disc of `w`'s rim over its generated wheel `wheel` (`procgen::wheel(w)`, before
/// `fit_wheel`: the scene fits the disc with the wheel). Empty without a rim, or when no ring needs a blur.
pub fn blur_disc(w: &WheelSpec, wheel: &[Vertex]) -> Vec<Vertex> {
    let Some(rim) = &w.rim else { return Vec::new() };
    let rr = rim.style.barrel.rim * w.radius;
    if rr <= 0.0 {
        return Vec::new();
    }
    let side = w.side;
    let cell = 2.0 * rr / GRID as f32;
    let mut spin: Vec<Option<Hit>> = vec![None; GRID * GRID];
    let mut cal: Vec<Option<Hit>> = vec![None; GRID * GRID];
    for t in wheel.as_chunks::<3>().0 {
        let n = side * (t[0].normal[0] + t[1].normal[0] + t[2].normal[0]);
        if n <= 0.05 {
            continue; // facing in: not seen from outside
        }
        let caliper = (t[0].env - CALIPER_ENV).abs() < 0.5;
        let metal = (t[0].env - METAL_ENV).abs() < 0.5;
        raster(t, side, rr, cell, metal, if caliper { &mut cal } else { &mut spin });
    }
    let dr = rr / RINGS as f32;
    let seg = std::f32::consts::TAU / SEGMENTS as f32;
    // per vertex ring: the spinning samples of its band, the caliper samples by segment, the ring's top
    let mut rings: Vec<(Vec<Pt>, f32)> = Vec::with_capacity(RINGS + 1);
    for j in 0..=RINGS {
        let rj = j as f32 * dr;
        let mut band: Vec<Hit> = Vec::new();
        let mut cals: Vec<Vec<Hit>> = vec![Vec::new(); SEGMENTS];
        let mut cells = [0usize; SEGMENTS];
        let mut top = f32::MIN;
        for (i, (s, c)) in spin.iter().zip(&cal).enumerate() {
            let (y, z) = centre(i, rr, cell);
            let r = (y * y + z * z).sqrt();
            if r > rr {
                continue;
            }
            // the ring's height covers the bands on both sides, so no quad cuts into the spokes
            if (r - rj).abs() <= dr {
                top = top.max(s.map_or(f32::MIN, |h| h.out)).max(c.map_or(f32::MIN, |h| h.out));
            }
            if (r - rj).abs() > dr * 0.5 {
                continue;
            }
            let k = (((y.atan2(z) / seg).round() as isize).rem_euclid(SEGMENTS as isize)) as usize;
            cells[k] += 1;
            if let Some(h) = s {
                band.push(*h);
            }
            if let Some(h) = c {
                cals[k].push(*h);
            }
        }
        if band.is_empty() || top == f32::MIN {
            rings.push((vec![Pt::default(); SEGMENTS], top));
            continue;
        }
        let nb = band.len() as f32;
        let mean = band.iter().fold([0.0; 3], |a, h| [a[0] + h.rgb[0], a[1] + h.rgb[1], a[2] + h.rgb[2]]).map(|x| x / nb);
        let metal = band.iter().filter(|h| h.metal).count() as f32 / nb;
        let pts = (0..SEGMENTS)
            .map(|k| {
                // the caliper's share of this segment, and what of the turning face passes in front of it
                let f = if cells[k] == 0 { 0.0 } else { cals[k].len() as f32 / cells[k] as f32 };
                let (mut rgb, mut c) = (mean, metal);
                if f > 0.0 {
                    let nc = cals[k].len() as f32;
                    let c_out = cals[k].iter().map(|h| h.out).sum::<f32>() / nc;
                    let c_rgb = cals[k].iter().fold([0.0; 3], |a, h| [a[0] + h.rgb[0], a[1] + h.rgb[1], a[2] + h.rgb[2]]).map(|x| x / nc);
                    let (mut over, mut over_metal) = ([0.0; 3], 0.0);
                    for h in &band {
                        let shown = if h.out > c_out { h.rgb } else { c_rgb };
                        over = [over[0] + shown[0], over[1] + shown[1], over[2] + shown[2]];
                        over_metal += (h.metal && h.out > c_out) as u32 as f32;
                    }
                    rgb = [0, 1, 2].map(|i| (1.0 - f) * mean[i] + f * over[i] / nb);
                    c = (1.0 - f) * metal + f * over_metal / nb;
                }
                let a = (c.min(1.0 - c) / WHEEL_DISC_MIX.get().max(1e-3)).clamp(0.0, 1.0);
                Pt { rgba: [rgb[0], rgb[1], rgb[2], a] }
            })
            .collect();
        rings.push((pts, top));
    }
    // a ring without geometry takes its neighbours' height and stays clear
    for j in 0..rings.len() {
        if rings[j].1 == f32::MIN {
            let near = (0..rings.len()).filter(|&i| rings[i].1 > f32::MIN).min_by_key(|&i| i.abs_diff(j));
            rings[j].1 = near.map_or(0.0, |i| rings[i].1);
        }
    }
    let edge = w.half_width;
    let height = |j: usize| (rings[j].1 + LIFT).min(edge);
    let keep = merge(&rings);
    let mut out = Vec::new();
    let normal = [side, 0.0, 0.0];
    let vert = |r: f32, k: usize, x: f32, p: Pt| {
        let a = k as f32 * seg;
        Vertex { pos: [side * x, r * a.sin(), r * a.cos()], uv: [0.0; 2], color: p.rgba, layer: -1.0, normal, env: METAL_ENV }
    };
    for pair in keep.windows(2) {
        let (j0, j1) = (pair[0], pair[1]);
        let (r0, r1) = (j0 as f32 * dr, j1 as f32 * dr);
        let (x0, x1) = (height(j0), height(j1));
        for k in 0..SEGMENTS {
            let k1 = (k + 1) % SEGMENTS;
            let (a, b) = (rings[j0].0[k], rings[j0].0[k1]);
            let (c, d) = (rings[j1].0[k], rings[j1].0[k1]);
            if [a, b, c, d].iter().all(|p| p.rgba[3] < 1e-3) {
                continue;
            }
            if j0 == 0 {
                // the hub: one triangle per segment to its mean colour at the centre
                out.extend([vert(0.0, k, x0, a), vert(r1, k, x1, c), vert(r1, k + 1, x1, d)]);
            } else {
                out.extend([vert(r0, k, x0, a), vert(r1, k, x1, c), vert(r1, k + 1, x1, d)]);
                out.extend([vert(r0, k, x0, a), vert(r1, k + 1, x1, d), vert(r0, k + 1, x0, b)]);
            }
        }
    }
    out
}

/// the face-on position (y, z) of raster cell `i`
fn centre(i: usize, rr: f32, cell: f32) -> (f32, f32) {
    let (iy, iz) = (i / GRID, i % GRID);
    (-rr + (iy as f32 + 0.5) * cell, -rr + (iz as f32 + 0.5) * cell)
}

/// Raster triangle `t` face-on into `buf`, keeping the front-most (highest `side · x`) per cell.
fn raster(t: &[Vertex; 3], side: f32, rr: f32, cell: f32, metal: bool, buf: &mut [Option<Hit>]) {
    let p = |v: &Vertex| (v.pos[1], v.pos[2]);
    let [(ay, az), (by, bz), (cy, cz)] = [p(&t[0]), p(&t[1]), p(&t[2])];
    let area = (by - ay) * (cz - az) - (cy - ay) * (bz - az);
    if area.abs() < 1e-12 {
        return; // edge-on
    }
    let to_cell = |v: f32| ((v + rr) / cell - 0.5).floor();
    let span = |a: f32, b: f32, c: f32| {
        let lo = to_cell(a.min(b).min(c)).max(0.0) as usize;
        let hi = (to_cell(a.max(b).max(c)) + 1.0).min(GRID as f32 - 1.0);
        (lo, hi.max(0.0) as usize)
    };
    let (y0, y1) = span(ay, by, cy);
    let (z0, z1) = span(az, bz, cz);
    for iy in y0..=y1 {
        for iz in z0..=z1 {
            let i = iy * GRID + iz;
            let (y, z) = centre(i, rr, cell);
            let w1 = ((y - ay) * (cz - az) - (cy - ay) * (z - az)) / area;
            let w2 = ((by - ay) * (z - az) - (y - ay) * (bz - az)) / area;
            let w0 = 1.0 - w1 - w2;
            if w0 < -1e-5 || w1 < -1e-5 || w2 < -1e-5 {
                continue;
            }
            let out = side * (w0 * t[0].pos[0] + w1 * t[1].pos[0] + w2 * t[2].pos[0]);
            if buf[i].is_some_and(|h| h.out >= out) {
                continue;
            }
            let rgb = [0, 1, 2].map(|c| w0 * t[0].color[c] + w1 * t[1].color[c] + w2 * t[2].color[c]);
            buf[i] = Some(Hit { out, rgb, metal });
        }
    }
}

/// The rings kept after merging (indices, the hub and the rim always): a ring goes when the kept rings
/// on either side give its colour and opacity within `MERGE_TOL` and its height within `LIFT`.
fn merge(rings: &[(Vec<Pt>, f32)]) -> Vec<usize> {
    let n = rings.len();
    let mut keep = vec![0];
    let mut j = 1;
    while j < n - 1 {
        // the farthest ring reachable from the last kept one with every ring between within tolerance
        let from = *keep.last().unwrap();
        let fits = |to: usize| {
            (from + 1..to).all(|m| {
                let t = (m - from) as f32 / (to - from) as f32;
                let h = rings[from].1 + (rings[to].1 - rings[from].1) * t;
                // within `LIFT` of the ring's top either way: the disc is drawn `LIFT` up, so it still clears it
                (h - rings[m].1).abs() < LIFT
                    && (0..SEGMENTS).all(|k| {
                        (0..4).all(|c| {
                            let v = rings[from].0[k].rgba[c] + (rings[to].0[k].rgba[c] - rings[from].0[k].rgba[c]) * t;
                            (v - rings[m].0[k].rgba[c]).abs() < MERGE_TOL
                        })
                    })
            })
        };
        let mut to = j + 1;
        while to < n && fits(to) {
            to += 1;
        }
        // `to - 1` is the farthest that fits; keep it (the rim when the whole rest merges)
        let next = (to - 1).max(j);
        keep.push(next);
        j = next + 1;
    }
    if *keep.last().unwrap() != n - 1 {
        keep.push(n - 1);
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::super::{analyse, rim_style, wheel, Rim, WheelFace};
    use super::*;

    fn titan(side: f32) -> WheelSpec {
        let sample = |y: f32, z: f32| [(5.0 * (y.atan2(z) - 0.3)).cos().max(0.0); 3];
        let look = analyse(0.353, &sample, &sample, None);
        let face = WheelFace { layer: 0.0, fit: [[1.0, 0.0, 0.5], [0.0, 1.0, 0.5]], colour: [0.4, 0.4, 0.4, 1.0], lip: [0.3, 0.3, 0.3, 1.0] };
        WheelSpec { radius: 0.353, half_width: 0.153, side, face: Some(face), rim: Some(Rim { style: rim_style(10).unwrap(), look }), scale: [1.0; 3], tyre: None }
    }

    /// the Titan's disc: a light mesh on the outward face inside the rim, partly see-through, over the spokes,
    /// the caliper's colour where the caliper sits
    #[test]
    fn titan_disc() {
        for side in [-1.0, 1.0] {
            let spec = titan(side);
            let w = wheel(&spec);
            let d = blur_disc(&spec, &w);
            let tris = d.len() / 3;
            assert!(tris > 0 && tris <= 500, "{tris} triangles");
            let rr = spec.rim.as_ref().unwrap().style.barrel.rim * spec.radius;
            for v in &d {
                let r = (v.pos[1] * v.pos[1] + v.pos[2] * v.pos[2]).sqrt();
                assert!(r <= rr + 1e-4, "radius {r} over the rim {rr}");
                assert!(side * v.pos[0] > 0.0 && v.pos[0].abs() <= spec.half_width + 1e-6, "x {}", v.pos[0]);
                assert!((0.0..=1.0).contains(&v.color[3]));
            }
            assert!(d.iter().any(|v| v.color[3] > 0.5), "no ring needs a blur");
            // over the spokes: the disc's height clears the spinning metal at its radius
            let metal_top = w.iter().filter(|v| (v.env - METAL_ENV).abs() < 0.5).map(|v| side * v.pos[0]).fold(f32::MIN, f32::max);
            assert!(d.iter().map(|v| side * v.pos[0]).fold(f32::MIN, f32::max) <= metal_top + LIFT + 1e-5);
            // the caliper's colour shows in its segment, not opposite it
            let cal: Vec<&Vertex> = w.iter().filter(|v| (v.env - CALIPER_ENV).abs() < 0.5).collect();
            assert!(!cal.is_empty(), "the Titan has calipers");
            let (cy, cz) = cal.iter().fold((0.0, 0.0), |a, v| (a.0 + v.pos[1], a.1 + v.pos[2]));
            let at = |y: f32, z: f32| {
                d.iter().min_by(|p, q| {
                    let e = |v: &Vertex| (v.pos[1] - y).powi(2) + (v.pos[2] - z).powi(2);
                    e(p).total_cmp(&e(q))
                }).map(|v| v.color).unwrap()
            };
            let n = cal.len() as f32;
            let (here, there) = (at(cy / n, cz / n), at(-cy / n, -cz / n));
            let diff: f32 = (0..3).map(|i| (here[i] - there[i]).abs()).sum();
            assert!(diff > 0.02, "caliper colour {here:?} vs opposite {there:?}");
        }
    }

    /// no rim, no disc
    #[test]
    fn plain_wheel_has_no_disc() {
        let spec = WheelSpec { rim: None, ..titan(1.0) };
        assert!(blur_disc(&spec, &wheel(&spec)).is_empty());
    }
}
