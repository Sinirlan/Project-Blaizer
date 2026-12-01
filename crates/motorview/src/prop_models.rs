//! REMASTER (#756 phase 3) scene objects whose mesh ships with the game instead of coming from the install: an added
//! scene (`motor_sim::props::extra_scene`) names them `LoadObject Remaster\Objects\<stem>.lwo`
//! (`motor_sim::props::EMBEDDED_DIR`).
//!
//! The models are slim GLBs made by `tools/props/hs_train_prep.py` (Atlantika's high-speed train cars, CC-BY-4.0 by
//! dannzjs, credit in `assets/props/LICENSE.md`): untextured, one primitive per material, already in metres and in the
//! renderer's view axes (x along the car, y up, z towards the viewer; game z = -z), wound counter-clockwise from
//! outside, origin at rail level between the bogies.

//!
//! REMASTER (#757) rigged models (`RIGS`) replace a scene object of the install in Remaster (`motor_sim::props::REPLACED`):
//! one mesh per part node, posed per frame by `part_matrices`. Made by `tools/props/vtol_prep.py` (Olympos's VTOL,
//! CC-BY-SA-4.0 by Herrsher): same axes and units as above, nose at -z, each part's vertices in its node's frame.
//! Its glTF animations are clips (`Clip`: LINEAR or STEP channels, CUBICSPLINE is refused) the caller scrubs: the node
//! TRS is the clips' first frame, a clip's channels replace the properties they drive (#757 phase 2).

use std::sync::OnceLock;

use glam::{Mat4, Quat, Vec3};

use crate::scene::{Vertex, PROP_ENV, rgba_obj};

/// The embedded models by `LoadObject` stem.
static MODELS: [(&str, &[u8]); 2] = [
    ("hs_front", include_bytes!("../../../assets/props/trains/hs_front.glb")),
    ("hs_wagon", include_bytes!("../../../assets/props/trains/hs_wagon.glb")),
];

/// The embedded rigged models by rig stem (`motor_sim::props::REPLACED`).
static RIGS: [(&str, &[u8]); 1] = [("vtol", include_bytes!("../../../assets/props/vtol/vtol.glb"))];

motor_tune::tunable! {
    /// REMASTER (#757) Olympos VTOL: below this horizontal speed the nacelles point straight up (hover) [design choice].
    /// range: 0..30
    /// unit: m/s
    /// area: Graphics/VTOL
    VTOL_HOVER_SPEED: f32 = 4.0;
    /// REMASTER (#757) Olympos VTOL: above this horizontal speed the nacelles are level (cruise); between the two they
    /// swing smoothly [design choice].
    /// range: 1..80
    /// unit: m/s
    /// area: Graphics/VTOL
    VTOL_CRUISE_SPEED: f32 = 20.0;
    /// REMASTER (#757) Olympos VTOL: the gear is down only below this height over the pad (the motion's lowest key) ...
    /// [design choice]
    /// range: 0..40
    /// unit: m
    /// area: Graphics/VTOL
    VTOL_GEAR_HEIGHT: f32 = 10.0;
    /// REMASTER (#757) Olympos VTOL: ... and below this horizontal speed (the motion skims low and fast mid-loop: no gear
    /// there) [design choice].
    /// range: 0..80
    /// unit: m/s
    /// area: Graphics/VTOL
    VTOL_GEAR_SPEED: f32 = 14.0;
    /// REMASTER (#757) Olympos VTOL: how fast the nacelles swing, in whole Tilt clips per second (0.5: up to level in
    /// 2 s) [design choice].
    /// range: 0.1..5
    /// unit: 1/s
    /// area: Graphics/VTOL
    VTOL_TILT_RATE: f32 = 0.5;
    /// REMASTER (#757) Olympos VTOL: how fast the gear folds or drops, in whole Gear clips per second (0.4: 2.5 s, down
    /// just before the touch-down) [design choice].
    /// range: 0.1..5
    /// unit: 1/s
    /// area: Graphics/VTOL
    VTOL_GEAR_RATE: f32 = 0.4;
    /// REMASTER (#757 phase 3) Olympos VTOL: a nacelle's jet plume at full thrust (lift-off, hover, landing), from the
    /// nozzle; it stops at the pad [design choice].
    /// range: 0..20
    /// unit: m
    /// area: Graphics/VTOL
    VTOL_FLAME_LENGTH: f32 = 6.0;
    /// REMASTER (#757 phase 3) Olympos VTOL: the plume's width (a column, as wide all along) [design choice: about the
    /// nozzle's 1.05 x 0.52 m slot].
    /// range: 0.05..3
    /// unit: m
    /// area: Graphics/VTOL
    VTOL_FLAME_WIDTH: f32 = 1.1;
    /// REMASTER (#757 phase 3) Olympos VTOL: the plume parked on the pad, a share of `VTOL_FLAME_LENGTH` (a glow at the
    /// nozzle) [design choice].
    /// range: 0..1
    /// area: Graphics/VTOL
    VTOL_FLAME_IDLE: f32 = 0.12;
    /// REMASTER (#757 phase 3) Olympos VTOL: the plume in cruise (nacelles level, not climbing), a share of
    /// `VTOL_FLAME_LENGTH` [design choice].
    /// range: 0..1
    /// area: Graphics/VTOL
    VTOL_FLAME_CRUISE: f32 = 0.45;
    /// REMASTER (#757 phase 3) Olympos VTOL: climbing this fast gives full thrust whatever the nacelles' tilt [design
    /// choice].
    /// range: 0.1..20
    /// unit: m/s
    /// area: Graphics/VTOL
    VTOL_CLIMB_FULL: f32 = 3.0;
    /// REMASTER (#757 phase 3) Olympos VTOL: the jets spool up over this long before lift-off [design choice].
    /// range: 0.1..5
    /// unit: s
    /// area: Graphics/VTOL
    VTOL_SPOOL_UP: f32 = 1.5;
    /// REMASTER (#757 phase 3) Olympos VTOL: ... and die back to the glow over this long after touch-down [design
    /// choice].
    /// range: 0.1..5
    /// unit: s
    /// area: Graphics/VTOL
    VTOL_SPOOL_DOWN: f32 = 1.0;
    /// REMASTER (#757 phase 3) Olympos VTOL: how fast the plume flickers (its length and the shader's ripples) [design
    /// choice].
    /// range: 0..40
    /// unit: Hz
    /// area: Graphics/VTOL
    VTOL_FLAME_FLICKER: f32 = 9.0;
    /// REMASTER (#757 phase 3) Olympos VTOL: how much the plume's length flickers, a share of it [design choice].
    /// range: 0..0.5
    /// area: Graphics/VTOL
    VTOL_FLAME_JITTER: f32 = 0.06;
}

