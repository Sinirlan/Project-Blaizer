//! The world light split by source (#444; design note: re-notes/09-remaster.md 9.48).
//!
//! The 1998 world light is local light from the MYW light list, no shadows [D, phase 1]:
//! `corner = material × (ambient + directional(N) + Σ positive lights − Σ negative lights)`. `Model`
//! holds a track's fitted form of it, `world_shares` gives every world corner the share of its light
//! that is the directional light and the share that is the lamps (the rest is the ambient):
//! REMASTER `fs_remaster` scales each share by its own gain (`Globals::split`), all at 1 = the bake.
//! The fits come from the survey `examples/lightsplit.rs`, which prints `TRACKS`' rows.
//!
//! DEBUG (motorview only, phase 1): world colour sets. The survey writes other corner colours for a
//! track's world ("sun removed", "lamps removed", the shares as colours) and `motorview
//! --world-colours FILE` draws the world with them. One RGB per `Scene::tris` vertex, in that
//! order: `scene::emit` fans the polygons and may flip a triangle's winding, so the MYW polygon
//! corner is not a stable key. The values are f32, so a set holding the scene's own colours draws
//! byte for byte as no set at all.

use crate::scene::{Scene, Vertex};
use glam::Vec3;
use motor_data::myw;
use std::path::Path;

const MAGIC: &[u8; 8] = b"MHWCOL1\0";

/// Each light's strength per channel over its brightness strength (1 = a white light on a white
/// ambient): the directional light, the positive and the negative point lights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lights {
    pub sun: Vec3,
    pub lamp: Vec3,
    pub neg: Vec3,
}

impl Lights {
    pub const WHITE: Lights = Lights { sun: Vec3::ONE, lamp: Vec3::ONE, neg: Vec3::ONE };
}

/// The positive lights' formulas (`Sums::pl`; f = 1 − d/range, I = intensity). The survey adds a
/// fifth, `f² I N.L` with a shadow ray to the light, which needs its rays.
pub const PL_NAMES: [&str; 5] = ["f² I N.L, capped 0.4", "f² I N.L", "f I N.L", "f² I", "f² I N.L, shadowed"];
/// The negative lights' formulas (`Sums::ng`); index 3 = not in the bake.
pub const NG_NAMES: [&str; 4] = ["f² I N.L x 0.25", "f² I N.L", "f² I", "none"];

/// The light model, in units of the ambient light: the directional light (its direction in view
/// space, strength and form: `wrap` = 1 + N.D, a hemisphere light, else max(0, N.D)), the
/// positive lights' formula (`PL_NAMES`) and gain, the negative lights' formula (`NG_NAMES`) and gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub dir: Vec3,
    pub s: f32,
    pub wrap: bool,
    pub pv: usize,
    pub p: f32,
    pub nv: usize,
    pub q: f32,
}

impl Model {
    /// (ambient part, directional part, lamp part) of a corner's light per channel, from its
    /// normal `n` and its point-light sums `pl` / `ng` (`Sums`); the negative lights come off the
    /// ambient part.
    pub fn parts(&self, n: Vec3, pl: &[Vec3], ng: &[Vec3], lt: &Lights) -> (Vec3, Vec3, Vec3) {
        let neg = if self.nv < 3 { ng[self.nv] * self.q * lt.neg } else { Vec3::ZERO };
        let d = n.dot(self.dir);
        (Vec3::ONE - neg, lt.sun * (self.s * if self.wrap { 1.0 + d } else { d.max(0.0) }), pl.get(self.pv).copied().unwrap_or(Vec3::ZERO) * self.p * lt.lamp)
    }

    /// `parts` for the shares (#444 phase 3) [design choice]: the negative lights come off the directional part
    /// first and only the rest off the ambient, so authored shade (under a bridge, in a tunnel) holds less of the
    /// sun, as a bridge that blocks the sun would. The sum is the same light as `parts`' (the fits use `parts`).
    pub fn share_parts(&self, n: Vec3, pl: &[Vec3], ng: &[Vec3], lt: &Lights) -> (Vec3, Vec3, Vec3) {
        let (a, s, p) = self.parts(n, pl, ng, lt);
        let cut = (Vec3::ONE - a).max(Vec3::ZERO).min(s);
        (a + cut, s - cut, p)
    }
}

/// The directional and the lamp share of a corner's light per channel, from `Model::parts`. The
/// negative lights can take the ambient part below 0: the two shares still sum to 1 at most.
pub fn shares((a, s, p): (Vec3, Vec3, Vec3)) -> (Vec3, Vec3) {
    let total = (a + s + p).max(Vec3::splat(1e-3));
    let (fs, fl) = (s / total, p / total);
    let over = (fs + fl).max(Vec3::ONE);
    (fs / over, fl / over)
}

/// A corner's MYW point lights, summed with their colours per formula: `pl` (`PL_NAMES` 0..4), `ng`
/// (`NG_NAMES` 0..3), the nearest positive light's distance and whether a negative one reaches it.
#[derive(Clone, Copy, Debug)]
pub struct Sums {
    pub pl: [Vec3; 4],
    pub ng: [Vec3; 3],
    pub pl_d: f32,
    pub ng_in: bool,
}

impl Default for Sums {
    fn default() -> Self {
        Sums { pl: [Vec3::ZERO; 4], ng: [Vec3::ZERO; 3], pl_d: f32::MAX, ng_in: false }
    }
}

/// A MYW point light in view space: position, colour, intensity (negative = authored shade),
/// range. The file's values, not `scene::PointLights` (its scale has LightIntensity in).
pub fn view_light(l: &myw::PointLight) -> (Vec3, Vec3, f32, f32) {
    (Vec3::new(l.pos[0], l.pos[1], -l.pos[2]), Vec3::from(l.rgb), l.intensity, l.range)
}

/// The light of 0x4353cc at the vertex `v` with the face normal `n`: f = 1 − d/range, the
/// strength per formula (`Sums`). `lights` from `view_light`, in the file's order.
pub fn light_sums(v: Vec3, n: Vec3, lights: &[(Vec3, Vec3, f32, f32)]) -> Sums {
    let mut s = Sums::default();
    for &(pos, rgb, intensity, range) in lights {
        let to = pos - v;
        let d = to.length();
        if range <= 1.0 || d > range {
            continue;
        }
        let f = 1.0 - d / range;
        let ndl = n.dot(to / d.max(1e-3)).max(0.0);
        if intensity < 0.0 {
            s.ng_in = true;
            s.ng[0] += rgb * (f * f * -intensity * 0.25 * ndl);
            s.ng[1] += rgb * (f * f * -intensity * ndl);
            s.ng[2] += rgb * (f * f * -intensity);
        } else {
            s.pl_d = s.pl_d.min(d);
            s.pl[0] += rgb * ((f * f * intensity).min(0.4) * ndl);
            s.pl[1] += rgb * (f * f * intensity * ndl);
            s.pl[2] += rgb * (f * intensity * ndl);
            s.pl[3] += rgb * (f * f * intensity);
        }
    }
    s
}

/// A track's fitted light: the world it was fitted on (`world_key`), the model, the colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackLight {
    pub key: u64,
    pub model: Model,
    pub colour: Lights,
}

/// The fits of `examples/lightsplit.rs` on the 1998 install, tracks 1..8 (its last lines print
/// these rows; rerun it when the fit changes). Design note: 09-remaster 9.48.
// (the fit steps its gains in powers of the square root of 2: those are grid points, printed to round-trip, not √2)
#[rustfmt::skip]
#[allow(clippy::approx_constant)]
const TRACKS: [Option<TrackLight>; 8] = [
    // 1 RedRock
    Some(TrackLight { key: 0xcfb33765a104b6d6, model: Model { dir: Vec3::new(0.44750288, 0.86686754, -0.21973124), s: 0.25, wrap: false, pv: 2, p: 2.0, nv: 0, q: 11.313708 }, colour: Lights { sun: Vec3::new(0.70710677, 1.4142135, 2.0), lamp: Vec3::new(0.59460354, 1.4142135, 2.0), neg: Vec3::new(0.8408964, 1.4142135, 1.6817929) } }),
    // 2 NolbyHills
    Some(TrackLight { key: 0x2edd5594a2538402, model: Model { dir: Vec3::new(-0.8896786, 0.44977584, 0.07857296), s: 0.35355338, wrap: true, pv: 1, p: 1.0, nv: 0, q: 8.0 }, colour: Lights { sun: Vec3::new(1.0, 1.0, 0.8408964), lamp: Vec3::new(1.0, 1.0, 1.0), neg: Vec3::new(1.0, 1.1892071, 1.1892071) } }),
    // 3 NeoCity
    Some(TrackLight { key: 0x00300072ec2d68d6, model: Model { dir: Vec3::new(-0.42494288, 0.8442108, -0.3266983), s: 0.5, wrap: false, pv: 2, p: 2.828427, nv: 0, q: 11.313708 }, colour: Lights { sun: Vec3::new(1.4142135, 1.4142135, 1.0), lamp: Vec3::new(1.1892071, 1.1892071, 1.1892071), neg: Vec3::new(1.1892071, 1.1892071, 1.1892071) } }),
    // 4 Atlantika
    Some(TrackLight { key: 0xef8f4af517d61978, model: Model { dir: Vec3::new(0.4626344, 0.60181504, 0.65099007), s: 1.0, wrap: false, pv: 1, p: 1.0, nv: 0, q: 8.0 }, colour: Lights { sun: Vec3::new(1.4142135, 1.0, 0.5), lamp: Vec3::new(1.0, 1.0, 1.0), neg: Vec3::new(1.4142135, 1.1892071, 1.0) } }),
    // 5 OkkunSpeedway
    Some(TrackLight { key: 0xc0bc28edbebd23e8, model: Model { dir: Vec3::new(-0.48278248, 0.7075718, 0.5160071), s: 1.0, wrap: false, pv: 0, p: 4.0, nv: 0, q: 11.313708 }, colour: Lights { sun: Vec3::new(1.1892071, 1.0, 0.8408964), lamp: Vec3::new(0.8408964, 0.8408964, 0.8408964), neg: Vec3::new(1.1892071, 1.1892071, 1.4142135) } }),
    // 6 Olympos
    Some(TrackLight { key: 0x3aeda23238f98a71, model: Model { dir: Vec3::new(-0.83469576, 0.5484685, 0.049652427), s: 0.70710677, wrap: true, pv: 2, p: 5.656854, nv: 1, q: 8.0 }, colour: Lights { sun: Vec3::new(2.828427, 1.0, 0.35355338), lamp: Vec3::new(1.6817929, 0.8408964, 0.8408964), neg: Vec3::new(2.3784142, 1.1892071, 0.8408964) } }),
    // 7 RuhrStadt
    Some(TrackLight { key: 0x54aff96722cbd8f6, model: Model { dir: Vec3::new(0.047810666, 0.71897864, 0.6933858), s: 2.0, wrap: true, pv: 2, p: 11.313708, nv: 1, q: 11.313708 }, colour: Lights { sun: Vec3::new(1.0, 1.0, 1.1892071), lamp: Vec3::new(0.8408964, 0.70710677, 1.4142135), neg: Vec3::new(1.1892071, 1.1892071, 1.6817929) } }),
    // 8 Goldbridge
    Some(TrackLight { key: 0x79606b320854ab75, model: Model { dir: Vec3::new(0.00658161, 0.99974215, -0.021733716), s: 1.0, wrap: false, pv: 2, p: 4.0, nv: 0, q: 16.0 }, colour: Lights { sun: Vec3::new(1.1892071, 1.4142135, 1.0), lamp: Vec3::new(1.1892071, 1.4142135, 1.1892071), neg: Vec3::new(1.1892071, 1.1892071, 1.1892071) } }),
];

