//! REMASTER rain (#201 phase 2) [design choice, not in the original]: the wet road. The world triangles that lie on a
//! paved COL surface (`motor_sim::world::PAVED`: asphalt, concrete, sidewalk, kerbing) are drawn a second time over
//! the road in a wet race (wet.wgsl `fs_wet`, render.rs `Pass::Wet`), like the skid marks: the same vertices and
//! vertex shader give the same depth, so the depth test keeps the cars, walls and tunnels out, per sample under MSAA,
//! and the wet edges follow the road's own triangles. (A top-down road map cannot tell a car roof from the road under
//! it.) The classification is `scene::road_lines`'s: an upward-facing triangle whose centroid has paved ground within
//! `NEAR` metres.
//!
//! The puddles and streams drawn on it come from the sim's water map (#744 phase 2, `crate::roadwater`); the noise
//! puddles laid out in road coordinates (#201 phase 4e, #656) are gone with it.

use crate::scene::Vertex;
use glam::Vec3;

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
pub fn wet_road_of(tris: &[Vertex], world: &motor_sim::world::World) -> (Vec<Vertex>, Vec<u32>) {
    let flip = Vec3::new(1.0, 1.0, -1.0);
    wet_road(tris, |c| {
        let c = c * flip;
        world.raycast(c + Vec3::Y * 0.5, c - Vec3::Y * 0.5).is_some_and(|h| world.materials.get(h.material).is_some_and(|m| m.paved) && (h.point.y - c.y).abs() < NEAR)
    })
}

/// REMASTER hide boxes (#699): the wet road `road` (with its source triangles `src`, `wet_road`) without the copies of the
/// world triangles `hidden` says a hide box hides (drawn with the world fill); None when it hides none of them.
pub fn cut(road: &[Vertex], src: &[u32], hidden: impl Fn(usize) -> bool) -> Option<Vec<Vertex>> {
    if src.len() * 3 != road.len() || !src.iter().any(|&t| hidden(t as usize)) {
        return None;
    }
    Some(road.as_chunks::<3>().0.iter().zip(src).filter(|&(_, &t)| !hidden(t as usize)).flat_map(|(v, _)| *v).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #656: the puddle hash (`motor_sim::water::hash_cell`, the water map's micro-relief) is wet.wgsl's pcg2d (values
    /// from an independent Python port), negative cells included
    #[test]
    fn puddle_hash_matches_the_shader() {
        for (c, want) in [((0.0, 0.0), 0.097_231_924), ((1.0, 0.0), 0.616_393_15), ((-3.0, 7.0), 0.966_399_2), ((12345.0, -678.0), 0.538_717_15)] {
            assert_eq!(motor_sim::water::hash_cell(glam::Vec2::new(c.0, c.1)), want, "{c:?}");
        }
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
}
