//! REMASTER (#674): static solids the world fill plants (lamp posts, and fill pieces marked `Solid`). They are not the
//! original's: a race without them runs exactly as before (`Race::set_solids` is never called in a Classic race).
//!
//! A solid is immovable and acts as a wall, never as a floor [design choice]: the wheels do not see it, and nothing is
//! pushed up onto it. The cars meet the solids in `Race::world_step`'s collide passes (`Car::solid_collide`):
//! - the car's hull points, swept over the substep, against the solids' side faces (`Solids::cast`), through the world
//!   collide `0x47f5e8` itself, so a post or a box face answers like a wall of the track (inelastic, a flat normal turns
//!   the car about its y axis only);
//! - the solids' upright columns (a pole's axis, a box's side edges), sampled every `STEP`, swept through the car's
//!   hull (`Hull::sweep_in`): a post thinner than the gap between two hull points still stops the car.
//!
//! The list is the caller's (motorview turns the `.fill` into it); `Solids::new` derives everything else, in the list's
//! order, so the same stored floats give the same bits in a live race and its replay.
//!
//! REMASTER (#687 phase 3): a `Solid::Cut` is the opposite, a box where the track's own walls stop counting (a World
//! Editor Hide box: the hidden object is not solid). `Race::set_solids` hands the cuts to `World::cuts` (`Cuts`);
//! `World::raycast` then skips a wall face whose hit point lies in a cut grown by `CUT_GROW`. A face with
//! |normal.y| ≥ `CUT_FLOOR` is never skipped [design choice: floors and the ground under a hidden object stay].

use glam::{Mat3, Quat, Vec3};

use crate::raceline::Obstacle;
use crate::world::RayHit;

/// The id a car's `Bump` carries after a solid hit (no `.esd` sound of the track has it).
pub const BUMP_ID: u16 = u16::MAX;
/// How far a pole reaches under its foot, so a foot on a slope or set into the ground leaves no gap [design choice].
const BELOW: f32 = 1.0;
/// Spacing of the sample points up a column (m) [design choice: a quarter of a car's bumper height].
pub(crate) const STEP: f32 = 0.25;
/// At most this many circles stand for one box in the Rivals AI's obstacle list.
const MAX_CIRCLES: usize = 64;
/// A cut takes the wall faces whose hit point lies in its box grown by this much (m) [design choice: a hit point sits up to
/// the 0.08 m skin off its face (`motor_data::col`), measured on the lamp posts of tracks 1, 3, 7 and 8: the posts' own
/// faces lie within 0.15 m of a fitted Hide box, the walls beside them farther out].
pub const CUT_GROW: f32 = 0.15;
/// A face this steep or flatter (|normal.y|, 0.7 ≈ 45°) is a floor and never cut [design choice].
pub const CUT_FLOOR: f32 = 0.7;

/// One static solid, game space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Solid {
    /// An upright pole standing on `foot`, `height` m tall (a lamp post).
    Pole { foot: Vec3, height: f32, radius: f32 },
    /// A box: `base` is the middle of its bottom face, `half` its half sizes along its own axes, `rot` turns its axes
    /// into game space (a block's yaw, pitch and roll).
    Box { base: Vec3, half: Vec3, rot: Quat },
    /// REMASTER (#687 phase 3): a box (same convention as `Box`) in which the track's walls are not solid, see `Cuts`.
    Cut { base: Vec3, half: Vec3, rot: Quat },
}

/// What `Solids::new` derives from a solid.
#[derive(Clone, Debug)]
struct Prep {
    /// a pole's foot / a box's middle
    centre: Vec3,
    /// a box's axes (columns); identity for a pole
    rot: Mat3,
    /// flat reach from `centre` (m) and the height range
    reach: f32,
    lo: f32,
    hi: f32,
}

/// The race's static solids.
#[derive(Clone, Debug, Default)]
pub struct Solids {
    list: Vec<Solid>,
    prep: Vec<Prep>,
}

impl Solid {
    fn valid(&self) -> bool {
        match *self {
            Solid::Pole { foot, height, radius } => foot.is_finite() && height.is_finite() && radius.is_finite() && height > 0.0 && radius > 0.0,
            Solid::Box { base, half, rot } | Solid::Cut { base, half, rot } => base.is_finite() && half.is_finite() && rot.is_finite() && half.min_element() > 0.0 && rot.length() > 0.5,
        }
    }