/// The fitted light of `track`, if it has one.
pub fn track_light(track: u32) -> Option<TrackLight> {
    TRACKS.get((track as usize).checked_sub(1)?).copied().flatten()
}

/// REMASTER (#444 phase 2): per `tris` vertex of the world of `track`, its light shares as bytes:
/// `[directional r g b, 255, lamps r g b, ambient part]` (render.rs `SPLIT_ATTRS`, `ambient_byte`). Byte 3 = 0 for a corner
/// without shares, which draws as the bake: a self-lit corner (`selflit`: its MYW bytes all 250 or
/// more, a lit window), one without a normal. Empty when the track has no fit or its world is not
/// the one fitted (another install): the world then draws as the bake.
pub fn world_shares(track: u32, tris: &[Vertex], selflit: &[bool], lights: &[myw::PointLight]) -> Vec<[u8; 8]> {
    Split::of(track, tris, lights).map_or_else(Vec::new, |sp| sp.world(tris, selflit))
}

/// The share bytes of a vertex without shares: drawn as the bake.
pub const NONE: [u8; 8] = [0; 8];

/// The lift bytes of a vertex the unshade step leaves alone (`Split::world_lift`).
pub const NO_LIFT: [u8; 4] = [0; 4];

/// REMASTER unshade (#691 phase B): the light of a vertex that copies the world's baked light (the fill and its stamp
/// copies, the grass, the tree models): its share bytes (`world_shares`' layout) then its lift bytes (`Split::world_lift`'s).
pub type CopyLight = [u8; 12];

/// The `CopyLight` of a vertex without shares and lift: drawn as the bake.
pub const NO_COPY: CopyLight = [0; 12];

/// The `CopyLight` of share bytes `sh` and lift bytes `lift`.
pub fn copy_light(sh: [u8; 8], lift: [u8; 4]) -> CopyLight {
    let mut c = [0; 12];
    c[..8].copy_from_slice(&sh);
    c[8..].copy_from_slice(&lift);
    c
}

/// The share bytes of a `CopyLight`.
pub fn copy_shares(c: &CopyLight) -> [u8; 8] {
    std::array::from_fn(|i| c[i])
}

/// The lift bytes of a `CopyLight`.
pub fn copy_lift(c: &CopyLight) -> [u8; 4] {
    std::array::from_fn(|i| c[8 + i])
}

/// REMASTER unshade (#691 phase B) [design choice]: lift bytes `lift` with the colour gain scaled per channel by `k` (a
/// corner re-baked without a hidden pool, `Scene::hide_bake`: its colour takes `k`, the lift with it [APPROX], the lift's
/// rebuilt light held the hidden lamp too). The `sf` byte is kept.
pub fn scale_lift(lift: [u8; 4], k: [f32; 3]) -> [u8; 4] {
    if lift == NO_LIFT {
        return lift;
    }
    let byte = |x: f32| (x.clamp(0.0, 255.0)).round() as u8;
    [byte(lift[0] as f32 * k[0]), byte(lift[1] as f32 * k[1]), byte(lift[2] as f32 * k[2]), lift[3]]
}

/// REMASTER unshade (#691 phase B) [design choice]: the lift of a vertex of colour `c` that takes its light from a world
/// corner of colour `src` with the lift bytes `lift` (a model in the ground's light, a fill vertex shaded off a corner): its
/// colour gains what the corner's gains, as a share of the colour (`c × d / src` per channel; the corner's ratio capped at
/// `LIFT_K_MAX` − 1 where it was crushed to black). The `sf` byte is kept.
pub fn carry_lift(src: [f32; 3], lift: [u8; 4], c: [f32; 3]) -> [u8; 4] {
    if lift == NO_LIFT {
        return lift;
    }
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    let ch = |k: usize| byte(c[k] * (lift[k] as f32 / 255.0 / src[k].max(1e-3)).min(LIFT_K_MAX - 1.0));
    let out = [ch(0), ch(1), ch(2), lift[3]];
    if out[..3] == [0; 3] { NO_LIFT } else { out }
}

/// A corner in `Split::world_lift`: its light sums, the model's parts of its light and its depth in the negative lights' reach.
type LiftCorner = (Sums, (Vec3, Vec3, Vec3), f32);

/// REMASTER unshade (#691, `Split::world_lift`): the material samples' grid cell and how far a corner looks for samples of
/// its texture (m), and how many of the nearest it takes.
const LIFT_CELL: f32 = 24.0;
const LIFT_SEARCH: f32 = 72.0;
const LIFT_NEAR: usize = 8;
/// REMASTER unshade (#691): the share maths never divides by less than this luma of the stored colour, and the light grows
/// by at most `LIFT_K_MAX` in it (a corner crushed to black; shader.wgsl `unshade`, the same numbers).
pub const LIFT_LUMA_FLOOR: f32 = 0.004;
pub const LIFT_K_MAX: f32 = 64.0;

motor_tune::tunable! {
    /// Unshade (#691): a world corner loses the 1998 authored shade in full from this depth in the negative lights' reach
    /// (the sum over them of (1 − distance / range)²: 0.15 = about 0.6 of one light's range from it); nearer the reach's
    /// edge it keeps part of it, so nothing steps there.
    /// range: 0.01..1
    /// applies: reload
    /// area: Graphics/Shadows
    pub UNSHADE_DEPTH_FULL: f32 = 0.15;
    /// Unshade (#691): two coplanar world faces whose corners at the same place differ by at least this ratio, alike in red,
    /// green and blue, may be 1998 painted shade: a shadow polygon, cut along the shade's outline and painted darker
    /// (`shadow_patches`).
    /// range: 1.05..2
    /// applies: reload
    /// area: Graphics/Shadows
    pub UNSHADE_STEP_MIN: f32 = 1.2;
    /// Unshade (#691): the most a shadow polygon's colour is multiplied by to meet its lit neighbours (a chain: shade
    /// painted on dark paving, Atlantika's plaza ×3.4 then ×2.1 = ×6.2, needs more than 4).
    /// range: 1..16
    /// applies: reload
    /// area: Graphics/Shadows
    pub UNSHADE_GAIN_MAX: f32 = 8.0;
    /// Unshade (#691): a darker patch counts as painted shade, and is lifted, only where something covers its sky more than
    /// the lit side's beside it, by at least this share of the sky (cosine-weighted, within 100 m): dark paving in the open
    /// keeps its colour, the road under a bridge or a gantry is lifted (or under `UNSHADE_COVER_ABS`).
    /// range: 0..1
    /// applies: reload
    /// area: Graphics/Shadows
    pub UNSHADE_COVER_STEP: f32 = 0.15;
    /// Unshade (#691): a darker patch is also lifted where both it and its lit side have at least this share of their sky
    /// covered (the Atlantika chevron wall under the overpass: 0.67, its lit half 0.81): under one deck or roof the step
    /// between them is no sky, so it is painted shade, and the moving shadow stands in there.
    /// range: 0..1
    /// applies: reload
    /// area: Graphics/Shadows
    pub UNSHADE_COVER_ABS: f32 = 0.6;
}

/// REMASTER unshade (#691, `shadow_patches`): two faces are coplanar for the step test within this angle (cos 15°); a step
/// is alike in red, green and blue when its channels' ratios differ by less than this factor.
const FLAT_COS: f32 = 0.966;
const FLAT_NEUTRAL: f32 = 1.12;
/// The sky cover test (`sky_cover`): rays per point, how far a cover counts (m), points per side of a patch.
const COVER_RAYS: usize = 32;
const COVER_REACH: f32 = 100.0;
const COVER_POINTS: usize = 6;

