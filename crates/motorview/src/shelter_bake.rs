//! Rain (#736): bakes the shelter map the sim grips by (`motor_sim::shelter`, `assets/weather/shelter/trackNN.txt`)
//! from the Remaster shelter test: `motorview --bake-shelter [--track N|all]`.
//!
//! Every whole-metre column on or within `MARGIN` of a paved COL ground face (the sim's `Material::paved`, the faces a
//! wet race makes slippery) gets one layer per road height there. Its open share is the camera lens's and the rain
//! sound's (`probes::BakeSource::shelter_at`: the cone of rays straight up against the drawn world and its fill, over
//! `SHELTER_OPEN_FULL`), `LIFT` over the road, then the World Editor's cover boxes (`fill::cover_rain`), so a box set to
//! Covered or Open moves the grip too once the map is baked again. Only the layers that are not open are written.
//!
//! APPROX: the wet road's look reads the GPU probe lattice (2 m, trilinear, bricks round the asphalt only); this casts at
//! 1 m on every paved surface, so the edges of the dry look and the dry grip can differ by about a metre.

use crate::probes::BakeSource;
use crate::procgen::fill::{cover_rain, Cover};
use glam::{Vec2, Vec3};
use motor_sim::shelter::Shelter;
use motor_sim::world::World;

/// A column this far (m, in x/z) outside a paved face still gets its height, so the bilinear lookup at the road's edge
/// has its neighbours.
const MARGIN: f32 = 1.0;
/// Road heights of one column closer than this (m) are one layer (the faces of one road meet there).
const MERGE: f32 = 1.0;
/// The open share is cast this far over the road (m) [design choice]: over the top of a waist-high barrier beside the road
/// (at 0.5 m the columns along the walls read covered by the barrier's own top: a wheel at the wall gripped half dry, [O]
/// RedRock's start straight), well under a tunnel's roof or a bridge's deck.
const LIFT: f32 = 1.5;
/// A layer at least this open is the open road and is left out of the file (it reads as 1 anyway).
const KEEP_BELOW: f32 = 0.99;

/// What a bake found.
pub struct Report {
    /// paved road columns tested on the road (one per layer; the margin round it is tested too)
    pub tested: usize,
    /// m² of paved road under full cover (open under 0.5)
    pub covered: usize,
    /// m² partly open (0.5 .. KEEP_BELOW)
    pub partly: usize,
    pub ms: f32,
}

/// One road layer of a column: its height at the column, where its open share is cast (game coordinates, on the road), and
/// whether the column lies on the road (else within `MARGIN` of it).
#[derive(Clone, Copy, Debug)]
pub struct Layer {
    pub y: f32,
    pub at: Vec3,
    pub on_road: bool,
}

/// The paved road's columns of `world`: (x, z, its layers), sorted by height and merged (a column on the road wins over
/// a margin one). A margin column is cast at the nearest point of its face, a little inside: the column itself may lie
/// in a wall or a building, whose own top reads as cover (the shelter test counts any face as a roof), and the road's
/// last metre beside the wall would then blend half dry [O, #736: strips along the walls of NeoCity and RuhrStadt].
pub fn road_columns(world: &World) -> Vec<(i32, i32, Vec<Layer>)> {
    use std::collections::HashMap;
    let mut cols: HashMap<(i32, i32), Vec<Layer>> = HashMap::new();
    for f in &world.col.faces {
        let [nx, ny, nz, d] = f.plane;
        if ny < 0.7 || !world.materials.get(world.material_of(f.material)).is_some_and(|m| m.paved) {
            continue;
        }
        let outline = crate::debug::face_outline(&world.col, f);
        if outline.len() < 3 {
            continue;
        }
        let poly: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        let centre = poly.iter().sum::<Vec2>() / poly.len() as f32;
        let (lo, hi) = poly.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        // the face's plane at a point (n . p + d = 0)
        let y_at = |q: Vec2| -(nx * q.x + nz * q.y + d) / ny;
        for x in (lo.x - MARGIN).floor() as i32..=(hi.x + MARGIN).ceil() as i32 {
            for z in (lo.y - MARGIN).floor() as i32..=(hi.y + MARGIN).ceil() as i32 {
                let q = Vec2::new(x as f32, z as f32);
                let (dist, near) = poly_nearest(&poly, q);
                if dist > MARGIN {
                    continue;
                }
                let on_road = dist == 0.0;
                let s = if on_road { q } else { near + (centre - near).normalize_or_zero() * 0.1 };
                cols.entry((x, z)).or_default().push(Layer { y: y_at(q), at: Vec3::new(s.x, y_at(s), s.y), on_road });
            }
        }
    }
    let mut out: Vec<(i32, i32, Vec<Layer>)> = cols
        .into_iter()
        .map(|((x, z), mut ls)| {
            ls.sort_by(|a, b| a.y.total_cmp(&b.y));
            let mut merged: Vec<Layer> = Vec::new();
            for l in ls {
                match merged.last_mut() {
                    Some(m) if l.y - m.y < MERGE => {
                        if l.on_road && !m.on_road {
                            *m = l;
                        }
                    }
                    _ => merged.push(l),
                }
            }
            (x, z, merged)
        })
        .collect();
    out.sort_by_key(|c| (c.1, c.0));
    out
}

