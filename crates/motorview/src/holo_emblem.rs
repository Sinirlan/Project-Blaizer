//! REMASTER podium emblem, Hologram 3D (#719): the place numeral (1ST / 2ND / 3RD) as an extruded solid from the Orbitron
//! ExtraBold outlines, for the additive hologram material of `emblem_holo.wgsl` (render.rs `emblem_pass`). Design choice
//! after concept 6 of `reference_materials/ui-overhaul/trophy-overhaul/` (`hologram3d` in `assets/trophy.js`).
//!
//! One mesh per place, built once on first use. Units: the digit's height is 1, the line is centred on its box, +x
//! right, +y up, +z towards the eye (the frame of `FinishEmblem::rig`, level with the world and facing the camera). Parts, by `Vertex::env`:
//! the two faces (`FACE`), the walls between them (`WALL`, `uv.y` = depth 0 back .. 1 front, for the ribs), an outline
//! band on each face (`EDGE`, `uv.y` = across the band -1 .. 1 for the core line and its glow) and the chromatic fringes
//! (`FRINGE_RED` behind, `FRINGE_BLUE` in front). `Vertex::color` is the place's hologram colour.
//!
//! Phase 2: the emitter rig (`frame`): floor rings, the cone of rings and the scan disc, level with the world under the
//! numeral, and the numeral's spin-in, sway and flicker, timed as the mockup (`.h3-*` in `assets/trophy.css`). Every
//! element's opacity goes in `Vertex::color`'s alpha, built each frame from the seconds since the finish.
//!
//! Phase 3: what the game's callout panels need (`bin/motorhead/hud_emblem.rs`): their timing (`callout`, `sheen`) and
//! where the numeral stands on screen (`screen_box`).

use crate::render::{Camera, FinishEmblem};
use crate::scene::Vertex;
use crate::ui_font::HudFont;
use glam::{Mat4, Vec2, Vec3};
use std::borrow::Cow;
use std::f32::consts::TAU;
use std::sync::OnceLock;

motor_tune::tunable! {
    /// REMASTER (#719): height of the hologram podium emblem's digit [design choice: about the height of the
    /// original's `.myo` at rest, 1.76 m ahead of the eye: a third of the screen height, as in the mockup].
    /// range: 0.1..3
    /// unit: m
    /// area: Graphics/Podium emblem
    pub HOLO_EMBLEM_HEIGHT: f32 = 0.88;
    /// REMASTER (#719): depth of the hologram numeral as a share of its height (ticket: about 0.2).
    /// range: 0.02..1
    /// applies: on restart
    /// area: Graphics/Podium emblem
    HOLO_EMBLEM_DEPTH: f32 = 0.2;
    /// REMASTER (#719): half width of the outline band on the numeral's faces (its glow; the bright core is
    /// `EDGE_CORE` of it in emblem_holo.wgsl), as a share of the digit's height. The mockup's 9 px glow on a 250 px digit.
    /// range: 0.002..0.1
    /// applies: on restart
    /// area: Graphics/Podium emblem
    HOLO_EMBLEM_GLOW: f32 = 0.03;
    /// REMASTER (#719): sideways shift of the red / blue fringes behind / in front of the faces, share of the height
    /// (the mockup's 3 px on a 250 px digit).
    /// range: 0..0.05
    /// applies: on restart
    /// area: Graphics/Podium emblem
    HOLO_EMBLEM_FRINGE: f32 = 0.012;
    /// REMASTER (#719): how far the emitter's floor lies below the numeral's centre, in digit heights [design choice: the
    /// mockup's 1.13 puts the floor ring on the picture's bottom edge with the game's wider field, 74 degrees high against
    /// its 29].
    /// range: 0.3..2
    /// area: Graphics/Podium emblem
    pub HOLO_EMBLEM_FLOOR: f32 = 0.85;
    /// REMASTER (#719): scale of every ring's radius (floor rings, cone, scan disc) against the mockup's [design choice,
    /// as `HOLO_EMBLEM_FLOOR`].
    /// range: 0.3..2
    /// area: Graphics/Podium emblem
    pub HOLO_EMBLEM_RINGS: f32 = 0.8;
    /// REMASTER (#719): how much the faint dark haze behind the numeral darkens the scene at its centre, 0 = none [design
    /// choice: the mockup README's scrim, so the light-only hologram reads over a bright sky by day].
    /// range: 0..1
    /// area: Graphics/Podium emblem
    pub HOLO_EMBLEM_SCRIM: f32 = 0.55;
}