/// A darker patch of `shadow_patches`: its triangles (world triangle indices), area (m²), the gain that lifts it, the step
/// to its lit side before the `UNSHADE_GAIN_MAX` cap, the sky cover over it and over the lit side it is compared with (NaN
/// when not tested), its centre (view space), the texture of its first triangle and whether it was lifted (painted shade)
/// or kept (not covered more than its lit side, nor both under `UNSHADE_COVER_ABS`: a material).
#[derive(Clone, Debug)]
pub struct ShadowPatch {
    pub members: Vec<u32>,
    pub area: f32,
    pub gain: f32,
    pub step: f32,
    pub cover: f32,
    pub lit_cover: f32,
    pub centre: Vec3,
    pub texture: u32,
    pub lifted: bool,
}

/// The mean texel (0..255, the mean of red, green and blue over the opaque texels) of each RGBA8 texture layer.
pub fn layer_means(layers: &[Vec<u8>]) -> Vec<f32> {
    layers
        .iter()
        .map(|px| {
            let (n, s) = px.as_chunks::<4>().0.iter().filter(|t| t[3] >= 128).fold((0u32, 0.0f64), |(n, s), t| (n + 1, s + (t[0] as f64 + t[1] as f64 + t[2] as f64) / 3.0));
            if n > 0 { (s / n as f64) as f32 } else { 255.0 }
        })
        .collect()
}

/// The share of the sky (cosine-weighted round the face's upward side, within `COVER_REACH`) that the world hides from the
/// centre of triangle `t`; 1 for a face with no upward rays.
fn sky_cover(bvh: &crate::probes::Bvh, tris: &[Vertex], t: usize) -> f32 {
    let v = &tris[3 * t..3 * t + 3];
    let n = Vec3::from(v[0].normal).normalize_or_zero();
    let n = if n.y < 0.0 { -n } else { n };
    let o = (Vec3::from(v[0].pos) + Vec3::from(v[1].pos) + Vec3::from(v[2].pos)) / 3.0 + n * 0.05;
    let (ta, tb) = n.any_orthonormal_pair();
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    let (mut hit, mut all) = (0u32, 0u32);
    for k in 0..COVER_RAYS {
        let rad = ((k as f32 + 0.5) / COVER_RAYS as f32).sqrt();
        let ang = golden * k as f32;
        let d = (ta * (rad * ang.cos()) + tb * (rad * ang.sin()) + n * (1.0 - rad * rad).max(0.0).sqrt()).normalize();
        if d.y <= 0.02 {
            continue;
        }
        all += 1;
        hit += bvh.cast(o, d, COVER_REACH).is_some() as u32;
    }
    if all == 0 { 1.0 } else { hit as f32 / all as f32 }
}

/// REMASTER unshade (#691) [design choice; 09-remaster 9.48 "Shadow polygons"]: the 1998 shade that is no light. The
/// artists cut the world mesh along a shade's outline (under a deck, a gantry, beside a wall) and painted the faces inside
/// a flat factor darker; no light of the MYW list explains them and no step shows inside one triangle. Found from the mesh:
/// world triangles (the first `tri_tex.len()`, or all without it; `selflit` corners and faces without a normal out) that
/// share a corner place (1 cm) and lie within 15° of one plane are neighbours. Their corners there are *continuous* when
/// within `UNSHADE_STEP_MIN`, a *step* when the darker side is darker on two corners or more, alike in red, green and blue,
/// by the same factor (across two textures it must also draw darker by it: corner × the texture's mean texel,
/// `layer_mean`, so a bright decal toned down by its corners is no step). Continuous neighbours make patches. A patch that
/// steps down from a lit patch at least half its size (or from a lifted one) takes the median step to it as its gain
/// (chained, at most `UNSHADE_GAIN_MAX`), if the world covers its sky by `UNSHADE_COVER_STEP` more than the lit side's
/// (a chained patch compares with the lit side its chain starts from), or if both sides are covered by `UNSHADE_COVER_ABS`
/// (one deck over both): dark paving in the open is material and stays.
/// Returns the gain per `tris` vertex (1 = none) and every darker patch tested, lifted or not.
pub fn shadow_patches(tris: &[Vertex], selflit: &[bool], tri_tex: &[u32], layer_mean: &[f32]) -> (Vec<f32>, Vec<ShadowPatch>) {
    use std::collections::{BTreeMap, HashMap};
    let nt = if tri_tex.is_empty() { tris.len() / 3 } else { tri_tex.len().min(tris.len() / 3) };
    let normal = |t: usize| Vec3::from(tris[3 * t].normal);
    let ok: Vec<bool> = (0..nt).map(|t| normal(t).length_squared() > 0.5 && (0..3).all(|k| !selflit.get(3 * t + k).copied().unwrap_or(false))).collect();
    let colour = |i: usize| Vec3::new(tris[i].color[0], tris[i].color[1], tris[i].color[2]) + Vec3::splat(1.0 / 255.0);
    let texel = |t: usize| {
        let l = tris[3 * t].layer;
        if l >= 0.0 { layer_mean.get(l as usize).copied().unwrap_or(255.0).max(1.0) } else { 255.0 }
    };
    let tex = |t: usize| tri_tex.get(t).copied().unwrap_or(u32::MAX);
    let area = |t: usize| {
        let p = |k: usize| Vec3::from(tris[3 * t + k].pos);
        0.5 * (p(1) - p(0)).cross(p(2) - p(0)).length()
    };
    // the corners at each place, then the pairs of neighbours: per pair its corners' log luma ratio and whether alike
    let mut at: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for i in (0..nt * 3).filter(|&i| ok[i / 3]) {
        let p = tris[i].pos;
        at.entry(((p[0] * 100.0).round() as i32, (p[1] * 100.0).round() as i32, (p[2] * 100.0).round() as i32)).or_default().push(i as u32);
    }
    let mut rel: BTreeMap<(u32, u32), Vec<(f32, bool)>> = BTreeMap::new();
    for list in at.values() {
        for (a, &i) in list.iter().enumerate() {
            for &j in &list[a + 1..] {
                let (i, j) = if i / 3 < j / 3 { (i as usize, j as usize) } else { (j as usize, i as usize) };
                if i / 3 == j / 3 || normal(i / 3).dot(normal(j / 3)) < FLAT_COS {
                    continue;
                }
                let (ci, cj) = (colour(i), colour(j));
                let r = ci / cj;
                rel.entry(((i / 3) as u32, (j / 3) as u32)).or_default().push(((ci.dot(LUMA) / cj.dot(LUMA)).ln(), r.max_element() / r.min_element() < FLAT_NEUTRAL));
            }
        }
    }
    // patches: union of continuous pairs (the root is the smallest triangle index, so the result does not hang on order)
    let step = UNSHADE_STEP_MIN.get().max(1.01).ln();
    let mut par: Vec<u32> = (0..nt as u32).collect();
    fn find(par: &mut [u32], mut x: u32) -> u32 {
        while par[x as usize] != x {
            par[x as usize] = par[par[x as usize] as usize];
            x = par[x as usize];
        }
        x
    }
    let mut steps: Vec<(u32, u32, f32, usize)> = Vec::new();
    for (&(a, b), v) in &rel {
        let lrs: Vec<f32> = v.iter().map(|x| x.0).collect();
        if lrs.iter().all(|x| x.abs() < step) {
            let (ra, rb) = (find(&mut par, a), find(&mut par, b));
            par[ra.max(rb) as usize] = ra.min(rb);
            continue;
        }
        let (lo, hi) = lrs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        if v.len() < 2 || !v.iter().all(|x| x.1) || hi - lo > step {
            continue;
        }
        let mut s = lrs.clone();
        s.sort_by(f32::total_cmp);
        let lr = s[s.len() / 2];
        if lr.abs() < step {
            continue;
        }
        let (dk, br, s) = if lr < 0.0 { (a, b, -lr) } else { (b, a, lr) };
        if tex(dk as usize) != tex(br as usize) && s - (texel(dk as usize) / texel(br as usize)).ln() < step {
            continue;
        }
        steps.push((dk, br, s, v.len()));
    }
    let comp: Vec<u32> = (0..nt as u32).map(|t| find(&mut par, t)).collect();
    let mut carea: HashMap<u32, f32> = HashMap::new();
    for t in (0..nt).filter(|&t| ok[t]) {
        *carea.entry(comp[t]).or_default() += area(t);
    }
    // per darker patch: (lit patch, step, votes, the lit side's triangle)
    let mut edges: BTreeMap<u32, Vec<(u32, f32, usize, u32)>> = BTreeMap::new();
    for &(dk, br, s, n) in &steps {
        let (a, b) = (comp[dk as usize], comp[br as usize]);
        if a != b {
            edges.entry(a).or_default().push((b, s, n, br));
        }
    }
    let mut members: HashMap<u32, Vec<u32>> = edges.keys().map(|&c| (c, Vec::new())).collect();
    for (t, c) in comp.iter().enumerate() {
        if let Some(m) = members.get_mut(c) {
            m.push(t as u32);
        }
    }
    let largest = |list: &mut Vec<u32>| {
        list.sort_by(|&a, &b| area(b as usize).total_cmp(&area(a as usize)).then(a.cmp(&b)));
        list.dedup();
        list.truncate(COVER_POINTS);
    };
    let (gmax, cstep, cabs) = (UNSHADE_GAIN_MAX.get().max(1.0).ln(), UNSHADE_COVER_STEP.get(), UNSHADE_COVER_ABS.get());
    let mut bvh: Option<crate::probes::Bvh> = None;
    let mut tcover: HashMap<u32, f32> = HashMap::new();
    let mut gain: HashMap<u32, (f32, f32)> = HashMap::new();
    let mut tested: BTreeMap<u32, (f32, f32, f32, f32)> = BTreeMap::new();
    for _ in 0..4 {
        let mut changed = false;
        for (&p, list) in &edges {
            let (mut votes, mut refs, mut lit) = (Vec::new(), Vec::new(), Vec::new());
            for &(b, s, n, bt) in list {
                let lb = gain.get(&b).copied();
                if lb.is_none() && carea.get(&b).copied().unwrap_or(0.0) < 0.5 * carea.get(&p).copied().unwrap_or(0.0) {
                    continue;
                }
                votes.extend(std::iter::repeat_n(s + lb.map_or(0.0, |g| g.0), n));
                match lb {
                    Some((_, r)) => refs.push(r),
                    None => lit.push(bt),
                }
            }
            if votes.is_empty() {
                continue;
            }
            votes.sort_by(f32::total_cmp);
            let raw = votes[votes.len() / 2];
            let g = raw.min(gmax);
            if g <= gain.get(&p).map_or(0.0, |g| g.0) + 1e-4 {
                continue;
            }
            let bvh = bvh.get_or_insert_with(|| crate::probes::Bvh::new((0..nt).map(|t| [0, 1, 2].map(|k| Vec3::from(tris[3 * t + k].pos))).collect()));
            let mut cover = |t: u32| *tcover.entry(t).or_insert_with(|| sky_cover(bvh, tris, t as usize));
            let mut own = members[&p].clone();
            largest(&mut own);
            let cp = own.iter().map(|&t| cover(t)).sum::<f32>() / own.len().max(1) as f32;
            largest(&mut lit);
            refs.extend(lit.iter().map(|&t| cover(t)));
            let cl = refs.iter().sum::<f32>() / refs.len().max(1) as f32;
            tested.insert(p, (g, raw, cp, cl));
            if cp - cl < cstep && cp.min(cl) < cabs {
                continue;
            }
            gain.insert(p, (g, cl));
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let mut per_vertex = vec![1.0f32; tris.len()];
    for t in 0..nt {
        if let Some(&(g, _)) = gain.get(&comp[t]) {
            per_vertex[3 * t..3 * t + 3].fill(g.exp());
        }
    }
    let patches = edges
        .keys()
        .map(|&p| {
            let list = &members[&p];
            let centre = list.iter().map(|&t| (0..3).map(|k| Vec3::from(tris[3 * t as usize + k].pos)).sum::<Vec3>() / 3.0).sum::<Vec3>() / list.len().max(1) as f32;
            let (g, raw, cp, cl) = tested.get(&p).copied().unwrap_or((0.0, f32::NAN, f32::NAN, f32::NAN));
            let lifted = gain.get(&p).map(|x| x.0);
            ShadowPatch { members: list.clone(), area: carea.get(&p).copied().unwrap_or(0.0), gain: lifted.unwrap_or(g).exp(), step: raw.exp(), cover: cp, lit_cover: cl, centre, texture: tex(p as usize), lifted: lifted.is_some() }
        })
        .collect();
    (per_vertex, patches)
}

/// REMASTER unshade (#691): the CPU twin of the shader's `unshade` for the tests and the survey: a corner's colour and
/// its (directional, lamps) shares from its stored colour `c`, share bytes `sh` and lift bytes `lift` at the weight `w`
/// (0 = the bake, 1 = the authored shade out). The colour gains `w d`; by the luma it grew, `k`, the directional share
/// takes `sf` of the growth and the lamps' light stays what it was, so their share shrinks.
pub fn unshade(c: Vec3, sh: [u8; 8], lift: [u8; 4], w: f32) -> (Vec3, Vec3, Vec3) {
    let f = |b: &[u8]| Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32) / 255.0;
    let add = f(&lift[..3]) * w;
    let k = ((c.dot(LUMA) + add.dot(LUMA)) / c.dot(LUMA).max(LIFT_LUMA_FLOOR)).clamp(1.0, LIFT_K_MAX);
    ((c + add).min(Vec3::ONE.max(c)), (f(&sh[..3]) + Vec3::splat((k - 1.0) * lift[3] as f32 / 255.0)) / k, f(&sh[4..7]) / k)
}

/// The luma weights of the ambient byte (`ambient_byte`), as the shader's `lamp_luma`.
const LUMA: Vec3 = Vec3::new(0.3, 0.59, 0.11);

/// Below this ambient part (in units of the ambient light) byte 7 is 0: the corner's light is mostly authored shade and
/// its lamp pool stays baked (#444 phase 4 stage C; shader `POOL_AMB_FLOOR`, the same number).
pub const AMBIENT_FLOOR: f32 = 0.1;

/// REMASTER (#444 phase 4): byte 7 of the share bytes, the corner's ambient part `a` of `Model::share_parts` (luma, 255 =
/// 1, the ambient light itself; 0 below `AMBIENT_FLOOR`). With the rest share it gives the corner's light total (`rest /
/// a`), so a light can be laid on its material colour: the street-lamp pools per pixel (stage C, shader `pool_share`). [APPROX]
/// one value for the three channels: the authored shade's colour is left out (tried as a per-track tint: no closer).
pub fn ambient_byte(a: Vec3) -> u8 {
    let l = a.dot(LUMA);
    if l < AMBIENT_FLOOR { 0 } else { (l.min(1.0) * 255.0).round() as u8 }
}

/// The share bytes of `(directional, lamps)` per channel (`world_shares`' layout).
pub fn share_bytes((fs, fl): (Vec3, Vec3)) -> [u8; 8] {
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(fs.x), byte(fs.y), byte(fs.z), 255, byte(fl.x), byte(fl.y), byte(fl.z), 0]
}