/// A material rougher than this has no clear coat: no environment reflection [design choice: the prep writes the
/// clear-coated paints at 0.04, the matte ones keep the source's 0.82].
const GLOSS_ROUGHNESS: f32 = 0.5;

/// One parsed triangle corner: position and normal (view axes), base colour (gamma 0..255), gloss.
#[derive(Clone, Copy)]
struct Corner {
    pos: [f32; 3],
    normal: [f32; 3],
    colour: [u8; 4],
    gloss: bool,
}

/// The triangles of embedded model `stem`, coloured like a lit scene object (`rgba_obj` x `object_scale`, untextured);
/// None for an unknown stem or a model that does not parse (logged once).
pub fn tris(stem: &str, object_scale: [f32; 3]) -> Option<Vec<Vertex>> {
    static PARSED: OnceLock<Vec<Option<Vec<Corner>>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        MODELS
            .iter()
            .map(|(name, bytes)| match parse(bytes) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!(target: "render", "scene model {name}: does not load: {e}");
                    None
                }
            })
            .collect()
    });
    let i = MODELS.iter().position(|(n, _)| n.eq_ignore_ascii_case(stem))?;
    let corners = parsed.get(i)?.as_ref()?;
    Some(vertices(corners, object_scale))
}

/// One node of a rigged model: its parent, rest transform (translation, rotation, scale) and the part its mesh is.
struct RigNode {
    parent: Option<usize>,
    rest: (Vec3, Quat, Vec3),
    part: Option<usize>,
}

/// A parsed rigged model: its node tree, per part (a node with a mesh, in node order) the triangles in that node's
/// frame and the node, and its clips.
struct Rig {
    nodes: Vec<RigNode>,
    parts: Vec<(usize, Vec<Corner>)>,
    clips: Vec<Clip>,
    /// REMASTER (#757 phase 3) per part named `nacelle_*`: (part, its nozzle in the part's frame), `nacelle_nozzle`
    nozzles: Vec<(usize, Vec3)>,
}

/// One glTF animation: its name and channels; its length is its last key time.
struct Clip {
    name: String,
    len: f32,
    channels: Vec<Channel>,
}

/// The property a channel drives.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Path {
    Translation,
    Rotation,
    Scale,
}

/// One animated property of one node: key times (seconds, rising) and values (xyz, or a quaternion xyzw).
struct Channel {
    node: usize,
    path: Path,
    step: bool,
    times: Vec<f32>,
    values: Vec<[f32; 4]>,
}

impl Channel {
    /// The value at `t` seconds: the end keys held outside the keys, LINEAR = lerp (slerp for a rotation), STEP = the
    /// key at or before `t`.
    fn sample(&self, t: f32) -> [f32; 4] {
        let k = &self.times;
        let i = k.partition_point(|&x| x <= t);
        if i == 0 {
            return self.values[0];
        }
        if i >= k.len() || self.step {
            return self.values[i - 1];
        }
        let (a, b) = (self.values[i - 1], self.values[i]);
        let f = ((t - k[i - 1]) / (k[i] - k[i - 1]).max(1e-6)).clamp(0.0, 1.0);
        match self.path {
            Path::Rotation => Quat::from_array(a).slerp(Quat::from_array(b), f).to_array(),
            _ => std::array::from_fn(|c| a[c] + (b[c] - a[c]) * f),
        }
    }
}