/// `Vertex::env` of the parts (outside every band `vs_remaster` and vblur.wgsl look at; only emblem_holo.wgsl reads them)
pub const FACE: f32 = 30.0;
pub const WALL: f32 = 31.0;
pub const EDGE: f32 = 32.0;
pub const FRINGE_RED: f32 = 33.0;
pub const FRINGE_BLUE: f32 = 34.0;
/// the rig's parts: a ring band (`uv.y` across -1 .. 1, `layer` = the core's share of the band, 1 = no glow), the same
/// dashed (`uv.x` = turns), the floor's glow disc and the scan disc's fill (`uv.y` = r / R), the dark scrim (`uv` -1 .. 1
/// over its ellipse; drawn by its own darkening pipeline)
pub const RING: f32 = 35.0;
pub const RING_DASH: f32 = 36.0;
pub const DISC: f32 = 37.0;
pub const SCAN_FILL: f32 = 38.0;
pub const SCRIM: f32 = 39.0;

/// one pixel of the mockup in digit heights (its digit is 250 px high)
const PX: f32 = 1.0 / 250.0;
/// the top of the cone at the numeral's centre [design choice: the mockup's 160 px over it, with the eye about level with
/// the centre and 2 digit heights away in the game (5.6 in the mockup), opens the upper rings into wide ellipses across
/// the sky], and the scan disc's climb to the mockup's 140 px over it
const CONE_TOP: f32 = 0.0;
const SCAN_TOP: f32 = 140.0 * PX;
/// the cone rings' light against the mockup's alphas; they are dashed (its 1.5 px borders alias into faint dashes at that
/// slant)
const CONE_GAIN: f32 = 0.6;
/// segments of a ring
const RING_SEGS: usize = 160;

/// the mockup's numeral: digit at 340 px, suffix at 100 px, 8 px apart, the suffix's foot 6 px up (APPROX of its
/// `align-items: flex-end` with the digit's 0.8 line height)
const SUFFIX: f32 = 100.0 / 340.0;
const GAP: f32 = 8.0 / 340.0;
const SUFFIX_RISE: f32 = 6.0 / 340.0;
/// the fringes sit this far off the faces (the mockup's 4 px)
const FRINGE_OFF: f32 = 4.0 / 250.0;
/// the fringe line's half width (the mockup's 2 px stroke)
const FRINGE_HALF: f32 = 1.0 / 250.0;
/// steps of a flattened curve
const CURVE_STEPS: usize = 8;

/// The hologram colour of a place (0 = 1st): the mockup's `color-mix(in srgb, var(--holo) 40%, #8fd0ff)` with gold
/// `#ffd27a`, silver `#cfeaff`, bronze `#f6b47e` (gamma space, as the rest of the renderer).
pub fn place_colour(place: usize) -> [f32; 3] {
    let holo = [[0xff, 0xd2, 0x7a], [0xcf, 0xea, 0xff], [0xf6, 0xb4, 0x7e]][place.min(2)];
    let ice = [0x8f, 0xd0, 0xff];
    std::array::from_fn(|k| (0.4 * holo[k] as f32 + 0.6 * ice[k] as f32) / 255.0)
}

/// The place's own colour (0 = 1st): gold `#ffd27a`, silver `#cfeaff`, bronze `#f6b47e` (the mockup's `--holo`).
pub fn place_holo(place: usize) -> [f32; 3] {
    rgb([[0xff, 0xd2, 0x7a], [0xcf, 0xea, 0xff], [0xf6, 0xb4, 0x7e]][place.min(2)])
}

fn rgb(c: [u8; 3]) -> [f32; 3] {
    c.map(|k| k as f32 / 255.0)
}

/// The numeral mesh of a place (0 = 1st), built on first use.
pub fn mesh(place: usize) -> &'static [Vertex] {
    static MESHES: OnceLock<[Vec<Vertex>; 3]> = OnceLock::new();
    &MESHES.get_or_init(|| std::array::from_fn(build))[place.min(2)]
}

/// Outline -> closed loops (font units, y up), curves flattened.
#[derive(Default)]
struct Loops {
    loops: Vec<Vec<Vec2>>,
    cur: Vec<Vec2>,
}

impl Loops {
    fn to(&mut self, p: Vec2) {
        if self.cur.last() != Some(&p) {
            self.cur.push(p);
        }
    }
    fn at(&self) -> Vec2 {
        self.cur.last().copied().unwrap_or(Vec2::ZERO)
    }
}