/// REMASTER (#444 phase 3): a track's light split, kept with the scene for what is built after it (the water bed;
/// the fills and grass copy the world corners' shares). None without a fit or on another world (`world_key`).
#[derive(Clone, Debug)]
pub struct Split {
    light: TrackLight,
    lights: Vec<(Vec3, Vec3, f32, f32)>,
}

impl Split {
    pub fn of(track: u32, tris: &[Vertex], lights: &[myw::PointLight]) -> Option<Split> {
        let light = track_light(track)?;
        if world_key(tris) != light.key {
            log::info!(target: "render", "track {track}: the world is not the one the light split was fitted on; no split");
            return None;
        }
        Some(Split { light, lights: lights.iter().map(view_light).collect() })
    }

    /// The share bytes of a point `p` with the normal `n` (view space) under the track's light model; `NONE` without a
    /// normal.
    pub fn at(&self, p: Vec3, n: Vec3) -> [u8; 8] {
        if n.length_squared() < 0.5 {
            return NONE;
        }
        let sums = light_sums(p, n, &self.lights);
        let parts = self.light.model.share_parts(n, &sums.pl, &sums.ng, &self.light.colour);
        let mut b = share_bytes(shares(parts));
        b[7] = ambient_byte(parts.0);
        b
    }

    /// `world_shares` of this split: per `tris` vertex `at`, `NONE` where `selflit`.
    pub fn world(&self, tris: &[Vertex], selflit: &[bool]) -> Vec<[u8; 8]> {
        tris.iter().enumerate().map(|(i, v)| if selflit.get(i).copied().unwrap_or(false) { NONE } else { self.at(Vec3::from(v.pos), Vec3::from(v.normal)) }).collect()
    }

    /// `at` for every vertex of `verts`, by its position and normal.
    pub fn of_verts(&self, verts: &[Vertex]) -> Vec<[u8; 8]> {
        verts.iter().map(|v| self.at(Vec3::from(v.pos), Vec3::from(v.normal))).collect()
    }