    /// A `Cut` (the world's walls taken out), not a solid the cars meet.
    pub fn is_cut(&self) -> bool {
        matches!(self, Solid::Cut { .. })
    }

    fn prep(&self) -> Prep {
        match *self {
            Solid::Pole { foot, height, radius } => Prep { centre: foot, rot: Mat3::IDENTITY, reach: radius, lo: foot.y - BELOW, hi: foot.y + height },
            Solid::Box { base, half, rot } | Solid::Cut { base, half, rot } => {
                let rot = Mat3::from_quat(rot.normalize());
                let centre = base + rot * Vec3::new(0.0, half.y, 0.0);
                // the world box round it: |R| half per axis
                let abs = Mat3::from_cols(rot.x_axis.abs(), rot.y_axis.abs(), rot.z_axis.abs());
                let e = abs * half;
                Prep { centre, rot, reach: (e.x * e.x + e.z * e.z).sqrt(), lo: centre.y - e.y, hi: centre.y + e.y }
            }
        }
    }
}

impl Solids {
    /// The solids of `list`; one that is not finite or has no size is left out, and so is a `Cut` (`Cuts::new`).
    pub fn new(list: Vec<Solid>) -> Solids {
        let list: Vec<Solid> = list.into_iter().filter(|s| s.valid() && !s.is_cut()).collect();
        let prep = list.iter().map(Solid::prep).collect();
        Solids { list, prep }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn list(&self) -> &[Solid] {
        &self.list
    }

    /// The solids within `flat` m (flat distance, beyond their own reach) of `p` and `tall` m of its height, in order.
    pub(crate) fn near(&self, p: Vec3, flat: f32, tall: f32) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, s) in self.prep.iter().enumerate() {
            let (dx, dz) = (p.x - s.centre.x, p.z - s.centre.z);
            let r = flat + s.reach;
            if dx * dx + dz * dz <= r * r && p.y + tall >= s.lo && p.y - tall <= s.hi {
                out.push(i);
            }
        }
        out
    }

    /// The segment `a -> b` against the side faces of the solids `idx`: the nearest entry (`t` in 0..=1, the outward
    /// normal). A segment that starts inside a solid, or enters through a box's top or bottom, does not hit it.
    /// `material` is 0: the caller does not read it.
    pub(crate) fn cast(&self, idx: &[usize], a: Vec3, b: Vec3) -> Option<RayHit> {
        let mut best: Option<(f32, Vec3)> = None;
        for &i in idx {
            let hit = match self.list[i] {
                Solid::Pole { foot, height, radius } => pole_cast(foot, height, radius, a, b),
                Solid::Box { half, .. } => box_cast(&self.prep[i], half, a, b),
                Solid::Cut { .. } => None,
            };
            if let Some((t, n)) = hit.filter(|h| best.is_none_or(|b| h.0 < b.0)) {
                best = Some((t, n));
            }
        }
        best.map(|(t, normal)| {
            let point = a + (b - a) * t;
            RayHit { t, point, normal, plane_d: -normal.dot(point), material: 0 }
        })
    }

    /// The upright columns of solid `i` between the heights `lo` and `hi`: points every `STEP` up a pole's axis
    /// (with its radius) and up a box's four side edges (radius 0), pushed onto `out`.
    pub(crate) fn columns(&self, i: usize, lo: f32, hi: f32, out: &mut Vec<(Vec3, f32)>) {
        match self.list[i] {
            Solid::Pole { foot, height, radius } => {
                let (from, to) = ((foot.y - BELOW).max(lo), (foot.y + height).min(hi));
                let n = ((to - from) / STEP).floor();
                if n >= 0.0 {
                    for k in 0..=n as usize {
                        out.push((Vec3::new(foot.x, from + k as f32 * STEP, foot.z), radius));
                    }
                }
            }
            Solid::Cut { .. } => {}
            Solid::Box { half, .. } => {
                let s = &self.prep[i];
                let n = (2.0 * half.y / STEP).ceil().max(1.0) as usize;
                for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let bottom = s.centre + s.rot * Vec3::new(sx * half.x, -half.y, sz * half.z);
                    let up = s.rot.y_axis * (2.0 * half.y / n as f32);
                    for k in 0..=n {
                        let p = bottom + up * k as f32;
                        if (lo..=hi).contains(&p.y) {
                            out.push((p, 0.0));
                        }
                    }
                }
            }
        }
    }

    /// RIVALS: the solids as the racing line's obstacles (`raceline::Obstacle`): a pole is one circle, a box a row of
    /// circles as wide as it is along its longer flat side.
    pub fn obstacles(&self) -> Vec<Obstacle> {
        let mut out = Vec::new();
        for (s, p) in self.list.iter().zip(&self.prep) {
            match *s {
                Solid::Pole { foot, radius, .. } => out.push(Obstacle { x: foot.x, z: foot.z, radius }),
                Solid::Box { half, .. } => {
                    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
                    let (ax, az) = (flat(p.rot.x_axis) * half.x, flat(p.rot.z_axis) * half.z);
                    let (long, short) = if ax.length() >= az.length() { (ax, az) } else { (az, ax) };
                    let radius = short.length().max(0.05);
                    let span = (long.length() - radius).max(0.0);
                    let dir = long.normalize_or_zero();
                    let n = ((span / radius).ceil() as usize + 1).min(MAX_CIRCLES);
                    for k in 0..n {
                        let f = if n == 1 { 0.0 } else { -span + 2.0 * span * k as f32 / (n - 1) as f32 };
                        let c = p.centre + dir * f;
                        out.push(Obstacle { x: c.x, z: c.z, radius });
                    }
                }
                Solid::Cut { .. } => {}
            }
        }
        out
    }
}