fn rig(stem: &str) -> Option<&'static Rig> {
    static PARSED: OnceLock<Vec<Option<Rig>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        RIGS.iter()
            .map(|(name, bytes)| match parse_rig(bytes) {
                Ok(r) => Some(r),
                Err(e) => {
                    log::warn!(target: "render", "rigged scene model {name}: does not load: {e}");
                    None
                }
            })
            .collect()
    });
    let i = RIGS.iter().position(|(n, _)| n.eq_ignore_ascii_case(stem))?;
    parsed.get(i)?.as_ref()
}

/// How many part meshes rig `stem` has (0: unknown or not loading). The scene appends that many meshes per replaced
/// mesh, the session poses as many.
pub fn rig_part_count(stem: &str) -> usize {
    rig(stem).map_or(0, |r| r.parts.len())
}

/// Per part of rig `stem` (`rig_part_count` order): its triangles, coloured as `tris` colours a model.
pub fn rig_parts(stem: &str, object_scale: [f32; 3]) -> Vec<Vec<Vertex>> {
    rig(stem).map_or_else(Vec::new, |r| r.parts.iter().map(|(_, c)| vertices(c, object_scale)).collect())
}

/// Per part of rig `stem`: its model matrix in the rig's frame (parent chain times node transform), each clip of `clips`
/// (name, share of its length 0..1, clamped) applied over the node TRS in order; a clip the rig lacks is skipped.
pub fn part_matrices(stem: &str, clips: &[(&str, f32)]) -> Vec<Mat4> {
    let Some(r) = rig(stem) else { return Vec::new() };
    let mut trs: Vec<(Vec3, Quat, Vec3)> = r.nodes.iter().map(|n| n.rest).collect();
    for &(name, at) in clips {
        let Some(clip) = r.clips.iter().find(|c| c.name.eq_ignore_ascii_case(name)) else { continue };
        let t = at.clamp(0.0, 1.0) * clip.len;
        for ch in &clip.channels {
            let v = ch.sample(t);
            let n = &mut trs[ch.node];
            match ch.path {
                Path::Translation => n.0 = Vec3::new(v[0], v[1], v[2]),
                Path::Rotation => n.1 = Quat::from_array(v).normalize(),
                Path::Scale => n.2 = Vec3::new(v[0], v[1], v[2]),
            }
        }
    }
    let local = |i: usize| Mat4::from_scale_rotation_translation(trs[i].2, trs[i].1, trs[i].0);
    r.parts
        .iter()
        .map(|&(node, _)| {
            let mut m = local(node);
            let mut at = r.nodes[node].parent;
            // (a glTF tree: the chain ends; the guard only stops a malformed file's loop)
            for _ in 0..r.nodes.len() {
                let Some(p) = at else { break };
                m = local(p) * m;
                at = r.nodes[p].parent;
            }
            m
        })
        .collect()
}

/// The flight driver's sample step: the clips follow their targets on this fixed grid of the clock (seconds).
const FLIGHT_STEP: f32 = 1.0 / 30.0;