    /// REMASTER unshade (#691) [design choice]: per `tris` vertex (`tri_tex`: its triangle's texture, `Scene::world_tri_texture`)
    /// its lift bytes `[d r g b, sf]`: what its colour gains when the 1998 authored shade goes. Scaling the colour by what the
    /// model says the negative lights took leaves about half of the shade (hand edits, corners crushed to black: the #691
    /// study), so a corner in a negative light's reach is rebuilt instead: the material of the nearest corners of its
    /// texture that no negative light reaches (`LIFT_NEAR` of them within `LIFT_SEARCH`, else the texture's mean, else
    /// the corner's own under the model) times the model's light without the negative lights. `d` is that minus the stored
    /// colour, never negative, times how deep the corner lies in the lights' reach (the sum of f², full from
    /// `UNSHADE_DEPTH_FULL`), so it fades to nothing at the reach's edge. `sf`: the part of the lift that goes to the
    /// directional share (the shader's `unshade` then ends on the model's shares without the negative lights). First
    /// (round 3) the shadow polygons are lifted in full to their lit neighbours (`shadow_patches`, `layer_mean` the
    /// textures' mean texels), in reach or not; the material samples and the rebuild start from those lifted colours.
    /// `NO_LIFT` out of reach and off every shadow polygon, where `selflit` and without a normal.
    pub fn world_lift(&self, tris: &[Vertex], selflit: &[bool], tri_tex: &[u32], layer_mean: &[f32]) -> Vec<[u8; 4]> {
        use std::collections::HashMap;
        let flat_gain = shadow_patches(tris, selflit, tri_tex, layer_mean).0;
        let (m, lt) = (&self.light.model, &self.light.colour);
        let tex = |i: usize| tri_tex.get(i / 3).copied().unwrap_or(u32::MAX);
        let cell = |p: Vec3| ((p.x / LIFT_CELL).floor() as i32, (p.z / LIFT_CELL).floor() as i32);
        // per corner its light, or None (left alone)
        let corners: Vec<Option<LiftCorner>> = tris
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let (p, n) = (Vec3::from(v.pos), Vec3::from(v.normal));
                if selflit.get(i).copied().unwrap_or(false) || n.length_squared() < 0.5 {
                    return None;
                }
                let sums = light_sums(p, n, &self.lights);
                let depth: f32 = self.lights.iter().filter(|l| l.2 < 0.0 && l.3 > 1.0 && l.0.distance(p) <= l.3).map(|l| (1.0 - l.0.distance(p) / l.3).powi(2)).sum();
                Some((sums, m.parts(n, &sums.pl, &sums.ng, lt), depth))
            })
            .collect();
        let colour = |i: usize| Vec3::new(tris[i].color[0], tris[i].color[1], tris[i].color[2]);
        // (the colour with its shadow polygon lifted, `shadow_patches`)
        let gain = |i: usize| flat_gain.get(i).copied().unwrap_or(1.0);
        let flat = |i: usize| if gain(i) > 1.0 { (colour(i) * gain(i)).min(Vec3::ONE) } else { colour(i) };
        let free = |(_, s, p): (Vec3, Vec3, Vec3)| Vec3::ONE + s + p;
        // the material samples: the corners no negative light reaches, by texture and cell; and each texture's mean
        let mut grid: HashMap<(u32, i32, i32), Vec<(Vec3, Vec3)>> = HashMap::new();
        let mut mean: HashMap<u32, (Vec3, f32)> = HashMap::new();
        for (i, c) in corners.iter().enumerate() {
            let Some((sums, parts, _)) = c else { continue };
            if sums.ng_in {
                continue;
            }
            let (p, mat) = (Vec3::from(tris[i].pos), flat(i) / free(*parts));
            let (cx, cz) = cell(p);
            grid.entry((tex(i), cx, cz)).or_default().push((p, mat));
            let e = mean.entry(tex(i)).or_insert((Vec3::ZERO, 0.0));
            *e = (e.0 + mat, e.1 + 1.0);
        }
        let reach = (LIFT_SEARCH / LIFT_CELL).ceil() as i32;
        let full = UNSHADE_DEPTH_FULL.get().max(1e-3);
        let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        corners
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let Some((sums, parts, depth)) = c else { return NO_LIFT };
                let in_reach = sums.ng_in && *depth > 0.0;
                if !in_reach && gain(i) <= 1.0 {
                    return NO_LIFT;
                }
                let (p, stored, t) = (Vec3::from(tris[i].pos), colour(i), tex(i));
                // the shadow polygon's lift in full, then the rebuild by the depth in the reach (none out of it)
                let lifted = flat(i);
                let (u, rebuilt) = if in_reach {
                    // the nearest samples of the texture, weighted by 1 / distance
                    let (cx, cz) = cell(p);
                    let mut near: Vec<(f32, Vec3)> = Vec::new();
                    for dx in -reach..=reach {
                        for dz in -reach..=reach {
                            if let Some(list) = grid.get(&(t, cx + dx, cz + dz)) {
                                near.extend(list.iter().map(|&(q, mat)| (q.distance(p), mat)).filter(|&(d, _)| d <= LIFT_SEARCH));
                            }
                        }
                    }
                    near.sort_by(|a, b| a.0.total_cmp(&b.0));
                    near.truncate(LIFT_NEAR);
                    let total = (parts.0 + parts.1 + parts.2).max(Vec3::splat(0.02));
                    let material = if !near.is_empty() {
                        let w: f32 = near.iter().map(|&(d, _)| 1.0 / (d + 1.0)).sum();
                        near.iter().map(|&(d, mat)| mat / (d + 1.0)).sum::<Vec3>() / w
                    } else if let Some(&(sum, n)) = mean.get(&t) {
                        sum / n
                    } else {
                        // (no corner of this texture stands out of the reach: the model's own lift, capped as the study's)
                        lifted * (free(*parts) / total).min(Vec3::splat(4.0)) / free(*parts)
                    };
                    let u = (depth / full).clamp(0.0, 1.0);
                    (u * u * (3.0 - 2.0 * u), (material * free(*parts)).min(Vec3::ONE))
                } else {
                    (0.0, lifted)
                };
                let d = (lifted - stored).max(Vec3::ZERO) + (rebuilt - lifted).max(Vec3::ZERO) * u;
                if d.max_element() < 0.5 / 255.0 {
                    return NO_LIFT;
                }
                // the directional share ends on the model's without the negative lights, by `u`
                let k = ((stored + d).dot(LUMA) / stored.dot(LUMA).max(LIFT_LUMA_FLOOR)).min(LIFT_K_MAX);
                let fs = shares(m.share_parts(Vec3::from(tris[i].normal), &sums.pl, &sums.ng, lt)).0.dot(LUMA);
                let fs_end = fs + ((parts.1 / free(*parts)).dot(LUMA) - fs) * u;
                let sf = if k > 1.001 { (fs_end * k - fs) / (k - 1.0) } else { 0.0 };
                [byte(d.x), byte(d.y), byte(d.z), byte(sf)]
            })
            .collect()
    }

    /// REMASTER street-lamp pools (#444 phase 4 stage C): the positive MYW lights that made the baked lamp pools, as the
    /// shader lights them again per pixel (`Globals::pools`, shader `pool_light`), in the file's order: each one's lamp part
    /// at full strength is `colour × form(f, I, N.L)` in units of the ambient light (`Model::parts`' lamp part).
    pub fn pools(&self) -> Vec<Pool> {
        let (m, lamp) = (self.light.model, self.light.colour.lamp);
        self.lights.iter().filter(|l| l.2 > 0.0 && l.3 > 1.0).map(|&(pos, rgb, intensity, range)| Pool { pos, range, colour: rgb * lamp * m.p, intensity }).collect()
    }

    /// REMASTER hide boxes (#689) [design choice]: the corners of `tris` (with their `Split::world` bytes `shares`) that the
    /// pools `off` (`pools` order) reach, re-baked without those lights: per corner its index, the factor its baked colour
    /// takes (the fit's light total without them over the one with them, per channel, 0..1) and its share bytes without
    /// them. The baked colour is the material times that total and the shares are fractions of it, so the scaled corner
    /// holds no hidden pool far away, while near the camera `pool_share` (rest share / ambient part = 1 / total) lays the
    /// kept pools on the same material as before. Corners out of every hidden reach, or without shares, are not listed.
    pub fn unpool(&self, tris: &[Vertex], shares: &[[u8; 8]], off: &[bool]) -> Vec<(u32, [f32; 3], [u8; 8])> {
        let mut k = 0;
        let hidden: Vec<bool> = self
            .lights
            .iter()
            .map(|l| {
                if l.2 > 0.0 && l.3 > 1.0 {
                    k += 1;
                    off.get(k - 1).copied().unwrap_or(false)
                } else {
                    false
                }
            })
            .collect();
        if !hidden.contains(&true) || shares.len() != tris.len() {
            return Vec::new();
        }
        let kept: Vec<_> = self.lights.iter().zip(&hidden).filter(|(_, &h)| !h).map(|(l, _)| *l).collect();
        let gone: Vec<_> = self.lights.iter().zip(&hidden).filter(|(_, &h)| h).map(|(l, _)| *l).collect();
        let (m, lt) = (&self.light.model, &self.light.colour);
        let total = |(a, s, p): (Vec3, Vec3, Vec3)| (a + s + p).max(Vec3::splat(1e-3));
        let mut out = Vec::new();
        for (i, v) in tris.iter().enumerate() {
            let (p, n) = (Vec3::from(v.pos), Vec3::from(v.normal));
            if shares[i] == NONE || n.length_squared() < 0.5 || !gone.iter().any(|l| l.0.distance(p) <= l.3) {
                continue;
            }
            let (all, without) = (light_sums(p, n, &self.lights), light_sums(p, n, &kept));
            let before = m.share_parts(n, &all.pl, &all.ng, lt);
            let after = m.share_parts(n, &without.pl, &without.ng, lt);
            let mut b = share_bytes(self::shares(after));
            b[7] = ambient_byte(after.0);
            out.push((i as u32, (total(after) / total(before)).clamp(Vec3::ZERO, Vec3::ONE).into(), b));
        }
        out
    }

    /// The positive lights' formula (`PL_NAMES` 0..3) the pools take.
    pub fn pool_form(&self) -> usize {
        self.light.model.pv
    }

    /// The lamp part of the light at `p` with the normal `n` from `pools` (each light times its gain in `gains`, 1 where
    /// missing): the CPU twin of the shader's `pool_light`, for the survey. With every gain 1 and the face normal it is
    /// `Model::parts`' lamp part, the one the bake's lamp share was made from.
    pub fn pool_at(&self, pools: &[Pool], gains: &[f32], p: Vec3, n: Vec3) -> Vec3 {
        let form = self.pool_form();
        pools.iter().enumerate().map(|(i, l)| l.colour * gains.get(i).copied().unwrap_or(1.0) * pool_term(form, l, p, n)).sum()
    }
}

/// One street-lamp pool light (`Split::pools`): position (view space), reach, colour (the light's, the fit's lamp colour and
/// gain), intensity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pool {
    pub pos: Vec3,
    pub range: f32,
    pub colour: Vec3,
    pub intensity: f32,
}

/// The strength of the pool light `l` at `p` with the normal `n` under the formula `form` (`light_sums`, `PL_NAMES` 0..3):
/// f = 1 − d/range, hard N.L as in the bake.
pub fn pool_term(form: usize, l: &Pool, p: Vec3, n: Vec3) -> f32 {
    let to = l.pos - p;
    let d = to.length();
    if d > l.range {
        return 0.0;
    }
    let f = 1.0 - d / l.range;
    let ndl = n.dot(to / d.max(1e-3)).max(0.0);
    match form {
        0 => (f * f * l.intensity).min(0.4) * ndl,
        1 => f * f * l.intensity * ndl,
        2 => f * l.intensity * ndl,
        _ => f * f * l.intensity,
    }
}

motor_tune::tunable! {
    /// REMASTER local lights (#444 phase 4): the world's faces that meet at a corner flatter than this share one smoothed
    /// normal for the dynamic lights (headlights, lamps); a sharper edge keeps its faces flat. 0 = flat faces.
    /// range: 0..90
    /// unit: degrees
    /// applies: reload
    /// area: Graphics/World light
    WORLD_SMOOTH_DEG: f32 = 40.0;
}