/// REMASTER (#687 phase 3): the race's cuts (`Solid::Cut`), the boxes where `World::raycast` skips the track's walls.
#[derive(Clone, Debug, Default)]
pub struct Cuts {
    list: Vec<Solid>,
    /// per cut: the middle, game space -> its own frame, half sizes grown by `CUT_GROW`, and the world box round it
    boxes: Vec<(Vec3, Mat3, Vec3, Vec3, Vec3)>,
}

impl Cuts {
    /// The cuts of `list`, in order; one that is not finite or has no size is left out, and so is every other solid.
    pub fn new(list: Vec<Solid>) -> Cuts {
        let list: Vec<Solid> = list.into_iter().filter(|s| s.valid() && s.is_cut()).collect();
        let boxes = list
            .iter()
            .map(|s| {
                let p = s.prep();
                let Solid::Cut { half, .. } = *s else { unreachable!() };
                let grown = half + Vec3::splat(CUT_GROW);
                let abs = Mat3::from_cols(p.rot.x_axis.abs(), p.rot.y_axis.abs(), p.rot.z_axis.abs());
                let e = abs * grown;
                (p.centre, p.rot.transpose(), grown, p.centre - e, p.centre + e)
            })
            .collect();
        Cuts { list, boxes }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn list(&self) -> &[Solid] {
        &self.list
    }

    /// Whether a cut may take a hit of the segment `a -> b` (its world box meets the segment's, grown by `reach`).
    pub fn near(&self, a: Vec3, b: Vec3, reach: f32) -> bool {
        let (lo, hi) = (a.min(b) - Vec3::splat(reach), a.max(b) + Vec3::splat(reach));
        self.boxes.iter().any(|&(_, _, _, blo, bhi)| blo.cmple(hi).all() && bhi.cmpge(lo).all())
    }

    /// Whether a wall face hit at `point` with `normal` is cut: not a floor (`CUT_FLOOR`), and in a cut grown by `CUT_GROW`.
    pub fn skips(&self, point: Vec3, normal: Vec3) -> bool {
        normal.y.abs() < CUT_FLOOR
            && self.boxes.iter().any(|&(c, to, h, lo, hi)| {
                point.cmpge(lo).all() && point.cmple(hi).all() && {
                    let l = to * (point - c);
                    l.x.abs() <= h.x && l.y.abs() <= h.y && l.z.abs() <= h.z
                }
            })
    }
}

/// `a -> b` against the side of an upright cylinder on `foot`: the entry fraction and the flat outward normal.
fn pole_cast(foot: Vec3, height: f32, r: f32, a: Vec3, b: Vec3) -> Option<(f32, Vec3)> {
    let (fx, fz) = (a.x - foot.x, a.z - foot.z);
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    let aa = dx * dx + dz * dz;
    let c = fx * fx + fz * fz - r * r;
    if c <= 0.0 || aa < 1e-12 {
        return None;
    }
    let bb = fx * dx + fz * dz;
    let disc = bb * bb - aa * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-bb - disc.sqrt()) / aa;
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let y = a.y + (b.y - a.y) * t;
    if y < foot.y - BELOW || y > foot.y + height {
        return None;
    }
    Some((t, Vec3::new(fx + dx * t, 0.0, fz + dz * t) / r))
}