/// REMASTER (#757 phase 2) the shares of a flying rig's clips ("Tilt": 0 nacelles up .. 1 level; "Gear": 0 down .. 1
/// stowed) at clock `now` (seconds), from its motion: `at(t)` = its position at clock `t` (game axes, None: no motion,
/// so parked), `floor` = its pad's y. Targets: Tilt by horizontal speed (`VTOL_HOVER_SPEED` .. `VTOL_CRUISE_SPEED`,
/// smoothstep), Gear stowed unless low and slow (`VTOL_GEAR_HEIGHT`, `VTOL_GEAR_SPEED`); each share moves towards its
/// target at its rate. No state: the follow is rerun over the last stretch of the motion (long enough for a full
/// swing) on a grid fixed to the clock, so a rewind, a seek or a headless shot shows what live play would.
pub fn flight_clips(at: impl Fn(f32) -> Option<Vec3>, floor: f32, now: f32) -> [(&'static str, f32); 2] {
    let parked = [("Tilt", 0.0), ("Gear", 0.0)];
    let (tilt_rate, gear_rate) = (VTOL_TILT_RATE.get().max(0.01), VTOL_GEAR_RATE.get().max(0.01));
    let target = |p: Vec3, prev: Vec3, dt: f32| {
        let speed = (p - prev).with_y(0.0).length() / dt.max(1e-4);
        let (lo, hi) = (VTOL_HOVER_SPEED.get(), VTOL_CRUISE_SPEED.get().max(VTOL_HOVER_SPEED.get() + 0.01));
        let x = ((speed - lo) / (hi - lo)).clamp(0.0, 1.0);
        let down = p.y - floor < VTOL_GEAR_HEIGHT.get() && speed < VTOL_GEAR_SPEED.get();
        (x * x * (3.0 - 2.0 * x), if down { 0.0 } else { 1.0 })
    };
    let toward = |v: f32, to: f32, by: f32| v + (to - v).clamp(-by, by);
    // 1.5 full swings of the slower clip: any start state has caught up by then
    let steps = (1.5 / tilt_rate.min(gear_rate) / FLIGHT_STEP).ceil() as i64;
    let last = (now / FLIGHT_STEP).floor() as i64;
    let grid = |k: i64| k as f32 * FLIGHT_STEP;
    let Some(mut prev) = at(grid(last - steps - 1)) else { return parked };
    let Some(mut p) = at(grid(last - steps)) else { return parked };
    let (mut tilt, mut gear) = target(p, prev, FLIGHT_STEP);
    for k in last - steps + 1..=last {
        prev = p;
        let Some(q) = at(grid(k)) else { return parked };
        p = q;
        let (tt, gt) = target(p, prev, FLIGHT_STEP);
        (tilt, gear) = (toward(tilt, tt, tilt_rate * FLIGHT_STEP), toward(gear, gt, gear_rate * FLIGHT_STEP));
    }
    let dt = now - grid(last);
    if dt > 1e-5 {
        // (the speed over a whole step: a short one would read float noise of the ~1 km coordinates)
        let (Some(q), Some(back)) = (at(now), at(now - FLIGHT_STEP)) else { return parked };
        let (tt, gt) = target(q, back, FLIGHT_STEP);
        (tilt, gear) = (toward(tilt, tt, tilt_rate * dt), toward(gear, gt, gear_rate * dt));
    }
    [("Tilt", tilt), ("Gear", gear)]
}

/// A craft is off the pad when it is this high over its motion's lowest key (m) [design choice].
const LIFT_OFF: f32 = 0.2;
/// The thrust's look-around grid (s), fixed to the clock like `FLIGHT_STEP`.
const SPOOL_STEP: f32 = 0.1;
/// How far back the climb rate is read (s: smooths the keys' float noise).
const CLIMB_SPAN: f32 = 0.25;

/// REMASTER (#757 phase 3) a flying rig's jet thrust at clock `now` as a share of `VTOL_FLAME_LENGTH` (motion `at`,
/// pad `floor` and `tilt` = the Tilt share as `flight_clips`): `VTOL_FLAME_IDLE` on the pad; it spools up over
/// `VTOL_SPOOL_UP` before lift-off and back down over `VTOL_SPOOL_DOWN` after touch-down; in the air full with the
/// nacelles up or while climbing (`VTOL_CLIMB_FULL`), `VTOL_FLAME_CRUISE` with them level. No state: it reads the
/// motion around `now` on a grid fixed to the clock.
pub fn jet_thrust(at: impl Fn(f32) -> Option<Vec3>, floor: f32, now: f32, tilt: f32) -> f32 {
    let idle = VTOL_FLAME_IDLE.get().clamp(0.0, 1.0);
    let Some(p) = at(now) else { return idle };
    let (up, down) = (VTOL_SPOOL_UP.get().max(0.01), VTOL_SPOOL_DOWN.get().max(0.01));
    let airborne = |t: f32| at(t).is_some_and(|q| q.y - floor > LIFT_OFF);
    let mut spool = if airborne(now) { 1.0f32 } else { 0.0 };
    let (first, last) = (((now - down) / SPOOL_STEP).floor() as i64, ((now + up) / SPOOL_STEP).ceil() as i64);
    for k in first..=last {
        let t = k as f32 * SPOOL_STEP;
        if spool < 1.0 && airborne(t) {
            let o = t - now;
            spool = spool.max(if o >= 0.0 { 1.0 - o / up } else { 1.0 + o / down }.clamp(0.0, 1.0));
        }
    }
    let spool = spool * spool * (3.0 - 2.0 * spool);
    let climb = at(now - CLIMB_SPAN).map_or(0.0, |b| (p.y - b.y) / CLIMB_SPAN);
    let climb = (climb / VTOL_CLIMB_FULL.get().max(0.01)).clamp(0.0, 1.0);
    let cruise = VTOL_FLAME_CRUISE.get().clamp(0.0, 1.0);
    let flying = cruise + (1.0 - cruise) * (1.0 - tilt.clamp(0.0, 1.0)).max(climb);
    idle + (flying - idle) * spool
}

/// REMASTER (#757 phase 3) one nozzle's jet this frame, in the frame of the matrices `jets` got (view space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jet {
    pub nozzle: Vec3,
    /// the exhaust direction (unit)
    pub axis: Vec3,
    /// the plume's length (m; 0 = the glow alone) and width
    pub len: f32,
    pub width: f32,
    /// the thrust share 0..1 (`jet_thrust`): the plume's brightness
    pub thrust: f32,
    /// the flicker's phase (cycles of `VTOL_FLAME_FLICKER`, wrapped; the shader ripples by it)
    pub phase: f32,
}