/// REMASTER (#444 phase 4) [design choice]: a smoothed normal per corner of the non-indexed triangles `tris` (their plane
/// normals, as `scene::emit` gives the world), as snorm bytes `[x, y, z, 0]` (render.rs `SPLIT_ATTRS`). Corners within 1 cm
/// are one point; a corner takes the sum of the plane normals of the faces at its point whose normal lies within
/// `crease_deg` of its own face's, each weighted by the face's angle at the point (so a quad's diagonal does not matter);
/// faces turned the other way never mix. A triangle without a normal gets 0.
pub fn smooth_normals(tris: &[Vertex], crease_deg: f32) -> Vec<[i8; 4]> {
    use std::collections::HashMap;
    let key = |p: [f32; 3]| p.map(|c| (c * 100.0).round() as i64);
    let n_tri = tris.len() / 3;
    let face = |t: usize| Vec3::from(tris[3 * t].normal).normalize_or_zero();
    // the face's angle at its corner k
    let angle = |t: usize, k: usize| {
        let p = |j: usize| Vec3::from(tris[3 * t + (k + j) % 3].pos);
        let (a, b) = ((p(1) - p(0)).normalize_or_zero(), (p(2) - p(0)).normalize_or_zero());
        a.dot(b).clamp(-1.0, 1.0).acos()
    };
    let mut at: HashMap<[i64; 3], Vec<(u32, u8)>> = HashMap::with_capacity(tris.len());
    for t in 0..n_tri {
        if face(t) == Vec3::ZERO {
            continue;
        }
        for k in 0..3 {
            at.entry(key(tris[3 * t + k].pos)).or_default().push((t as u32, k as u8));
        }
    }
    let cos = crease_deg.clamp(0.0, 180.0).to_radians().cos();
    let snorm = |n: Vec3| [(n.x * 127.0).round() as i8, (n.y * 127.0).round() as i8, (n.z * 127.0).round() as i8, 0];
    let mut out = vec![[0i8; 4]; tris.len()];
    for t in 0..n_tri {
        let nf = face(t);
        if nf == Vec3::ZERO {
            continue;
        }
        for k in 0..3 {
            let mut sum = Vec3::ZERO;
            for &(u, j) in &at[&key(tris[3 * t + k].pos)] {
                let nu = face(u as usize);
                if u as usize == t || nu.dot(nf) >= cos {
                    sum += nu * angle(u as usize, j as usize);
                }
            }
            let n = sum.normalize_or_zero();
            out[3 * t + k] = snorm(if n == Vec3::ZERO { nf } else { n });
        }
    }
    out
}

/// `Scene::world_normals`: `smooth_normals` at `WORLD_SMOOTH_DEG`.
pub fn world_normals(tris: &[Vertex]) -> Vec<[i8; 4]> {
    smooth_normals(tris, WORLD_SMOOTH_DEG.get())
}

/// The snorm bytes of `smooth_normals` for vertices that keep their own normal (the water bed, tree models, the fill).
pub fn normal_bytes(verts: &[Vertex]) -> Vec<[i8; 4]> {
    verts.iter().map(|v| {
        let n = Vec3::from(v.normal).normalize_or_zero();
        [(n.x * 127.0).round() as i8, (n.y * 127.0).round() as i8, (n.z * 127.0).round() as i8, 0]
    }).collect()
}

/// A colour at 250 or more on every channel: a self-lit face (a lit window, a sign), which gets no shares.
pub fn self_lit(c: [f32; 4]) -> bool {
    c[..3].iter().all(|&x| x >= 250.0 / 255.0)
}