/// `a -> b` against a box's side faces (slab test in its own frame): the entry fraction and the face's normal.
fn box_cast(s: &Prep, half: Vec3, a: Vec3, b: Vec3) -> Option<(f32, Vec3)> {
    let to = s.rot.transpose();
    let (qa, qb) = (to * (a - s.centre), to * (b - s.centre));
    let d = qb - qa;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    let mut face = None;
    for axis in 0..3 {
        let (p, dd, h) = (qa[axis], d[axis], half[axis]);
        if dd.abs() < 1e-9 {
            if p.abs() > h {
                return None;
            }
            continue;
        }
        let (ta, tb) = ((-h - p) / dd, (h - p) / dd);
        // entering through the -h face when moving +, through the +h face when moving -
        let (tn, tf, sign) = if ta < tb { (ta, tb, -1.0) } else { (tb, ta, 1.0) };
        if tn > t0 {
            t0 = tn;
            face = Some((axis, sign));
        }
        t1 = t1.min(tf);
        if t0 > t1 {
            return None;
        }
    }
    // no entry face: the segment starts inside; the top or the bottom: a solid is never a floor
    let (axis, sign) = face.filter(|f| f.0 != 1)?;
    Some((t0, s.rot.col(axis) * sign))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pole() -> Solids {
        Solids::new(vec![Solid::Pole { foot: Vec3::new(0.0, 0.0, 0.0), height: 8.0, radius: 0.12 }])
    }

    #[test]
    fn a_segment_hits_the_side_of_a_pole() {
        let s = pole();
        let hit = s.cast(&[0], Vec3::new(0.0, 0.5, -1.0), Vec3::new(0.0, 0.5, 1.0)).expect("hit");
        assert!((hit.t - 0.44).abs() < 1e-5, "t {}", hit.t);
        assert!((hit.normal - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        // above the top, beside it, starting inside: no hit
        assert!(s.cast(&[0], Vec3::new(0.0, 9.0, -1.0), Vec3::new(0.0, 9.0, 1.0)).is_none());
        assert!(s.cast(&[0], Vec3::new(0.2, 0.5, -1.0), Vec3::new(0.2, 0.5, 1.0)).is_none());
        assert!(s.cast(&[0], Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.5, 1.0)).is_none());
        // under the foot, within BELOW
        assert!(s.cast(&[0], Vec3::new(0.0, -0.5, -1.0), Vec3::new(0.0, -0.5, 1.0)).is_some());
    }

    #[test]
    fn a_long_wall_answers_with_its_own_normal() {
        // a 20 m x 0.3 m wall along x, turned 30 degrees: a point coming at it from the side far from its middle
        let rot = Quat::from_rotation_y(30f32.to_radians());
        let s = Solids::new(vec![Solid::Box { base: Vec3::ZERO, half: Vec3::new(10.0, 1.5, 0.15), rot }]);
        let along = rot * Vec3::X;
        let out = rot * Vec3::Z;
        let p = along * 8.0 + Vec3::Y * 0.5;
        let hit = s.cast(&[0], p + out * 1.0 + along * 0.3, p - out * 0.1).expect("hit");
        assert!((hit.normal - out).length() < 1e-4, "normal {:?}, want {:?}", hit.normal, out);
        // through the top: no hit (never a floor)
        assert!(s.cast(&[0], p + Vec3::Y * 3.0, p).is_none());
    }

    #[test]
    fn a_fast_point_through_a_thin_wall_still_hits_its_front_face() {
        let s = Solids::new(vec![Solid::Box { base: Vec3::ZERO, half: Vec3::new(5.0, 1.0, 0.1), rot: Quat::IDENTITY }]);
        let hit = s.cast(&[0], Vec3::new(0.0, 0.5, -1.0), Vec3::new(0.0, 0.5, 1.0)).expect("hit");
        assert!((hit.normal - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        assert!((hit.t - 0.45).abs() < 1e-5);
    }

    #[test]
    fn columns_stay_in_the_height_range() {
        let s = pole();
        let mut pts = Vec::new();
        s.columns(0, 0.0, 1.0, &mut pts);
        assert_eq!(pts.len(), 5);
        assert!(pts.iter().all(|(p, r)| (0.0..=1.0).contains(&p.y) && *r == 0.12));
        let b = Solids::new(vec![Solid::Box { base: Vec3::ZERO, half: Vec3::new(1.0, 1.0, 1.0), rot: Quat::IDENTITY }]);
        pts.clear();
        b.columns(0, 0.0, 2.0, &mut pts);
        assert_eq!(pts.len(), 4 * 9);
    }

    #[test]
    fn cuts_take_walls_in_their_box_never_floors() {
        let rot = Quat::from_rotation_y(30f32.to_radians());
        let cut = Solid::Cut { base: Vec3::new(10.0, 2.0, -5.0), half: Vec3::new(0.5, 3.0, 0.5), rot };
        let pole = Solid::Pole { foot: Vec3::ZERO, height: 8.0, radius: 0.12 };
        // a cut is no solid the cars meet, a solid no cut
        assert_eq!(Solids::new(vec![cut, pole]).list(), &[pole]);
        let c = Cuts::new(vec![pole, cut, Solid::Cut { base: Vec3::ZERO, half: Vec3::ZERO, rot }]);
        assert_eq!(c.list(), &[cut]);
        let side = rot * Vec3::X;
        let mid = Vec3::new(10.0, 3.0, -5.0);
        assert!(c.skips(mid + side * 0.5, side), "the box's own side");
        assert!(c.skips(mid + side * (0.5 + CUT_GROW - 0.01), side), "within the grow");
        assert!(!c.skips(mid + side * (0.5 + CUT_GROW + 0.02), side), "a wall beside it");
        assert!(!c.skips(Vec3::new(10.0, 2.0, -5.0), Vec3::Y), "the ground under it");
        assert!(!c.skips(mid, Vec3::new(0.0, 0.75, 0.66).normalize()), "a 41 degree ramp is a floor");
        assert!(c.skips(mid, Vec3::new(0.0, 0.6, 0.8)), "a steep face is a wall");
        assert!(!c.skips(mid + Vec3::Y * 5.3, side), "above the box (its top is at 8 m)");
        assert!(c.near(Vec3::new(0.0, 3.0, -5.0), Vec3::new(9.5, 3.0, -5.0), 0.1));
        assert!(!c.near(Vec3::new(0.0, 3.0, -5.0), Vec3::new(8.5, 3.0, -5.0), 0.1));
        assert!(!c.near(Vec3::new(0.0, 3.0, 5.0), Vec3::new(9.0, 3.0, 5.0), 0.1));
        assert!(Cuts::default().is_empty() && !Cuts::default().near(Vec3::ZERO, Vec3::ONE, 1.0));
    }

    #[test]
    fn invalid_solids_are_left_out_and_obstacles_cover_a_wall() {
        let s = Solids::new(vec![
            Solid::Pole { foot: Vec3::NAN, height: 8.0, radius: 0.1 },
            Solid::Box { base: Vec3::ZERO, half: Vec3::new(10.0, 1.0, 0.5), rot: Quat::IDENTITY },
        ]);
        assert_eq!(s.list().len(), 1);
        let o = s.obstacles();
        assert!(o.len() >= 10, "{} circles", o.len());
        assert!(o.iter().all(|c| (c.radius - 0.5).abs() < 1e-5 && c.x.abs() <= 9.5 + 1e-4 && c.z == 0.0));
        assert!(o.iter().any(|c| c.x < -9.0) && o.iter().any(|c| c.x > 9.0));
    }
}