/// REMASTER (#757 phase 3) the jets of rig `stem` whose parts are posed by `parts` (`part_matrices` order, times the
/// host's model): one per nacelle nozzle, its plume `thrust` x `VTOL_FLAME_LENGTH` with a flicker from `clock`
/// (`seed` sets this craft apart), stopped where it meets the pad's plane `ground_y`.
pub fn jets(stem: &str, parts: &[Mat4], thrust: f32, ground_y: f32, clock: f32, seed: f32) -> Vec<Jet> {
    let Some(r) = rig(stem) else { return Vec::new() };
    let rate = VTOL_FLAME_FLICKER.get().max(0.0);
    r.nozzles
        .iter()
        .enumerate()
        .filter_map(|(k, &(part, at))| {
            let m = parts.get(part)?;
            let nozzle = m.transform_point3(at);
            let axis = m.transform_vector3(Vec3::Z).try_normalize()?;
            // (wrapped: the shader's ripples keep their precision over a long race)
            let phase = (clock * rate + seed + k as f32 * 0.37).rem_euclid(1000.0);
            let tau = std::f32::consts::TAU;
            let wobble = 0.6 * (phase * tau).sin() + 0.4 * (phase * 2.7 * tau + 1.3).sin();
            let mut len = thrust * VTOL_FLAME_LENGTH.get().max(0.0) * (1.0 + VTOL_FLAME_JITTER.get() * wobble);
            if axis.y < -1e-3 {
                len = len.min(((nozzle.y - ground_y) / -axis.y).max(0.0));
            }
            Some(Jet { nozzle, axis, len: len.max(0.0), width: VTOL_FLAME_WIDTH.get().max(0.0), thrust, phase })
        })
        .collect()
}

/// The lowest y of rig `stem` parked (no clips: gear down), in the rig's frame: the pad under its host (-1.4 for the
/// VTOL; 0 for an unknown rig).
pub fn rig_floor(stem: &str) -> f32 {
    static FLOORS: OnceLock<Vec<f32>> = OnceLock::new();
    let floors = FLOORS.get_or_init(|| {
        RIGS.iter()
            .map(|&(name, _)| {
                let Some(r) = rig(name) else { return 0.0 };
                part_matrices(name, &[]).iter().zip(&r.parts).flat_map(|(m, (_, c))| c.iter().map(|c| m.transform_point3(Vec3::from(c.pos)).y)).fold(f32::MAX, f32::min)
            })
            .collect()
    });
    RIGS.iter().position(|(n, _)| n.eq_ignore_ascii_case(stem)).and_then(|i| floors.get(i).copied()).unwrap_or(0.0)
}

fn vertices(corners: &[Corner], object_scale: [f32; 3]) -> Vec<Vertex> {
    corners
        .iter()
        .map(|c| Vertex { pos: c.pos, uv: [0.0; 2], color: rgba_obj(c.colour, object_scale), layer: -1.0, normal: c.normal, env: if c.gloss { PROP_ENV } else { 0.0 } })
        .collect()
}

/// Linear 0..1 to the renderer's gamma bytes (it shades in gamma space, docs/rendering.md).
fn gamma_byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
}

fn parse(bytes: &[u8]) -> Result<Vec<Corner>, String> {
    let (doc, buffers, _) = gltf::import_slice(bytes).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for node in doc.nodes() {
        let Some(mesh) = node.mesh() else { continue };
        out.extend(mesh_corners(&mesh, &buffers));
    }
    if out.is_empty() || !out.len().is_multiple_of(3) {
        return Err("no triangles".into());
    }
    Ok(out)
}

fn parse_rig(bytes: &[u8]) -> Result<Rig, String> {
    let (doc, buffers, _) = gltf::import_slice(bytes).map_err(|e| e.to_string())?;
    let mut nodes: Vec<RigNode> = doc
        .nodes()
        .map(|n| {
            let (t, r, s) = n.transform().decomposed();
            RigNode { parent: None, rest: (Vec3::from(t), Quat::from_array(r), Vec3::from(s)), part: None }
        })
        .collect();
    for n in doc.nodes() {
        for c in n.children() {
            nodes[c.index()].parent = Some(n.index());
        }
    }
    let mut parts = Vec::new();
    let mut nozzles = Vec::new();
    for n in doc.nodes() {
        let Some(mesh) = n.mesh() else { continue };
        let corners = mesh_corners(&mesh, &buffers);
        if corners.is_empty() || !corners.len().is_multiple_of(3) {
            return Err(format!("part {:?}: no triangles", n.name()));
        }
        if n.name().is_some_and(|x| x.starts_with("nacelle")) {
            nozzles.push((parts.len(), nacelle_nozzle(&corners)));
        }
        nodes[n.index()].part = Some(parts.len());
        parts.push((n.index(), corners));
    }
    if parts.is_empty() {
        return Err("no parts".into());
    }
    let clips = doc.animations().map(|a| parse_clip(&a, &buffers)).collect::<Result<_, _>>()?;
    Ok(Rig { nodes, parts, clips, nozzles })
}

/// REMASTER (#757 phase 3) a nacelle's nozzle in its part frame: its exhaust is its +z end (Tilt 0 points it down), the
/// centre of the corners within `NOZZLE_CAP` of that end (the VTOL's slot: 1.05 x 0.52 m on the node axis) [design
/// choice: read from the mesh, the source has no nozzle node].
fn nacelle_nozzle(corners: &[Corner]) -> Vec3 {
    let end = corners.iter().map(|c| c.pos[2]).fold(f32::MIN, f32::max);
    let (lo, hi) = corners.iter().filter(|c| c.pos[2] > end - NOZZLE_CAP).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), c| (lo.min(Vec3::from(c.pos)), hi.max(Vec3::from(c.pos))));
    ((lo + hi) * 0.5).with_z(end)
}

/// How deep the nozzle's rim reaches into the nacelle's end (m) [design choice].
const NOZZLE_CAP: f32 = 0.15;