/// The shelter map of the track `world` belongs to: `src` its render world (`BakeSource::new`), `covers` the fill's cover
/// boxes (`Scene::covers`), on `threads` threads.
pub fn bake(world: &World, src: &BakeSource, covers: &[Cover], threads: usize) -> (Shelter, Report) {
    let t0 = std::time::Instant::now();
    let cols = road_columns(world);
    let jobs: Vec<(i32, i32, Layer)> = cols.iter().flat_map(|(x, z, ls)| ls.iter().map(move |&l| (*x, *z, l))).collect();
    let chunk = jobs.len().div_ceil(threads.max(1)).max(1);
    let opens: Vec<f32> = std::thread::scope(|s| {
        let parts: Vec<_> = jobs
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|(_, _, l)| {
                            let game = l.at + Vec3::Y * LIFT;
                            // the test casts in view space (z negated); the cover boxes take game coordinates
                            let auto = src.shelter_at(game * Vec3::new(1.0, 1.0, -1.0));
                            cover_rain(covers, game, auto).clamp(0.0, 1.0)
                        })
                        .collect::<Vec<f32>>()
                })
            })
            .collect();
        parts.into_iter().flat_map(|h| h.join().expect("shelter bake thread")).collect()
    });
    let mut map = Shelter::default();
    let (mut tested, mut covered, mut partly) = (0, 0, 0);
    for (&(x, z, l), &open) in jobs.iter().zip(&opens) {
        tested += l.on_road as usize;
        if open < KEEP_BELOW {
            // 2 decimals, as the file keeps them: the map in memory is the one the game will read
            map.add(x, z, (l.y * 100.0).round() / 100.0, (open * 100.0).round() / 100.0);
            if l.on_road && open < 0.5 {
                covered += 1;
            } else if l.on_road {
                partly += 1;
            }
        }
    }
    (map, Report { tested, covered, partly, ms: t0.elapsed().as_secs_f32() * 1000.0 })
}

/// Distance in the plane from `q` to the polygon `poly` (0 inside) and the nearest point of its outline.
fn poly_nearest(poly: &[Vec2], q: Vec2) -> (f32, Vec2) {
    let n = poly.len();
    let mut inside = false;
    let (mut best, mut near) = (f32::MAX, q);
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
        let ab = b - a;
        let t = if ab.length_squared() > 0.0 { ((q - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        let c = a + ab * t;
        if q.distance(c) < best {
            (best, near) = (q.distance(c), c);
        }
    }
    if inside {
        (0.0, q)
    } else {
        (best, near)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_distance() {
        let sq = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)];
        assert_eq!(poly_nearest(&sq, Vec2::new(2.0, 2.0)), (0.0, Vec2::new(2.0, 2.0)));
        assert_eq!(poly_nearest(&sq, Vec2::new(5.0, 2.0)), (1.0, Vec2::new(4.0, 2.0)));
        assert!((poly_nearest(&sq, Vec2::new(-3.0, -4.0)).0 - 5.0).abs() < 1e-6);
    }
}