/// The world a colour set belongs to: FNV-1a over the positions of `tris` (the constants of
/// `probes.rs` `cache_key`).
pub fn world_key(tris: &[Vertex]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in tris {
        for f in v.pos {
            h ^= f.to_bits() as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Write a colour set: `rgb[i]` belongs to `Scene::tris[i]` of the world with `key`.
pub fn write(path: &Path, key: u64, rgb: &[[f32; 3]]) -> Result<(), String> {
    let mut out = Vec::with_capacity(20 + rgb.len() * 12);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(rgb.len() as u32).to_le_bytes());
    out.extend_from_slice(&key.to_le_bytes());
    out.extend_from_slice(bytemuck::cast_slice(rgb));
    std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

/// The key and the colours of a set written by `write`.
pub fn read(path: &Path) -> Result<(u64, Vec<[f32; 3]>), String> {
    let name = path.display();
    let d = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    if d.len() < 20 || &d[..8] != MAGIC {
        return Err(format!("{name}: not a world colour set"));
    }
    let n = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
    let key = u64::from_le_bytes(d[12..20].try_into().unwrap());
    if d.len() != 20 + n * 12 {
        return Err(format!("{name}: {} bytes for {n} colours", d.len()));
    }
    let rgb = d[20..].as_chunks::<12>().0.iter().map(|c| [0, 4, 8].map(|k| f32::from_le_bytes(c[k..k + 4].try_into().unwrap()))).collect();
    Ok((key, rgb))
}

/// Give the world of `s` the colours of the set at `path` (alpha stays: the Tron code). The
/// fills, tree models, water bed and grass were built from the old colours and keep them.
pub fn apply(s: &mut Scene, path: &Path) -> Result<(), String> {
    let (key, rgb) = read(path)?;
    if rgb.len() != s.tris.len() || key != world_key(&s.tris) {
        return Err(format!("{}: made for another world ({} colours, this track has {} vertices)", path.display(), rgb.len(), s.tris.len()));
    }
    for (v, c) in s.tris.iter_mut().zip(&rgb) {
        v.color[..3].copy_from_slice(c);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_set_round_trip() {
        let rgb = vec![[0.0, 0.25, 1.0], [100.0 * 1.62 / 255.0, f32::MIN_POSITIVE, 0.999_999_9]];
        let path = std::env::temp_dir().join(format!("mh-wcol-test-{}.wcol", std::process::id()));
        write(&path, 0x1234_5678_9abc_def0, &rgb).unwrap();
        let back = read(&path);
        std::fs::remove_file(&path).ok();
        let (key, got) = back.unwrap();
        assert_eq!(key, 0x1234_5678_9abc_def0);
        assert_eq!(got.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>(), rgb.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    }

    #[test]
    fn shares_never_sum_over_one() {
        let m = Model { dir: Vec3::Y, s: 2.0, wrap: true, pv: 2, p: 8.0, nv: 1, q: 6.0 };
        let lights = [(Vec3::new(0.0, 3.0, 0.0), Vec3::ONE, 2.0, 10.0), (Vec3::new(1.0, 2.0, 0.0), Vec3::new(1.0, 0.5, 0.2), -3.0, 8.0)];
        for k in 0..50 {
            let v = Vec3::new(k as f32 * 0.3 - 7.0, 0.0, (k % 7) as f32 - 3.0);
            for n in [Vec3::Y, Vec3::X, Vec3::new(0.0, 0.6, 0.8)] {
                let s = light_sums(v, n, &lights);
                let (fs, fl) = shares(m.parts(n, &s.pl, &s.ng, &Lights::WHITE));
                let sum = fs + fl;
                assert!(fs.min_element() >= 0.0 && fl.min_element() >= 0.0 && sum.max_element() <= 1.0 + 1e-6, "{fs} {fl}");
                let (fs, fl) = shares(m.share_parts(n, &s.pl, &s.ng, &Lights::WHITE));
                assert!(fs.min_element() >= 0.0 && fl.min_element() >= 0.0 && (fs + fl).max_element() <= 1.0 + 1e-6, "{fs} {fl}");
            }
        }
    }

    /// #444 phase 3: the shares' parts are the same light as the fit's, with the authored shade taken off the directional
    /// part first: a corner in a negative light's reach holds less of the sun than one out of it, the lamps' share stays.
    #[test]
    fn negative_lights_come_off_the_directional_part_first() {
        let m = Model { dir: Vec3::Y, s: 0.5, wrap: false, pv: 1, p: 2.0, nv: 1, q: 4.0 };
        let shade = [(Vec3::new(0.0, 4.0, 0.0), Vec3::ONE, -1.0, 10.0), (Vec3::new(0.5, 3.0, 0.0), Vec3::ONE, 1.0, 6.0)];
        let (n, inside, outside) = (Vec3::Y, Vec3::ZERO, Vec3::new(30.0, 0.0, 0.0));
        for v in [inside, outside] {
            let s = light_sums(v, n, &shade);
            let (a, d, p) = m.parts(n, &s.pl, &s.ng, &Lights::WHITE);
            let (a2, d2, p2) = m.share_parts(n, &s.pl, &s.ng, &Lights::WHITE);
            assert!(((a + d + p) - (a2 + d2 + p2)).abs().max_element() < 1e-6 && p == p2 && d2.max_element() <= d.max_element());
        }
        let sun = |v: Vec3| {
            let s = light_sums(v, n, &shade);
            shares(m.share_parts(n, &s.pl, &s.ng, &Lights::WHITE)).0.x
        };
        assert!(sun(inside) < sun(outside) * 0.5, "{} {}", sun(inside), sun(outside));
    }

    /// #691 phase B: a copy with a colour of its own takes the corner's lift as a share of its colour, so under `unshade` it
    /// grows by the corner's ratio; a re-baked corner's lift scales with its colour; no lift stays none; the bytes round-trip.
    #[test]
    fn copies_carry_the_lift_as_a_share_of_their_colour() {
        let (src, lift) = ([0.2, 0.3, 0.4], [51, 51, 51, 200]);
        let c = [0.1, 0.6, 0.2];
        let l = carry_lift(src, lift, c);
        for k in 0..3 {
            let want = (src[k] + 0.2) / src[k];
            assert!(((c[k] + l[k] as f32 / 255.0) / c[k] - want).abs() < 0.03, "{k}: {l:?}");
        }
        assert_eq!(l[3], 200);
        assert_eq!(carry_lift(src, NO_LIFT, c), NO_LIFT);
        assert_eq!(scale_lift([100, 50, 20, 9], [0.5, 1.0, 0.0]), [50, 50, 0, 9]);
        assert_eq!(scale_lift(NO_LIFT, [2.0; 3]), NO_LIFT);
        let cl = copy_light([1, 2, 3, 4, 5, 6, 7, 8], [9, 10, 11, 12]);
        assert_eq!((copy_shares(&cl), copy_lift(&cl)), ([1, 2, 3, 4, 5, 6, 7, 8], [9, 10, 11, 12]));
    }

    /// #691: a road strip of one material under the model's light, part of it under a negative light and darker still by a
    /// hand edit the model knows nothing of: out of the reach no lift; deep in it the lifted colour is the material under
    /// the light without the negative light, hand edit and all; the directional share grows and no shares sum over 1.
    #[test]
    fn lift_rebuilds_the_colour_from_unshaded_neighbours() {
        let lt = Lights { sun: Vec3::new(1.2, 1.0, 0.8), lamp: Vec3::ONE, neg: Vec3::new(1.0, 1.1, 0.9) };
        let lights = vec![(Vec3::new(0.0, 6.0, 0.5), Vec3::ONE, -0.45, 20.0)];
        let model = Model { dir: Vec3::new(0.3, 0.9, 0.1).normalize(), s: 1.0, wrap: false, pv: 1, p: 1.0, nv: 0, q: 8.0 };
        let sp = Split { light: TrackLight { key: 0, model, colour: lt }, lights: lights.clone() };
        let material = Vec3::new(0.3, 0.25, 0.2);
        let mut tris: Vec<Vertex> = (0..40).flat_map(|k| tri([k as f32 * 2.0 - 40.0, 0.0, 0.0], [k as f32 * 2.0 - 38.0, 0.0, 1.0], [k as f32 * 2.0 - 40.0, 0.0, 1.0])).collect();
        for v in &mut tris {
            v.normal = [0.0, 1.0, 0.0];
            let (p, n) = (Vec3::from(v.pos), Vec3::Y);
            let s = light_sums(p, n, &lights);
            let (a, d, pl) = model.parts(n, &s.pl, &s.ng, &lt);
            // (the hand edit: half the light again within 6 m of the light's foot)
            let edit = if p.x.abs() < 6.0 { 0.5 } else { 1.0 };
            let c = (material * (a + d + pl).max(Vec3::ZERO) * edit).min(Vec3::ONE);
            v.color = [c.x, c.y, c.z, 1.0];
        }
        let (shares, lift) = (sp.world(&tris, &[]), sp.world_lift(&tris, &[], &[], &[]));
        let free = material * (Vec3::ONE + lt.sun * model.dir.y);
        let (mut deep, mut out) = (0, 0);
        for (i, v) in tris.iter().enumerate() {
            let (p, c) = (Vec3::from(v.pos), Vec3::new(v.color[0], v.color[1], v.color[2]));
            for w in [0.0, 0.3, 1.0] {
                let (c2, fs, fl) = unshade(c, shares[i], lift[i], w);
                assert!(c2.cmpge(c).all() && fs.min_element() >= 0.0 && (fs + fl).max_element() <= 1.0 + 1e-5, "{i} {w}: {c2} {fs} {fl}");
            }
            if p.distance(lights[0].0) > lights[0].3 {
                out += 1;
                assert_eq!(lift[i], NO_LIFT, "{i}");
            } else if p.x.abs() < 6.0 {
                deep += 1;
                let (c2, fs, _) = unshade(c, shares[i], lift[i], 1.0);
                assert!((c2 - free).abs().max_element() < 0.01, "{i}: {c2} {free}");
                assert!(fs.x > unshade(c, shares[i], lift[i], 0.0).1.x, "{i}");
            }
        }
        assert!(deep > 10 && out > 10, "{deep} {out}");
        // a self-lit corner and one without a normal are left alone
        tris[60].normal = [0.0; 3];
        let selflit: Vec<bool> = (0..tris.len()).map(|i| i == 63).collect();
        let lift = sp.world_lift(&tris, &selflit, &[], &[]);
        assert!(lift[60] == NO_LIFT && lift[63] == NO_LIFT);
    }

    /// #444 phase 4 stage C: the per-pixel pool at a corner, laid on the corner's material (rest share / ambient part), is
    /// the corner's baked lamp share: the shader's hand-over cannot jump there. A pool light with gain 0 leaves nothing.
    #[test]
    fn pools_give_the_lamp_share_back_at_a_corner() {
        let lt = Lights { sun: Vec3::new(1.2, 1.0, 0.8), lamp: Vec3::new(1.0, 0.9, 0.7), neg: Vec3::ONE };
        let lights = vec![(Vec3::new(0.0, 6.0, 0.0), Vec3::new(1.0, 0.8, 0.5), 1.5, 30.0), (Vec3::new(9.0, 7.0, 4.0), Vec3::ONE, 0.8, 25.0), (Vec3::new(3.0, 4.0, 0.0), Vec3::ONE, -1.0, 0.5)];
        for pv in 0..4 {
            let model = Model { dir: Vec3::new(0.3, 0.9, 0.1).normalize(), s: 0.5, wrap: false, pv, p: 2.0, nv: 3, q: 0.0 };
            let sp = Split { light: TrackLight { key: 0, model, colour: lt }, lights: lights.clone() };
            let pools = sp.pools();
            assert_eq!(pools.len(), 2);
            for k in 0..20 {
                let (v, n) = (Vec3::new(k as f32 - 10.0, 0.0, (k % 5) as f32), if k % 2 == 0 { Vec3::Y } else { Vec3::new(0.6, 0.8, 0.0) });
                let s = light_sums(v, n, &sp.lights);
                let parts = model.share_parts(n, &s.pl, &s.ng, &lt);
                let (fs, fl) = shares(parts);
                let rest = Vec3::ONE - fs - fl;
                let px = rest / parts.0 * sp.pool_at(&pools, &[], v, n);
                assert!((px - fl).abs().max_element() < 1e-5, "{pv} {k}: {px} {fl}");
                assert!(sp.pool_at(&pools, &[0.0, 0.0], v, n) == Vec3::ZERO);
            }
        }
    }

    /// #689: a hidden pool leaves the corners it reaches with a darker colour and no lamp share of its own, the rest
    /// unlisted; near the camera the kept pools land on the same material (colour × rest share / ambient part holds).
    #[test]
    fn unpool_takes_a_hidden_pool_out() {
        let lt = Lights { sun: Vec3::new(1.2, 1.0, 0.8), lamp: Vec3::new(1.0, 0.9, 0.7), neg: Vec3::ONE };
        let lights = vec![(Vec3::new(0.0, 6.0, 0.0), Vec3::new(1.0, 0.8, 0.5), 1.5, 12.0), (Vec3::new(3.0, 4.0, 0.0), Vec3::ONE, -1.0, 0.5), (Vec3::new(8.0, 5.0, 0.0), Vec3::ONE, 0.8, 9.0)];
        let model = Model { dir: Vec3::new(0.3, 0.9, 0.1).normalize(), s: 0.5, wrap: false, pv: 2, p: 2.0, nv: 3, q: 0.0 };
        let sp = Split { light: TrackLight { key: 0, model, colour: lt }, lights };
        let tris: Vec<Vertex> = (0..12).flat_map(|k| tri([k as f32 * 3.0 - 6.0, 0.0, 0.0], [k as f32 * 3.0 - 5.0, 0.0, 1.0], [k as f32 * 3.0 - 6.0, 0.0, 1.0])).map(|mut v| {
            v.normal = [0.0, 1.0, 0.0];
            v
        }).collect();
        let shares = sp.world(&tris, &[]);
        assert!(sp.unpool(&tris, &shares, &[]).is_empty() && sp.unpool(&tris, &shares, &[false, false]).is_empty());
        let fix = sp.unpool(&tris, &shares, &[true, false]);
        let reach = |i: usize| Vec3::from(tris[i].pos).distance(Vec3::new(0.0, 6.0, 0.0)) <= 12.0;
        assert_eq!(fix.iter().map(|f| f.0 as usize).collect::<Vec<_>>(), (0..tris.len()).filter(|&i| reach(i)).collect::<Vec<_>>());
        assert!(fix.len() < tris.len());
        let byte = |b: u8| b as f32 / 255.0;
        for &(i, k, b) in &fix {
            let (old, k) = (shares[i as usize], Vec3::from(k));
            assert!(k.max_element() < 1.0 && k.min_element() > 0.0, "{i}: {k}");
            // what is left of the lamp share is the other pool's
            let p = Vec3::from(tris[i as usize].pos);
            if p.distance(Vec3::new(8.0, 5.0, 0.0)) > 9.0 {
                assert_eq!(&b[4..7], &[0, 0, 0], "{i}");
            }
            // colour × rest / ambient part: the near path's material, kept within the bytes' rounding
            let rest = |b: [u8; 8]| Vec3::ONE - Vec3::new(byte(b[0]), byte(b[1]), byte(b[2])) - Vec3::new(byte(b[4]), byte(b[5]), byte(b[6]));
            assert_eq!(b[7], old[7]);
            let (m0, m1) = (rest(old), rest(b) * k);
            assert!((m0 - m1).abs().max_element() < 0.02, "{i}: {m0} {m1}");
        }
    }

    /// #691 round 3: a ground of 2 m cells with an 8 m patch painted ×0.47. Under a deck it is a shadow polygon and comes
    /// back level with its lit neighbours; in the open (dark paving), tinted (not alike in red, green and blue) or as a
    /// bright decal toned down by its corners (another texture, twice the mean texel, the corners at half) it is kept.
    #[test]
    fn shadow_polygons_are_lifted_only_under_cover() {
        let lit = 0.6f32;
        let build = |patch: [f32; 3], deck: bool, decal: bool| {
            let (mut tris, mut tex) = (Vec::new(), Vec::new());
            for x in 0..20 {
                for z in 0..20 {
                    let (x0, z0) = (x as f32 * 2.0, z as f32 * 2.0);
                    let inside = (8..12).contains(&x) && (8..12).contains(&z);
                    let c = if inside { patch } else { [lit; 3] };
                    let layer = if inside && decal { 1.0 } else { 0.0 };
                    for t in [tri([x0, 0.0, z0], [x0, 0.0, z0 + 2.0], [x0 + 2.0, 0.0, z0]), tri([x0 + 2.0, 0.0, z0], [x0, 0.0, z0 + 2.0], [x0 + 2.0, 0.0, z0 + 2.0])] {
                        tris.extend(t.map(|mut v| {
                            v.color = [c[0], c[1], c[2], 1.0];
                            v.layer = layer;
                            v
                        }));
                        tex.push(layer as u32);
                    }
                }
            }
            if deck {
                for t in [tri([16.0, 1.0, 16.0], [16.0, 1.0, 24.0], [24.0, 1.0, 16.0]), tri([24.0, 1.0, 16.0], [16.0, 1.0, 24.0], [24.0, 1.0, 24.0])] {
                    tris.extend(t);
                    tex.push(2);
                }
            }
            let (gain, patches) = shadow_patches(&tris, &[], &tex, &[100.0, 200.0]);
            // the gain at a corner in the middle of the patch, and the most any corner outside it takes
            let at = |p: [f32; 3]| tris.iter().position(|v| v.pos == p).map_or(1.0, |i| gain[i]);
            let outside = (0..800 * 3).filter(|&i| !(16.0..=24.0).contains(&tris[i].pos[0]) || !(16.0..=24.0).contains(&tris[i].pos[2])).map(|i| gain[i]).fold(1.0f32, f32::max);
            (at([20.0, 0.0, 20.0]), outside, patches)
        };
        let shade = [lit * 0.47; 3];
        let (g, out, p) = build(shade, true, false);
        assert!((g - 2.11).abs() < 0.03 && out == 1.0, "under a deck: {g} {out} {p:?}");
        assert!(p.iter().any(|p| p.lifted && p.cover - p.lit_cover >= UNSHADE_COVER_STEP.get()), "{p:?}");
        let (g, _, p) = build(shade, false, false);
        assert!(g == 1.0 && p.iter().all(|p| !p.lifted), "in the open: {g} {p:?}");
        let (g, _, _) = build([lit * 0.47, lit * 0.7, lit * 0.47], true, false);
        assert_eq!(g, 1.0, "tinted");
        let (g, _, _) = build([lit * 0.5; 3], true, true);
        assert_eq!(g, 1.0, "a toned decal");
    }

    #[test]
    fn shade_under_one_deck_over_both_sides_and_chains_past_four() {
        // a 40 m floor, a darker square in the middle (and a still darker one inside it), and a deck over [lo, hi]²
        let build = |colour: &dyn Fn(i32, i32) -> f32, lo: f32, hi: f32| {
            let mut tris = Vec::new();
            for x in 0..20 {
                for z in 0..20 {
                    let (x0, z0, c) = (x as f32 * 2.0, z as f32 * 2.0, colour(x, z));
                    for t in [tri([x0, 0.0, z0], [x0, 0.0, z0 + 2.0], [x0 + 2.0, 0.0, z0]), tri([x0 + 2.0, 0.0, z0], [x0, 0.0, z0 + 2.0], [x0 + 2.0, 0.0, z0 + 2.0])] {
                        tris.extend(t.map(|mut v| {
                            v.color = [c, c, c, 1.0];
                            v
                        }));
                    }
                }
            }
            tris.extend(tri([lo, 1.0, lo], [lo, 1.0, hi], [hi, 1.0, lo]));
            tris.extend(tri([hi, 1.0, lo], [lo, 1.0, hi], [hi, 1.0, hi]));
            let tex = vec![0u32; tris.len() / 3];
            let (gain, patches) = shadow_patches(&tris, &[], &tex, &[100.0]);
            (tris.iter().position(|v| v.pos == [20.0, 0.0, 20.0]).map_or(1.0, |i| gain[i]), patches)
        };
        let (lit, shade) = (0.6f32, 0.6 * 0.47);
        let square = |x: i32, z: i32| if (8..12).contains(&x) && (8..12).contains(&z) { shade } else { lit };
        // one deck over the patch and every side of it: no cover step, both sides covered
        let (g, p) = build(&square, -10.0, 50.0);
        assert!((g - 2.11).abs() < 0.03, "under one deck: {g} {p:?}");
        assert!(p.iter().any(|p| p.lifted && p.cover - p.lit_cover < UNSHADE_COVER_STEP.get() && p.cover.min(p.lit_cover) >= UNSHADE_COVER_ABS.get()), "{p:?}");
        // shade on dark paving: ×2.1 then ×2.9 (the colours are offset by 1/255), lifted by the whole chain (more than 4)
        let chain = |x: i32, z: i32| if (9..11).contains(&x) && (9..11).contains(&z) { shade / 3.0 } else { square(x, z) };
        let (g, p) = build(&chain, 14.0, 26.0);
        assert!((g - 6.17).abs() < 0.1, "chained: {g} {p:?}");
    }

    fn tri(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [Vertex; 3] {
        let n = (Vec3::from(b) - Vec3::from(a)).cross(Vec3::from(c) - Vec3::from(a)).normalize();
        [a, b, c].map(|pos| Vertex { pos, uv: [0.0; 2], color: [0.5; 4], layer: 0.0, normal: n.into(), env: 0.0 })
    }

    fn unpack(b: [i8; 4]) -> Vec3 {
        Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32).normalize_or_zero()
    }

    /// #444 phase 4: two faces folded by 10 degrees share a normal at their common edge, a 90 degree fold stays flat, and
    /// faces turned the other way at the same place do not mix.
    #[test]
    fn smooth_normals_follow_the_crease() {
        // two triangles meeting along x = 0 on the z axis, the second tilted by `deg` about it
        let fold = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            let mut v = tri([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.5]).to_vec();
            v.extend(tri([0.0, 0.0, 0.0], [c, s, 0.5], [0.0, 0.0, 1.0]));
            v
        };
        let v = fold(10.0);
        let n = smooth_normals(&v, 40.0);
        assert!(unpack(n[0]).distance(unpack(n[3])) < 0.02, "{:?} {:?}", n[0], n[3]);
        assert!(unpack(n[0]).dot(Vec3::from(v[0].normal)) < 0.999);
        let v = fold(90.0);
        let n = smooth_normals(&v, 40.0);
        assert!(unpack(n[0]).distance(Vec3::from(v[0].normal)) < 0.02 && unpack(n[3]).distance(Vec3::from(v[3].normal)) < 0.02);
        // the same triangle twice, once flipped
        let mut v = tri([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).to_vec();
        v.extend(tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        let n = smooth_normals(&v, 40.0);
        assert!(unpack(n[0]).distance(Vec3::from(v[0].normal)) < 0.02 && unpack(n[3]).distance(Vec3::from(v[3].normal)) < 0.02);
    }

    /// A flat quad weighs the same at a corner whichever diagonal splits it (angle weights), next to a bent face.
    #[test]
    fn smooth_normals_ignore_the_diagonal() {
        let (a, b, c, d) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        let mut p = tri(a, c, b).to_vec();
        p.extend(tri(a, d, c));
        // a third face on edge a-b, tilted by 22 degrees, so the corner a sees a bend
        p.extend(tri(a, b, [0.5, -0.4, -1.0]));
        let mut q = tri(a, d, b).to_vec();
        q.extend(tri(b, d, c));
        q.extend(tri(a, b, [0.5, -0.4, -1.0]));
        let (np, nq) = (smooth_normals(&p, 60.0), smooth_normals(&q, 60.0));
        // the corner at `a` of the third face
        assert!(unpack(np[6]).distance(unpack(nq[6])) < 0.03, "{:?} {:?}", np[6], nq[6]);
    }

    /// `Split::world` is `at` at every corner, `NONE` where self-lit or without a normal.
    #[test]
    fn split_world_is_at_per_corner() {
        let light = TrackLight { key: 0, model: Model { dir: Vec3::new(0.6, 0.8, 0.0), s: 0.7, wrap: true, pv: 2, p: 3.0, nv: 0, q: 6.0 }, colour: Lights::WHITE };
        let sp = Split { light, lights: vec![(Vec3::new(1.0, 2.0, 0.0), Vec3::ONE, 1.5, 8.0), (Vec3::new(-2.0, 3.0, 1.0), Vec3::ONE, -1.0, 9.0)] };
        let v = |x: f32, n: [f32; 3]| Vertex { pos: [x, 0.0, 0.0], uv: [0.0; 2], color: [0.5; 4], layer: 0.0, normal: n, env: 0.0 };
        let tris = [v(0.0, [0.0, 1.0, 0.0]), v(1.0, [1.0, 0.0, 0.0]), v(2.0, [0.0; 3]), v(3.0, [0.0, 1.0, 0.0])];
        let got = sp.world(&tris, &[false, false, false, true]);
        assert_eq!(got[0], sp.at(Vec3::ZERO, Vec3::Y));
        assert_eq!(got[1], sp.at(Vec3::X, Vec3::X));
        assert_eq!((got[2], got[3]), (NONE, NONE));
        assert_eq!(got[0][3], 255);
        // byte 7: the ambient part, 1 out of the negative light's reach
        assert_eq!(sp.at(Vec3::new(30.0, 0.0, 0.0), Vec3::Y)[7], 255);
        assert_eq!(sp.of_verts(&tris[..2]), got[..2]);
    }
}