fn parse_clip(a: &gltf::Animation, buffers: &[gltf::buffer::Data]) -> Result<Clip, String> {
    use gltf::animation::{Interpolation, Property, util::ReadOutputs};
    let name = a.name().unwrap_or_default().to_string();
    let mut channels = Vec::new();
    for ch in a.channels() {
        let path = match ch.target().property() {
            Property::Translation => Path::Translation,
            Property::Rotation => Path::Rotation,
            Property::Scale => Path::Scale,
            Property::MorphTargetWeights => continue,
        };
        let step = match ch.sampler().interpolation() {
            Interpolation::Linear => false,
            Interpolation::Step => true,
            Interpolation::CubicSpline => return Err(format!("clip {name:?}: CUBICSPLINE keys (export sampled, LINEAR)")),
        };
        let reader = ch.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
        let times: Vec<f32> = reader.read_inputs().ok_or_else(|| format!("clip {name:?}: no key times"))?.collect();
        let values: Vec<[f32; 4]> = match reader.read_outputs() {
            Some(ReadOutputs::Translations(v)) | Some(ReadOutputs::Scales(v)) => v.map(|[x, y, z]| [x, y, z, 0.0]).collect(),
            Some(ReadOutputs::Rotations(v)) => v.into_f32().collect(),
            _ => return Err(format!("clip {name:?}: no key values")),
        };
        if times.is_empty() || times.len() != values.len() || times.windows(2).any(|w| w[1] < w[0]) {
            return Err(format!("clip {name:?}: {} key times for {} values", times.len(), values.len()));
        }
        channels.push(Channel { node: ch.target().node().index(), path, step, times, values });
    }
    let len = channels.iter().filter_map(|c| c.times.last().copied()).fold(0.0, f32::max);
    Ok(Clip { name, len, channels })
}