impl ttf_parser::OutlineBuilder for Loops {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.cur.push(Vec2::new(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to(Vec2::new(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (p0, p1, p2) = (self.at(), Vec2::new(x1, y1), Vec2::new(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            self.to(p0 * (1.0 - t) * (1.0 - t) + p1 * 2.0 * t * (1.0 - t) + p2 * t * t);
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (p0, p1, p2, p3) = (self.at(), Vec2::new(x1, y1), Vec2::new(x2, y2), Vec2::new(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            self.to(p0 * u * u * u + p1 * 3.0 * u * u * t + p2 * 3.0 * u * t * t + p3 * t * t * t);
        }
    }
    fn close(&mut self) {
        let mut l = std::mem::take(&mut self.cur);
        while l.len() > 1 && l.first() == l.last() {
            l.pop();
        }
        if l.len() >= 3 {
            self.loops.push(l);
        }
    }
}

/// The loops of the numeral line of `place`, in digit heights, centred on its box.
fn outline(place: usize) -> Vec<Vec<Vec2>> {
    let face = ttf_parser::Face::parse(HudFont::Orbitron.bytes(), 0).expect("Orbitron parses");
    let (digit, suffix) = [('1', "ST"), ('2', "ND"), ('3', "RD")][place.min(2)];
    let glyph = |c: char| face.glyph_index(c).unwrap_or_default();
    // one digit height in font units: the digit's own box
    let units = face.glyph_bounding_box(glyph(digit)).map_or(face.units_per_em() as f32 * 0.7, |b| (b.y_max - b.y_min) as f32);
    let mut out = Vec::new();
    let mut put = |c: char, scale: f32, pen: Vec2| -> f32 {
        let mut l = Loops::default();
        face.outline_glyph(glyph(c), &mut l);
        ttf_parser::OutlineBuilder::close(&mut l);
        out.extend(l.loops.into_iter().map(|lp| lp.into_iter().map(|p| pen + p * scale).collect::<Vec<_>>()));
        face.glyph_hor_advance(glyph(c)).unwrap_or(0) as f32 * scale
    };
    let k = 1.0 / units;
    let mut x = put(digit, k, Vec2::ZERO) + GAP;
    for c in suffix.chars() {
        x += put(c, k * SUFFIX, Vec2::new(x, SUFFIX_RISE));
    }
    let (lo, hi) = out.iter().flatten().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let mid = 0.5 * (lo + hi);
    for p in out.iter_mut().flatten() {
        *p -= mid;
    }
    out
}

/// Per loop corner: the miter direction (the mean of its two edges' left normals) scaled so a band along it is `1` wide
/// on both edges (clamped at sharp corners).
fn miters(l: &[Vec2]) -> Vec<Vec2> {
    let n = l.len();
    let normal = |a: Vec2, b: Vec2| (b - a).normalize_or_zero().perp();
    (0..n)
        .map(|i| {
            let (n0, n1) = (normal(l[(i + n - 1) % n], l[i]), normal(l[i], l[(i + 1) % n]));
            let m = (n0 + n1).normalize_or(n1);
            m / m.dot(n1).max(0.35)
        })
        .collect()
}

fn build(place: usize) -> Vec<Vertex> {
    let loops = outline(place);
    let colour = place_colour(place);
    let half_d = 0.5 * HOLO_EMBLEM_DEPTH.get();
    let vert = |p: Vec3, n: Vec3, uv: [f32; 2], env: f32| Vertex { pos: p.into(), uv, color: [colour[0], colour[1], colour[2], 1.0], layer: -1.0, normal: n.into(), env };
    let mut v = Vec::new();
    let quad = |v: &mut Vec<Vertex>, q: [Vertex; 4]| v.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    // the faces: front at +half_d, back (seen mirrored from behind) at -half_d
    let refs: Vec<&[Vec2]> = loops.iter().map(|l| l.as_slice()).collect();
    if let Some((pts, tris)) = crate::procgen::rimplate::fill(&refs) {
        for (z, n) in [(half_d, Vec3::Z), (-half_d, Vec3::NEG_Z)] {
            for t in &tris {
                v.extend(t.map(|i| {
                    let p = pts[i as usize];
                    vert(p.extend(z), n, p.into(), FACE)
                }));
            }
        }
    }
    let (glow, fringe) = (HOLO_EMBLEM_GLOW.get(), HOLO_EMBLEM_FRINGE.get());
    for l in &loops {
        let n = l.len();
        // the walls, depth 0 (back) .. 1 (front) in uv.y; the normal across the edge (its sign does not matter: the
        // shader takes |n.v|)
        for i in 0..n {
            let (a, b) = (l[i], l[(i + 1) % n]);
            let nn = (b - a).normalize_or_zero().perp().extend(0.0);
            let s = [0.0, a.distance(b)];
            quad(
                &mut v,
                [vert(a.extend(-half_d), nn, [s[0], 0.0], WALL), vert(b.extend(-half_d), nn, [s[1], 0.0], WALL), vert(b.extend(half_d), nn, [s[1], 1.0], WALL), vert(a.extend(half_d), nn, [s[0], 1.0], WALL)],
            );
        }
        // the outline bands on the faces and the fringes off them: (half width, z, x shift, normal, part)
        let m = miters(l);
        let bands = [
            (glow, half_d, 0.0, Vec3::Z, EDGE),
            (glow, -half_d, 0.0, Vec3::NEG_Z, EDGE),
            (FRINGE_HALF, -half_d - FRINGE_OFF, -fringe, Vec3::NEG_Z, FRINGE_RED),
            (FRINGE_HALF, half_d + FRINGE_OFF, fringe, Vec3::Z, FRINGE_BLUE),
        ];
        for (w, z, dx, nz, part) in bands {
            let at = |i: usize, side: f32| (l[i] + Vec2::new(dx, 0.0) + m[i] * w * side).extend(z);
            for i in 0..n {
                let j = (i + 1) % n;
                quad(&mut v, [vert(at(i, -1.0), nz, [0.0, -1.0], part), vert(at(j, -1.0), nz, [0.0, -1.0], part), vert(at(j, 1.0), nz, [0.0, 1.0], part), vert(at(i, 1.0), nz, [0.0, 1.0], part)]);
            }
        }
    }
    v
}

// ---- timing (the mockup's CSS animations; seconds since the finish) ----

/// CSS `cubic-bezier(x1, y1, x2, y2)` at time share `t` (0 .. 1): the curve's y where its x is `t` (bisection).
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let b = |a: f32, c: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * c * s * s * (1.0 - s) + s * s * s;
    let t = t.clamp(0.0, 1.0);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if b(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    b(y1, y2, 0.5 * (lo + hi))
}

/// CSS timing functions: `ease`, `ease-out`, `ease-in-out`, and the rings' `cubic-bezier(.2,.8,.3,1.2)`
type Curve = fn(f32) -> f32;
const EASE: Curve = |t| cubic_bezier(0.25, 0.1, 0.25, 1.0, t);
const EASE_OUT: Curve = |t| cubic_bezier(0.0, 0.0, 0.58, 1.0, t);
const EASE_IN_OUT: Curve = |t| cubic_bezier(0.42, 0.0, 0.58, 1.0, t);
const RING_IN: Curve = |t| cubic_bezier(0.2, 0.8, 0.3, 1.2, t);

/// An opacity fading in from `start` over `dur` along `curve` (0 before, 1 after; an overshoot is clamped).
fn fade(t: f32, start: f32, dur: f32, curve: Curve) -> f32 {
    if t <= start {
        0.0
    } else if t >= start + dur {
        1.0
    } else {
        curve((t - start) / dur).clamp(0.0, 1.0)
    }
}

/// The spin-in about the upright axis (`spin3`): -720 degrees to 0 over 0.5 .. 2.0 s, decelerating.
pub fn spin_deg(t: f32) -> f32 {
    if t >= 2.0 {
        0.0
    } else {
        -720.0 * (1.0 - cubic_bezier(0.15, 0.7, 0.25, 1.0, (t - 0.5) / 1.5))
    }
}

/// The sway's reach to each side, degrees.
const SWAY: f32 = 22.0;

/// The sway once it has landed (`sway3`): 0 / -22 / +22 / 0 degrees at 0 / 25 / 75 / 100 % of 9 s from 2 s, eased per
/// step. APPROX: CSS's rotateY sense is not matched (either way shows the depth).
pub fn sway_deg(t: f32) -> f32 {
    if t <= 2.0 {
        return 0.0;
    }
    let p = ((t - 2.0) / 9.0).fract();
    let step = |a: f32, b: f32, from: f32, to: f32| a + (b - a) * EASE_IN_OUT((p - from) / (to - from));
    if p < 0.25 {
        step(0.0, -SWAY, 0.0, 0.25)
    } else if p < 0.75 {
        step(-SWAY, SWAY, 0.25, 0.75)
    } else {
        step(SWAY, 0.0, 0.75, 1.0)
    }
}

/// The numeral's flicker (`h3flick`, brightness only): every 5 s from 3.2 s, x0.5 at 2 .. 3 % and x0.85 at 55 .. 56 %.
pub fn flicker(t: f32) -> f32 {
    if t < 3.2 {
        return 1.0;
    }
    let p = (t - 3.2) % 5.0;
    if (0.1..0.15).contains(&p) {
        0.5
    } else if (2.75..2.8).contains(&p) {
        0.85
    } else {
        1.0
    }
}

/// The scan disc (`slice3`): 0.9 s passes at 0.5 s, then at 6, 12, .. s (the ticket's "every 6 s"; the mockup's CSS
/// loops it every 0.9 s after 6 s, read as a slip). (climb 0 floor .. 1 top, opacity) during a pass.
pub fn scan(t: f32) -> Option<(f32, f32)> {
    const DUR: f32 = 0.9;
    let since = if (0.5..0.5 + DUR).contains(&t) {
        t - 0.5
    } else if t >= 6.0 && t % 6.0 < DUR {
        t % 6.0
    } else {
        return None;
    };
    let p = since / DUR;
    let a = (p / 0.06).min((1.0 - p) / 0.06).clamp(0.0, 1.0);
    Some((cubic_bezier(0.4, 0.0, 0.2, 1.0, p), a))
}

/// One callout panel at its moment (the mockup's `.h-lead` / `.h-call`): the leader line's drawn length from the
/// numeral's side (mockup px; the caller clips it to the line), the dot's opacity and the card's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Callout {
    pub lead: f32,
    pub dot: f32,
    pub card: f32,
}

/// The callout that starts `delay` seconds after the finish, at `t`: the line draws in over 0.45 s (a 260 px dash, so a
/// short line is whole early), the dot fades in over 0.3 s, the card 0.25 s later.
pub fn callout(t: f32, delay: f32) -> Callout {
    Callout { lead: 260.0 * fade(t, delay, 0.45, EASE_OUT), dot: fade(t, delay, 0.3, EASE_OUT), card: fade(t, delay + 0.25, 0.3, EASE_OUT) }
}

/// The glass cards' sheen (`sheen`: every 6 s from 2 s, across in 1.2 s): how far its band has moved, in band widths
/// from the card's left edge (-1.6 off the left .. 7 off the right).
pub fn sheen(t: f32) -> f32 {
    if t < 2.0 {
        return -1.6;
    }
    let p = ((t - 2.0) / 6.0).fract() / 0.2;
    -1.6 + 8.6 * cubic_bezier(0.6, 0.0, 0.3, 1.0, p.min(1.0))
}

/// Where the numeral stands on a HUD canvas (`screen_box`), canvas px.
#[derive(Clone, Copy, Debug)]
pub struct ScreenBox {
    pub centre: [f32; 2],
    /// half its width at rest, facing the eye
    pub half: f32,
    /// the furthest it reaches to either side while it sways (the near end grows)
    pub reach: f32,
}

/// Where the numeral stands on a HUD canvas `w` wide and 480 high seen by `cam` (the main view); `None` behind the eye.
pub fn screen_box(e: &FinishEmblem, cam: &Camera, w: f32) -> Option<ScreenBox> {
    // the main view's projection (render.rs: the TV camera's zoom, Vert+)
    let tan_y = (crate::render::FOV_X.get().to_radians() * 0.5).tan() / cam.zoom / crate::render::field_aspect(!cam.lens_across, w / 480.0);
    // a point of the numeral (digit heights) on the canvas
    let project = |m: Mat4, p: Vec3| {
        let d = m.transform_point3(p) - cam.pos;
        let z = d.dot(cam.forward());
        let f = 240.0 / (tan_y * z);
        (z > 0.05).then(|| [w * 0.5 + d.dot(cam.right()) * f, 240.0 - d.dot(cam.up()) * f])
    };
    let (hw, hd) = (half_width(e.place), 0.5 * HOLO_EMBLEM_DEPTH.get());
    let centre = project(e.rig, Vec3::ZERO)?;
    let half = (project(e.rig, Vec3::X * hw)?[0] - centre[0]).abs();
    let mut reach = half;
    for turn in [-SWAY, 0.0, SWAY] {
        let m = e.rig * Mat4::from_rotation_y(turn.to_radians());
        for (x, z) in [(-hw, -hd), (-hw, hd), (hw, -hd), (hw, hd)] {
            reach = reach.max((project(m, Vec3::new(x, 0.0, z))?[0] - centre[0]).abs());
        }
    }
    Some(ScreenBox { centre, half, reach })
}

/// The numeral's overall fade-in (the mockup's slices fade in back to front over 0.55 .. 1.14 s, 0.35 s each).
fn numeral_fade(t: f32) -> f32 {
    fade(t, 0.55, 0.6 + 0.35, EASE_OUT)
}

// ---- the rig (digit heights; +y up, +z towards the eye, the numeral's centre at the origin) ----

fn flat(p: Vec3, uv: [f32; 2], c: [f32; 3], a: f32, layer: f32, part: f32) -> Vertex {
    Vertex { pos: p.into(), uv, color: [c[0], c[1], c[2], a], layer, normal: [0.0, 1.0, 0.0], env: part }
}

/// A flat ring of radius `r` at height `y`: a core line `core_px` wide with a glow `glow_px` out on both sides (mockup
/// pixels), turned by `turn` turns (the dashes move with it).
#[allow(clippy::too_many_arguments)]
fn ring(out: &mut Vec<Vertex>, r: f32, y: f32, core_px: f32, glow_px: f32, c: [f32; 3], a: f32, part: f32, turn: f32) {
    if a <= 0.0 {
        return;
    }
    let half = (0.5 * core_px + glow_px) * PX;
    let core = 0.5 * core_px * PX / half;
    let at = |k: usize, side: f32| {
        let s = k as f32 / RING_SEGS as f32;
        let th = TAU * (s + turn);
        let rr = (r + side * half).max(0.0);
        flat(Vec3::new(rr * th.cos(), y, -rr * th.sin()), [s, side], c, a, core, part)
    };
    for k in 0..RING_SEGS {
        let q = [at(k, -1.0), at(k + 1, -1.0), at(k + 1, 1.0), at(k, 1.0)];
        out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    }
}

/// A flat disc of radius `r` at height `y` (`uv.y` = r / R).
fn disc(out: &mut Vec<Vertex>, r: f32, y: f32, a: f32, part: f32) {
    if a <= 0.0 {
        return;
    }
    let at = |k: usize| {
        let th = TAU * k as f32 / RING_SEGS as f32;
        flat(Vec3::new(r * th.cos(), y, -r * th.sin()), [0.0, 1.0], [1.0; 3], a, 0.0, part)
    };
    let mid = flat(Vec3::new(0.0, y, 0.0), [0.0, 0.0], [1.0; 3], a, 0.0, part);
    for k in 0..RING_SEGS {
        out.extend([mid, at(k), at(k + 1)]);
    }
}

/// The still part of the rig at `t`: the floor's glow disc and three rings, the dashed ring (turning), the cone's 13 rings.
fn rig(place: usize, t: f32, floor: f32, k: f32) -> Vec<Vertex> {
    let (ice, pale, cone) = (rgb([0x8f, 0xd0, 0xff]), rgb([0xe6, 0xf6, 0xff]), rgb([160, 215, 255]));
    let y = -floor;
    let mut v = Vec::new();
    disc(&mut v, 330.0 * PX * k, y, fade(t, 0.0, 0.5, EASE), DISC);
    ring(&mut v, 255.0 * PX * k, y, 2.5, 14.0, ice, fade(t, 0.0, 0.45, RING_IN), RING, 0.0);
    ring(&mut v, 214.0 * PX * k, y, 2.0, 0.0, pale, fade(t, 0.05, 0.5, RING_IN), RING_DASH, (t - 0.6).max(0.0) / 12.0);
    ring(&mut v, 170.0 * PX * k, y, 2.0, 12.0, place_holo(place), fade(t, 0.1, 0.55, RING_IN), RING, 0.0);
    // the cone: from just over the floor up to `CONE_TOP` over the centre (the mockup's 10 + 36 i px of its 442)
    for i in 0..13 {
        let fi = i as f32;
        let h = y + (10.0 + 36.0 * fi) / 442.0 * (floor + CONE_TOP).max(0.0);
        let a = CONE_GAIN * (0.75 - 0.05 * fi) * fade(t, 0.25 + 0.035 * fi, 0.5, EASE_OUT);
        ring(&mut v, (255.0 + 7.0 * fi) * PX * k, h, if i % 4 == 0 { 2.2 } else { 1.5 }, 0.0, cone, a, RING_DASH, 0.0);
    }
    v
}

/// The scan disc at its own origin (raised by its model): a faint fill, a white edge in an ice glow.
fn scan_disc(a: f32, k: f32) -> Vec<Vertex> {
    let r = 300.0 * PX * k;
    let mut v = Vec::new();
    disc(&mut v, r, 0.0, a, SCAN_FILL);
    ring(&mut v, r, 0.0, 0.0, 18.0, rgb([0x8f, 0xd0, 0xff]), 0.9 * a, RING, 0.0);
    ring(&mut v, r, 0.0, 2.0, 0.0, [1.0; 3], a, RING, 0.0);
    v
}

/// Half the width of a place's numeral (digit heights).
fn half_width(place: usize) -> f32 {
    static W: OnceLock<[f32; 3]> = OnceLock::new();
    W.get_or_init(|| std::array::from_fn(|p| mesh(p).iter().filter(|v| v.env == FACE).fold(0.0f32, |w, v| w.max(v.pos[0].abs()))))[place.min(2)]
}

/// `src` moved to the world by `m` (positions only: the rig's parts are flat and unlit).
fn world(m: Mat4, src: &[Vertex]) -> impl Iterator<Item = Vertex> + '_ {
    src.iter().map(move |v| Vertex { pos: m.transform_point3(Vec3::from(v.pos)).into(), ..*v })
}

/// What `Gpu::emblem_pass` and `motion_pass` draw of one emblem.
pub struct EmblemFrame {
    /// the dark scrim (world space), drawn first by the darkening pipeline
    pub scrim: Vec<Vertex>,
    /// the numeral and the rig (world space), drawn additive
    pub glow: Vec<Vertex>,
    /// (mesh, model) of each moving piece for the velocity pass: the numeral, the still rig, the scan disc during a pass
    pub motion: Vec<(Cow<'static, [Vertex]>, Mat4)>,
}

/// The emblem at its moment: the rig level with the world at `FinishEmblem::rig`, the numeral spun and swayed in it.
pub fn frame(e: &FinishEmblem) -> EmblemFrame {
    let (t, floor, k) = (e.secs, HOLO_EMBLEM_FLOOR.get(), HOLO_EMBLEM_RINGS.get());
    let numeral = e.rig * Mat4::from_rotation_y((spin_deg(t) + sway_deg(t)).to_radians());
    let src = mesh(e.place);
    let (flick, depth) = (flicker(t), HOLO_EMBLEM_DEPTH.get().max(1e-3));
    let mut glow = Vec::with_capacity(src.len() + 20 * 6 * RING_SEGS);
    // the numeral, back to front: each depth fades in 0.35 s, from 0.55 s (back) to 1.14 s (front); the fringes at 1.1 s
    glow.extend(src.iter().map(|v| {
        let from = if v.env == FRINGE_RED || v.env == FRINGE_BLUE { 1.1 } else { 0.55 + (v.pos[2] / depth + 0.5).clamp(0.0, 1.0) * 0.594 };
        let a = fade(t, from, 0.35, EASE_OUT) * flick;
        let n = numeral.transform_vector3(Vec3::from(v.normal)).normalize_or_zero();
        Vertex { pos: numeral.transform_point3(Vec3::from(v.pos)).into(), normal: n.into(), color: [v.color[0], v.color[1], v.color[2], a], ..*v }
    }));
    let still = rig(e.place, t, floor, k);
    glow.extend(world(e.rig, &still));
    let mut motion = vec![(Cow::Borrowed(src), numeral), (Cow::Owned(still), e.rig)];
    if let Some((climb, a)) = scan(t) {
        let m = e.rig * Mat4::from_translation(Vec3::Y * (-floor + climb * (floor + SCAN_TOP)));
        let d = scan_disc(a, k);
        glow.extend(world(m, &d));
        motion.push((Cow::Owned(d), m));
    }
    // the scrim: an ellipse just behind the numeral, a little wider and taller than it
    let a = HOLO_EMBLEM_SCRIM.get() * numeral_fade(t);
    let mut scrim = Vec::new();
    if a > 0.0 {
        let (w, h, z) = (half_width(e.place) + 0.3, 0.8, -0.5 * depth - 0.1);
        let q = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| flat(Vec3::new(x * w, y * h, z), [x, y], [0.0; 3], a, 0.0, SCRIM));
        scrim.extend(world(e.rig, &[q[0], q[1], q[2], q[0], q[2], q[3]]));
    }
    EmblemFrame { scrim, glow, motion }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every place builds a closed numeral: faces, walls and bands, about one digit high, centred.
    #[test]
    fn numerals_build() {
        for place in 0..3 {
            let m = mesh(place);
            assert!(m.len() > 600, "place {place}: {} vertices", m.len());
            for part in [FACE, WALL, EDGE, FRINGE_RED, FRINGE_BLUE] {
                assert!(m.iter().any(|v| v.env == part), "place {place}: no part {part}");
            }
            let faces = m.iter().filter(|v| v.env == FACE);
            let (lo, hi) = faces.fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), v| (lo.min(Vec2::new(v.pos[0], v.pos[1])), hi.max(Vec2::new(v.pos[0], v.pos[1]))));
            assert!((hi.y - lo.y - 1.0).abs() < 0.05, "place {place}: height {}", hi.y - lo.y);
            assert!((lo + hi).length() < 1e-3, "place {place}: not centred");
            assert!(hi.x - lo.x > 1.0 && hi.x - lo.x < 3.5, "place {place}: width {}", hi.x - lo.x);
        }
    }

    /// The CSS curves: the bezier's ends, the spin landing at 0 by 2 s and only slowing down, the sway's period and
    /// extremes, the flicker's steps, the scan's passes.
    #[test]
    fn timing() {
        assert!(cubic_bezier(0.15, 0.7, 0.25, 1.0, 0.0).abs() < 1e-4 && (cubic_bezier(0.15, 0.7, 0.25, 1.0, 1.0) - 1.0).abs() < 1e-4);
        assert!((cubic_bezier(0.42, 0.0, 0.58, 1.0, 0.5) - 0.5).abs() < 1e-3);
        assert_eq!(spin_deg(2.0), 0.0);
        assert!((spin_deg(0.5) + 720.0).abs() < 0.1);
        let mut last = spin_deg(0.5);
        for i in 1..=30 {
            let s = spin_deg(0.5 + i as f32 * 0.05);
            assert!(s >= last - 1e-3, "spin goes back at {i}");
            last = s;
        }
        assert!((sway_deg(2.0 + 2.25) + 22.0).abs() < 0.01 && (sway_deg(2.0 + 6.75) - 22.0).abs() < 0.01);
        assert!((sway_deg(2.0 + 2.25 + 9.0) - sway_deg(2.0 + 2.25)).abs() < 0.01 && sway_deg(1.0) == 0.0);
        assert_eq!((flicker(3.0), flicker(3.32), flicker(3.4), flicker(5.97), flicker(8.32)), (1.0, 0.5, 1.0, 0.85, 0.5));
        assert!(scan(0.4).is_none() && scan(0.95).is_some() && scan(1.5).is_none() && scan(6.45).is_some() && scan(12.2).is_some() && scan(7.0).is_none());
        let (climb, a) = scan(0.95).unwrap();
        assert!(climb > 0.3 && climb < 1.0 && a == 1.0);
    }

    /// The callouts: nothing before their start, the line whole before the card, all there 0.55 s later; the sheen's
    /// passes; the numeral's box centred for a camera that looks at it and a third of the height high.
    #[test]
    fn callouts() {
        assert_eq!(callout(1.7, 1.7), Callout { lead: 0.0, dot: 0.0, card: 0.0 });
        let mid = callout(1.9, 1.7);
        assert!(mid.lead > 80.0 && mid.dot > 0.5 && mid.card == 0.0, "{mid:?}");
        assert_eq!(callout(2.25, 1.7), Callout { lead: 260.0, dot: 1.0, card: 1.0 });
        assert!(sheen(1.0) == -1.6 && sheen(2.6) > -1.6 && sheen(2.6) < 7.0 && (sheen(4.0) - 7.0).abs() < 1e-3 && (sheen(8.6) - sheen(2.6)).abs() < 1e-3);
        let cam = Camera::new(Vec3::new(3.0, 2.0, -5.0), 0.7, 0.0);
        let h = HOLO_EMBLEM_HEIGHT.get();
        let rig = Mat4::from_cols((cam.right() * h).extend(0.0), (Vec3::Y * h).extend(0.0), (-cam.forward() * h).extend(0.0), (cam.pos + cam.forward() * 1.76).extend(1.0));
        let e = FinishEmblem { place: 1, secs: 4.0, prop: 0, classic: Mat4::IDENTITY, rig };
        let at = screen_box(&e, &cam, 853.0).unwrap();
        assert!((at.centre[0] - 426.5).abs() < 0.1 && (at.centre[1] - 240.0).abs() < 0.1, "{at:?}");
        // 0.88 m of digit at 1.76 m, tan(fov_y / 2) = 0.75: a third of the 480 px
        let digit = at.half / half_width(1);
        assert!((digit - 160.0).abs() < 0.5, "{digit}");
        assert!(at.reach > at.half * 1.05 && at.reach < at.half * 1.4, "{at:?}");
        assert!(screen_box(&e, &Camera { yaw: cam.yaw + std::f32::consts::PI, ..cam }, 853.0).is_none());
    }

    /// The rig at rest has every part, 16 rings (13 of them the cone) and a scrim; nothing shows before the finish.
    #[test]
    fn rig_builds() {
        let e = FinishEmblem { place: 0, secs: 4.0, prop: 0, classic: Mat4::IDENTITY, rig: Mat4::IDENTITY };
        let f = frame(&e);
        for part in [RING, RING_DASH, DISC] {
            assert!(f.glow.iter().any(|v| v.env == part), "no part {part}");
        }
        assert_eq!(rig(0, 4.0, 1.0, 1.0).len(), (16 * 6 + 3) * RING_SEGS);
        assert_eq!(f.scrim.len(), 6);
        assert_eq!(f.motion.len(), 2);
        assert!(frame(&FinishEmblem { secs: 0.95, ..e }).glow.iter().any(|v| v.env == SCAN_FILL));
        let start = frame(&FinishEmblem { secs: 0.0, ..e });
        assert!(start.scrim.is_empty() && start.glow.iter().all(|v| v.color[3] == 0.0));
    }
}