/// The triangle corners of `mesh` in its node's frame.
fn mesh_corners(mesh: &gltf::Mesh, buffers: &[gltf::buffer::Data]) -> Vec<Corner> {
    let mut out = Vec::new();
    for prim in mesh.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
        let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
        let Some(pos) = reader.read_positions() else { continue };
        let pos: Vec<[f32; 3]> = pos.collect();
        let normals: Vec<[f32; 3]> = reader.read_normals().map_or_else(|| vec![[0.0, 1.0, 0.0]; pos.len()], |n| n.collect());
        let index: Vec<u32> = reader.read_indices().map_or_else(|| (0..pos.len() as u32).collect(), |i| i.into_u32().collect());
        let pbr = prim.material().pbr_metallic_roughness();
        let [r, g, b, _] = pbr.base_color_factor();
        let colour = [gamma_byte(r), gamma_byte(g), gamma_byte(b), 255];
        let gloss = pbr.roughness_factor() < GLOSS_ROUGHNESS;
        for &i in &index {
            let i = i as usize;
            if let (Some(&p), Some(&n)) = (pos.get(i), normals.get(i)) {
                out.push(Corner { pos: p, normal: n, colour, gloss });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both cars parse: whole triangles, 4 m wide, standing on y 0, the cab's nose the longer (-x) overhang.
    #[test]
    fn train_cars_load() {
        for (stem, _) in MODELS {
            let t = tris(stem, [1.0; 3]).unwrap_or_else(|| panic!("{stem} loads"));
            assert!(t.len() > 3000 && t.len().is_multiple_of(3), "{stem}: {} corners", t.len());
            let (lo, hi) = t.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| (std::array::from_fn(|k| lo[k].min(v.pos[k])), std::array::from_fn(|k| hi[k].max(v.pos[k]))));
            assert!(lo[1].abs() < 1e-3 && (hi[2] - lo[2] - 4.06).abs() < 0.05, "{stem}: {lo:?} {hi:?}");
            assert!(t.iter().any(|v| v.env == PROP_ENV), "{stem}: clear-coated paint");
        }
        let cab = tris("hs_front", [1.0; 3]).unwrap();
        let (lo, hi) = cab.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v.pos[0]), hi.max(v.pos[0])));
        assert!(-lo > hi, "the nose is at -x");
        assert!(tris("nothing", [1.0; 3]).is_none());
    }

    /// The VTOL (#757): every part whole, posed at cruise (nacelles level, gear down = the source's own pose) it is
    /// 12.1 m long (nose at -z), 10.8 m wide, its wheels on the original hovercraft's floor (y -1.4); every replaced mesh
    /// of `REPLACED` names a rig that loads.
    #[test]
    fn vtol_loads() {
        let parts = rig_parts("vtol", [1.0; 3]);
        assert_eq!(parts.len(), rig_part_count("vtol"));
        assert!(parts.len() >= 8, "{} parts", parts.len());
        let ms = part_matrices("vtol", &[("Tilt", 1.0), ("Gear", 0.0)]);
        assert_eq!(ms.len(), parts.len());
        let (lo, hi) = bounds(&parts, &ms, |_| true);
        assert!((lo.y + 1.4).abs() < 0.01 && (lo.z + 4.42).abs() < 0.01, "{lo} {hi}");
        assert!((hi.z - lo.z - 12.1).abs() < 0.1 && (hi.x - lo.x - 10.8).abs() < 0.1 && (lo.x + hi.x).abs() < 0.01, "{lo} {hi}");
        for &(_, _, stem) in motor_sim::props::REPLACED {
            assert!(rig_part_count(stem) > 0, "{stem}");
        }
    }

    /// World bounds of the parts `keep` picks (by part index), posed by `ms`.
    fn bounds(parts: &[Vec<Vertex>], ms: &[Mat4], keep: impl Fn(usize) -> bool) -> (Vec3, Vec3) {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (k, (p, m)) in parts.iter().zip(ms).enumerate().filter(|(k, _)| keep(*k)) {
            assert!(!p.is_empty() && p.len().is_multiple_of(3), "part {k}");
            for v in p {
                let w = m.transform_point3(Vec3::from(v.pos));
                (lo, hi) = (lo.min(w), hi.max(w));
            }
        }
        (lo, hi)
    }

    /// The part indices of the VTOL's nodes named `names`.
    fn vtol_parts(names: &[&str]) -> Vec<usize> {
        let doc = gltf::Gltf::from_slice(RIGS[0].1).unwrap();
        let mut out = Vec::new();
        for (k, n) in doc.nodes().filter(|n| n.mesh().is_some()).enumerate() {
            if names.contains(&n.name().unwrap_or_default()) {
                out.push(k);
            }
        }
        assert_eq!(out.len(), names.len(), "{names:?}");
        out
    }

    /// #757 phase 2 clips: Tilt 0 points the nacelles' front ends up, 1 levels them, halfway is in between; Gear 0 has
    /// the wheels on the floor, 1 folds every gear part above the belly's lowest point; no clips = the first frame
    /// (parked); a clip the rig lacks changes nothing; the shares clamp.
    #[test]
    fn vtol_clips_pose_the_parts() {
        let parts = rig_parts("vtol", [1.0; 3]);
        let nacelles = vtol_parts(&["nacelle_l", "nacelle_r"]);
        let gear = vtol_parts(&["gear_l", "gear_r", "gear_tail", "door_l", "door_r"]);
        let body = vtol_parts(&["body"]);
        let front = |ms: &[Mat4], k: usize| ms[k].transform_vector3(-Vec3::Z).normalize();
        let pitch = |ms: &[Mat4], k: usize| front(ms, k).y.asin().to_degrees();
        let up = part_matrices("vtol", &[("Tilt", 0.0)]);
        let level = part_matrices("vtol", &[("Tilt", 1.0)]);
        let half = part_matrices("vtol", &[("Tilt", 0.5)]);
        for &k in &nacelles {
            assert!(pitch(&up, k) > 89.0, "up: {}", pitch(&up, k));
            assert!(pitch(&level, k).abs() < 0.5, "level: {}", pitch(&level, k));
            assert!((30.0..65.0).contains(&pitch(&half, k)), "half: {}", pitch(&half, k));
            // the nacelle turns about its own centre: it stays at the wing tip
            assert!((up[k].w_axis - level[k].w_axis).length() < 1e-3);
        }
        let same = |a: &[Mat4], b: &[Mat4]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.abs_diff_eq(*y, 1e-5));
        assert!(same(&part_matrices("vtol", &[]), &part_matrices("vtol", &[("Tilt", 0.0), ("Gear", 0.0)])), "first frame = parked");
        assert_eq!(part_matrices("vtol", &[("Nothing", 0.7)]), part_matrices("vtol", &[]));
        assert_eq!(part_matrices("vtol", &[("Tilt", 3.0)]), level);
        let down = part_matrices("vtol", &[("Gear", 0.0)]);
        let stowed = part_matrices("vtol", &[("Gear", 1.0)]);
        let floor = bounds(&parts, &down, |k| body.contains(&k)).0.y;
        assert!((bounds(&parts, &down, |k| gear.contains(&k)).0.y + 1.4).abs() < 0.01, "wheels down on the floor");
        let tucked = bounds(&parts, &stowed, |k| gear.contains(&k)).0.y;
        assert!(tucked > floor, "stowed gear {tucked} inside the belly (lowest {floor})");
    }

    /// The flight driver (#757 phase 2): parked on the pad = nacelles up, gear down; cruising high = level and stowed;
    /// fast but low (the mid-loop skim) keeps the gear up; just after the motion starts the clips are mid-way; no motion
    /// = parked; the grid makes it the same whatever the frame rate asks.
    #[test]
    fn flight_clips_follow_the_flight() {
        let floor = -28.6;
        let pad = Vec3::new(-595.7, floor, -888.2);
        let get = |c: [(&str, f32); 2]| (c[0].1, c[1].1);
        assert_eq!(get(flight_clips(|_| Some(pad), floor, 50.0)), (0.0, 0.0));
        let cruise = |t: f32| Some(pad + Vec3::new(30.0 * t, 15.0, 0.0));
        assert_eq!(get(flight_clips(cruise, floor, 50.0)), (1.0, 1.0));
        let skim = |t: f32| Some(pad + Vec3::new(0.0, 2.0, 40.0 * t));
        assert_eq!(get(flight_clips(skim, floor, 50.0)).1, 1.0);
        // moving off at 30 m/s, 15 m up, from t = 10: 0.6 s later both clips are on their way
        let go = |t: f32| Some(pad + Vec3::new(30.0 * (t - 10.0).max(0.0), 15.0 * ((t - 10.0) * 100.0).clamp(0.0, 1.0), 0.0));
        let (tilt, gear) = get(flight_clips(go, floor, 10.6));
        assert!((tilt - 0.6 * VTOL_TILT_RATE.get()).abs() < 0.03 && (gear - 0.6 * VTOL_GEAR_RATE.get()).abs() < 0.03, "{tilt} {gear}");
        assert_eq!(get(flight_clips(|_| None, floor, 10.6)), (0.0, 0.0));
        let a = get(flight_clips(go, floor, 10.6));
        let b = get(flight_clips(go, floor, 10.6 + 1e-6));
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3);
    }

    /// #757 phase 3: one nozzle per nacelle at its exhaust end, on the wing tips; parked (nacelles up) the jets point
    /// straight down from under the nacelle and stop at the pad; level (Tilt 1) they point aft (+z, the nose is -z);
    /// no thrust = no plume.
    #[test]
    fn vtol_jets_point_from_the_nozzles() {
        assert_eq!(rig("vtol").unwrap().nozzles.len(), 2);
        assert!((rig_floor("vtol") + 1.4).abs() < 0.01, "{}", rig_floor("vtol"));
        let parked = part_matrices("vtol", &[]);
        let js = jets("vtol", &parked, 1.0, rig_floor("vtol"), 3.0, 0.0);
        assert_eq!(js.len(), 2);
        for j in &js {
            assert!(j.axis.y < -0.99 && (3.5..4.5).contains(&j.nozzle.x.abs()), "{j:?}");
            assert!(j.nozzle.y < 0.0 && j.nozzle.y > rig_floor("vtol"), "{j:?}");
            // the plume stops at the pad
            assert!((j.nozzle.y - j.len - rig_floor("vtol")).abs() < 1e-3, "{j:?}");
        }
        assert!(js[0].nozzle.x * js[1].nozzle.x < 0.0, "one per side");
        let high = jets("vtol", &parked, 1.0, -100.0, 3.0, 0.0);
        let want = VTOL_FLAME_LENGTH.get();
        assert!(high.iter().all(|j| (j.len - want).abs() <= want * VTOL_FLAME_JITTER.get() + 1e-4), "{high:?}");
        for j in jets("vtol", &part_matrices("vtol", &[("Tilt", 1.0)]), 0.5, -100.0, 3.0, 0.0) {
            assert!(j.axis.z > 0.99, "{j:?}");
        }
        assert!(jets("vtol", &parked, 0.0, -100.0, 3.0, 0.0).iter().all(|j| j.len == 0.0));
        assert!(jets("nothing", &parked, 1.0, 0.0, 3.0, 0.0).is_empty());
    }

    /// #757 phase 3 thrust: idle on the pad long before lift-off; spooling up just before it; up by the climb rate;
    /// full hovering or landing with the nacelles up; the cruise share level and not climbing; back to idle a while after touch-down;
    /// idle without a motion.
    #[test]
    fn jet_thrust_follows_the_flight() {
        let floor = -28.6;
        let pad = Vec3::new(-595.7, floor, -888.2);
        let idle = VTOL_FLAME_IDLE.get();
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // parked until t = 10, climbs 2 m/s to 20 m by t = 20, cruises, lands at t = 60
        let flight = |t: f32| {
            let y = if t < 10.0 { 0.0 } else if t < 20.0 { 2.0 * (t - 10.0) } else if t < 50.0 { 20.0 } else if t < 60.0 { 2.0 * (60.0 - t) } else { 0.0 };
            Some(pad + Vec3::new(0.0, y, 0.0))
        };
        assert!(close(jet_thrust(flight, floor, 5.0, 0.0), idle));
        let spooling = jet_thrust(flight, floor, 10.0 - VTOL_SPOOL_UP.get() * 0.5, 0.0);
        assert!(spooling > idle + 0.1 && spooling < 0.95, "{spooling}");
        let climbing = VTOL_FLAME_CRUISE.get() + (1.0 - VTOL_FLAME_CRUISE.get()) * (2.0 / VTOL_CLIMB_FULL.get()).min(1.0);
        assert!(close(jet_thrust(flight, floor, 15.0, 1.0), climbing), "climbing 2 m/s with level nacelles: {}", jet_thrust(flight, floor, 15.0, 1.0));
        assert!(close(jet_thrust(flight, floor, 30.0, 0.0), 1.0), "hover, nacelles up");
        assert!(close(jet_thrust(flight, floor, 30.0, 1.0), VTOL_FLAME_CRUISE.get()), "cruise");
        assert!(close(jet_thrust(flight, floor, 55.0, 0.0), 1.0), "landing");
        assert!(close(jet_thrust(flight, floor, 60.0 + VTOL_SPOOL_DOWN.get() + 0.2, 0.0), idle), "after touch-down");
        assert!(close(jet_thrust(|_| None, floor, 30.0, 0.0), idle));
    }
}
