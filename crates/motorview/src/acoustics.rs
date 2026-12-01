//! REMASTER Acoustics (#752 phase 2): the space around the listener, measured with rays through the drawn world, as a
//! reverb `Env` for `motor_audio`'s send/return bus (re-notes/07-audio.md "Acoustics").
//!
//! A fixed set of `DIRS` directions (a Fibonacci sphere) is cast round-robin from the ear, `RAYS_PER_FRAME` a frame;
//! each slot keeps its last distance. Every frame the 64 slots give [design choice, the industry's parametric reverb
//! driven by geometry probes; a full acoustic simulation is out of scope]:
//! - the **enclosure**: the share of the upper half's rays (up and level) that hit something;
//! - the **mean free path** `l`: the mean distance of the rays that hit (a miss does not count, [design choice, #752
//!   phase 2: counting a miss as `MAX_DIST` gives a half-open street an RT60 over 3 s]; the openness comes in through
//!   `α_eff` instead);
//! - the **RT60** from Sabine with `V/S = l/4`: `0.161·l/(4·α_eff)` ≈ `0.04·l/α_eff`, `α_eff = 1 − enc·(1 − WALL_ABSORB)`;
//! - the **pre-delay** of the late tail: one mean free path there and back, `2l/c`;
//! - the **early taps**: per 45° sector round the ear the nearest wall seen by a level ray, there and back at `2d/c`,
//!   louder the nearer it is, on its own side;
//! - the **late tail's level**: none in the open, all of it fully enclosed (`ENCLOSURE_FROM`).
//!
//! The values ease over `ACOUSTIC_EASE`; a camera cut (or a jump) casts every slot afresh and snaps. Positions and
//! directions are view space (`Scene::tris`, game z negated), as `probes::BakeWorld`.
//!
//! All rays, the probe's and the occlusion's, stop only at faces turned towards the ear (`BakeWorld::cast_front`), as
//! the world is drawn: a trackside camera can sit inside a one-sided object it does not see, which two-sided rays hear
//! as a closed box [O: track 2, a TV camera about 43 s into the demo; #753].
//!
//! **Occlusion** (#752 phase 3, `occlude`): per other car, rays from the ear to the car, to a point either side of it
//! and above it (`blocked`); the share the world stops, eased over `OCC_EASE`, turns the car's direct sound down and
//! dull (`muffle`). Its reverb send keeps its level [design choice: the reflections get round the wall].
//! APPROX: World Editor fills (trees, props) are not in the bake's BVH, so they reflect and hide nothing; cars hide
//! nothing either, and a see-through face (a fence's texture) blocks like a solid one.

use glam::{Quat, Vec3};
use motor_audio::reverb::{Env, TAPS};

motor_tune::tunable! {
    /// Acoustics (#752): rays cast from the ear per frame, round-robin over the 64 directions (16 = the whole sphere
    /// every 4 frames). More is fresher and costs more CPU.
    /// range: 1..64
    /// area: Audio/Acoustics
    pub RAYS_PER_FRAME: usize = 16;
    /// Acoustics: how far a ray looks for a wall; anything further is open air.
    /// range: 10..85
    /// unit: m
    /// area: Audio/Acoustics
    pub MAX_DIST: f32 = 80.0;
    /// Acoustics: the share of the sound a wall soaks up per bounce (concrete, asphalt and the cars in it) [design
    /// choice]. Lower = longer tails in tunnels.
    /// range: 0.02..1
    /// area: Audio/Acoustics
    pub WALL_ABSORB: f32 = 0.15;
    /// Acoustics: the level of the reverb return (early taps and tail) against the dry sound [O: by ear, `reverb_kit.py`
    /// round 2, 2026-11-30: −4 ranked first on tracks 3, 7 and 8, the only level above the dry mix; −8 and −12 under it].
    /// range: -30..6
    /// unit: dB
    /// area: Audio/Acoustics
    pub WET_DB: f32 = -4.0;
    /// Acoustics: the gain of an early reflection from a wall at `TAP_REF` or nearer (farther ones fall as 1/d) [O: by
    /// ear, round 2: halved (0.2) did not win on any track, "too much" on NeoCity].
    /// range: 0..1
    /// area: Audio/Acoustics
    pub TAP_GAIN: f32 = 0.4;
    /// Acoustics: the wall distance up to which an early reflection has its full `TAP_GAIN`.
    /// range: 1..40
    /// unit: m
    /// area: Audio/Acoustics
    pub TAP_REF: f32 = 5.0;
    /// Acoustics: the enclosure from which the late tail starts to sound (0 = open .. 1 = a closed tube); at 1 it is
    /// full. Below it a street's walls give their early taps only.
    /// range: 0..0.95
    /// area: Audio/Acoustics
    pub ENCLOSURE_FROM: f32 = 0.4;
    /// Acoustics: the share of the reverb heard from the in-car camera (the cabin keeps most of the space out).
    /// range: 0..1
    /// area: Audio/Acoustics
    pub IN_CAR_WET: f32 = 0.5;
    /// Acoustics: how quickly the space follows the camera (the time constant of every value).
    /// range: 0.01..2
    /// unit: s
    /// area: Audio/Acoustics
    pub ACOUSTIC_EASE: f32 = 0.2;
    /// Acoustics: keep the original's tunnel echo loops (gasot / gasrt in the centreline's echo zones, 07-audio 7.2) on
    /// with the reverb (true), or let the reverb alone make the tunnel sound (false) [O: decided by ear, `reverb_kit.py`
    /// round 1, 2026-11-30: every variant without the loops ranked last on tracks 3, 7 and 8].
    /// area: Audio/Acoustics
    pub ECHO_LOOPS_WITH_REVERB: bool = true;
}
motor_tune::tunable! {
    /// Occlusion (#752): the level of another car's direct sound when the world hides it fully (all its rays blocked);
    /// partly hidden, that share of it (in dB). Its reverb is not turned down [design choice].
    /// range: -30..0
    /// unit: dB
    /// area: Audio/Acoustics
    pub OCC_DB: f32 = -9.0;
    /// Occlusion: the low-pass on a fully hidden car's sound; partly hidden, in between this and open (geometric)
    /// [design choice].
    /// range: 200..16000
    /// unit: Hz
    /// area: Audio/Acoustics
    pub OCC_LP_HZ: f32 = 1200.0;
    /// Occlusion: how quickly a car goes dull behind a wall and opens up again (the time constant).
    /// range: 0.01..1
    /// unit: s
    /// area: Audio/Acoustics
    pub OCC_EASE: f32 = 0.15;
    /// Occlusion: how far to the left and right of a car (across the line of sight) two of its rays aim. Wider = a car
    /// starts to open up earlier round a corner.
    /// range: 0..5
    /// unit: m
    /// area: Audio/Acoustics
    pub OCC_SIDE: f32 = 1.5;
    /// Occlusion: how far above a car one of its rays aims (a car just over a crest is not fully hidden).
    /// range: 0..5
    /// unit: m
    /// area: Audio/Acoustics
    pub OCC_UP: f32 = 1.5;
}

/// Directions on the sphere, cast round-robin.
pub const DIRS: usize = 64;
/// A ray at or above this height (its direction's y) counts towards the enclosure: the ground below the ear is no wall.
const LEVEL_Y: f32 = 0.0;
/// Rays from level up to this height (direction y) find the walls beside the ear (the early taps); steeper ones see
/// the roof, which counts for the tail.
const SIDE_Y: f32 = 0.5;
/// The ear moving further than this in one frame is a cut: every slot is cast afresh and the values snap.
const JUMP: f32 = 20.0;
/// The RT60 range the probe gives (seconds).
const RT60: (f32, f32) = (0.2, 3.5);
/// The longest pre-delay (seconds).
const PREDELAY_MAX: f32 = 0.1;
/// The speed of sound for the reflections' delays (m/s).
const SOUND: f32 = 343.0;

/// The low-pass cut-off an occlusion starts from: next to nothing is cut above it.
const OCC_OPEN_HZ: f32 = 16000.0;
/// An occlusion below this is none (an eased value never gets back to exactly 0).
const OCC_NONE: f32 = 1e-3;
/// An occlusion ray stops this far short of its target, so what the car touches does not hide it (m).
const OCC_SHORT: f32 = 0.5;

/// The share (0..1) of the rays from `ear` to a source at `src` that the world stops: to the source, `OCC_SIDE` to its
/// left and right across the line of sight, and `OCC_UP` above it (view space; `cast` as `Acoustics::step`'s).
pub fn blocked(cast: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>, ear: Vec3, src: Vec3) -> f32 {
    let side = (src - ear).cross(Vec3::Y).normalize_or(Vec3::X) * OCC_SIDE.get().max(0.0);
    let targets = [src, src - side, src + side, src + Vec3::Y * OCC_UP.get().max(0.0)];
    let hit = targets.iter().filter(|&&t| {
        let (d, len) = ((t - ear).normalize_or_zero(), t.distance(ear));
        len > OCC_SHORT && cast(ear, d, len - OCC_SHORT).is_some()
    });
    hit.count() as f32 / targets.len() as f32
}

/// What an occlusion `occ` (0 clear .. 1 hidden) does to a source's direct sound: its (volume factor, low-pass in Hz).
/// Clear is exactly (1, 0 = no low-pass).
pub fn muffle(occ: f32) -> (f32, f32) {
    if occ.is_nan() || occ < OCC_NONE {
        return (1.0, 0.0);
    }
    let o = occ.min(1.0);
    let low = OCC_LP_HZ.get().clamp(200.0, OCC_OPEN_HZ);
    (10f32.powf(OCC_DB.get().min(0.0) * o / 20.0), low * (OCC_OPEN_HZ / low).powf(1.0 - o))
}

/// One direction's last cast.
#[derive(Clone, Copy, Debug)]
struct Slot {
    /// the direction it was cast in (view space; the set turns a little every sweep)
    dir: Vec3,
    /// the distance it hit at (None: open air)
    t: Option<f32>,
}

/// The space the ear is in: what eases from frame to frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    /// the share of the level and upward rays that hit (0 open .. 1 enclosed), as measured this frame (not eased)
    pub enclosure: f32,
    /// the reverb's return level (linear)
    pub wet: f32,
    /// the late tail's level under `wet`
    pub late: f32,
    pub rt60: f32,
    pub predelay: f32,
    /// (delay s, left gain, right gain) per sector
    pub taps: [(f32, f32, f32); TAPS],
}

impl Space {
    fn ease(&mut self, to: &Space, k: f32) {
        let m = |a: &mut f32, b: f32| *a += (b - *a) * k;
        m(&mut self.wet, to.wet);
        m(&mut self.late, to.late);
        m(&mut self.rt60, to.rt60);
        m(&mut self.predelay, to.predelay);
        for (a, b) in self.taps.iter_mut().zip(to.taps) {
            // a sector that lost its wall fades and keeps its delay (no glide to a made-up one)
            if b.1 != 0.0 || b.2 != 0.0 {
                m(&mut a.0, b.0);
            }
            m(&mut a.1, b.1);
            m(&mut a.2, b.2);
        }
        self.enclosure = to.enclosure;
    }

    /// The reverb's `Env` for this space.
    pub fn env(&self) -> Env {
        Env { wet: self.wet, late: self.late, rt60: self.rt60, predelay: self.predelay, taps: self.taps, ..Env::default() }
    }
}

/// The acoustic probe of one listener (owned by `RaceAudio` for a race).
pub struct Acoustics {
    base: Vec<Vec3>,
    slots: Vec<Slot>,
    /// the next slot to cast
    next: usize,
    /// whole sweeps cast so far (turns the directions)
    sweep: u32,
    last_pos: Option<Vec3>,
    space: Option<Space>,
    /// the eased occlusion per source of `occlude` (None: not heard last frame)
    hidden: Vec<Option<f32>>,
}

impl Default for Acoustics {
    fn default() -> Self {
        Self::new()
    }
}

impl Acoustics {
    pub fn new() -> Acoustics {
        let base = crate::probes::sphere_dirs(DIRS);
        let slots = base.iter().map(|&dir| Slot { dir, t: None }).collect();
        Acoustics { base, slots, next: 0, sweep: 0, last_pos: None, space: None, hidden: Vec::new() }
    }

    /// The ear moved to `pos` by a cut: the camera changed (`cut`), jumped, or this is the first frame.
    fn is_cut(&self, pos: Vec3, cut: bool) -> bool {
        cut || self.last_pos.is_none_or(|p| p.distance(pos) > JUMP)
    }

    /// Occlusion of the `sources` (view space; None: not heard, its history is dropped) from the ear at `pos`: each
    /// eases towards `blocked` over `dt`, and takes it at once when it is newly heard or on a cut. Call it before the
    /// same frame's `step`, which remembers where the ear was.
    pub fn occlude(&mut self, cast: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>, pos: Vec3, sources: &[Option<Vec3>], cut: bool, dt: f32) {
        let snap = self.is_cut(pos, cut);
        let k = 1.0 - (-dt.max(0.0) / OCC_EASE.get().max(1e-3)).exp();
        self.hidden.resize(sources.len(), None);
        for (h, src) in self.hidden.iter_mut().zip(sources) {
            *h = src.map(|src| {
                let to = blocked(cast, pos, src);
                match *h {
                    Some(v) if !snap => v + (to - v) * k,
                    _ => to,
                }
            });
        }
    }

    /// The eased occlusion of each source of the last `occlude` (None: not heard).
    pub fn occlusion(&self) -> &[Option<f32>] {
        &self.hidden
    }

    /// The eased space of the last `step` (None before the first).
    pub fn space(&self) -> Option<&Space> {
        self.space.as_ref()
    }

    /// Cast slot `i` from `pos` with this sweep's turn.
    fn cast_slot(&mut self, i: usize, pos: Vec3, max: f32, cast: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>) {
        // the golden angle about the vertical per sweep: the level and upward shares stay, the gaps move
        let turn = Quat::from_rotation_y(self.sweep as f32 * std::f32::consts::PI * (3.0 - 5f32.sqrt()));
        let dir = turn * self.base[i];
        self.slots[i] = Slot { dir, t: cast(pos, dir, max) };
    }

    /// One frame: cast the next rays from `pos` (the ear, view space; `right` its right, level), work out the space and
    /// ease towards it over `dt`. `in_car`: the in-car camera (the cabin keeps much of it out). `cut`: the camera
    /// changed (a cine cut), so every ray is cast now and the values snap. `cast(o, d, max)` = the distance of the
    /// nearest wall along the unit `d`, if nearer than `max`.
    pub fn step(&mut self, cast: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>, pos: Vec3, right: Vec3, in_car: bool, cut: bool, dt: f32) -> Env {
        let max = MAX_DIST.get().clamp(1.0, 85.0);
        let snap = self.space.is_none() || self.is_cut(pos, cut);
        self.last_pos = Some(pos);
        let n = if snap { DIRS } else { RAYS_PER_FRAME.get().clamp(1, DIRS) };
        for _ in 0..n {
            let i = self.next;
            self.cast_slot(i, pos, max, cast);
            self.next = (i + 1) % DIRS;
            if self.next == 0 {
                self.sweep = self.sweep.wrapping_add(1);
            }
        }
        let to = self.measure(right, in_car);
        match &mut self.space {
            Some(s) if !snap => s.ease(&to, 1.0 - (-dt.max(0.0) / ACOUSTIC_EASE.get().max(1e-3)).exp()),
            s => *s = Some(to),
        }
        self.space.as_ref().map_or_else(Env::default, Space::env)
    }

    /// The space the slots describe now, heard facing `right` (unit, level).
    fn measure(&self, right: Vec3, in_car: bool) -> Space {
        let right = Vec3::new(right.x, 0.0, right.z).normalize_or(Vec3::X);
        let fwd = Vec3::Y.cross(right);
        let (mut level, mut level_hit, mut sum, mut hits) = (0usize, 0usize, 0.0f32, 0usize);
        let mut near = [None::<(f32, Vec3)>; TAPS];
        for s in &self.slots {
            if s.dir.y >= LEVEL_Y {
                level += 1;
                level_hit += s.t.is_some() as usize;
            }
            let Some(t) = s.t else { continue };
            (sum, hits) = (sum + t, hits + 1);
            if (LEVEL_Y..SIDE_Y).contains(&s.dir.y) {
                let az = s.dir.dot(fwd).atan2(s.dir.dot(right));
                let k = ((az / std::f32::consts::TAU + 1.0).fract() * TAPS as f32) as usize % TAPS;
                if near[k].is_none_or(|(d, _)| t < d) {
                    near[k] = Some((t, s.dir));
                }
            }
        }
        let enclosure = if level == 0 { 0.0 } else { level_hit as f32 / level as f32 };
        let l = if hits == 0 { 0.0 } else { sum / hits as f32 };
        let alpha = (1.0 - enclosure * (1.0 - WALL_ABSORB.get().clamp(0.01, 1.0))).max(0.01);
        let rt60 = (0.04 * l / alpha).clamp(RT60.0, RT60.1);
        let predelay = (2.0 * l / SOUND).clamp(0.0, PREDELAY_MAX);
        let (gain, reference) = (TAP_GAIN.get().max(0.0), TAP_REF.get().max(0.1));
        let taps = near.map(|n| match n {
            Some((d, dir)) => {
                let g = gain * (reference / d.max(0.1)).min(1.0);
                // equal-power split by the wall's side
                let p = dir.dot(right).clamp(-1.0, 1.0);
                ((2.0 * d / SOUND).min(motor_audio::reverb::MAX_DELAY_S), g * ((1.0 - p) * 0.5).sqrt(), g * ((1.0 + p) * 0.5).sqrt())
            }
            None => (0.0, 0.0, 0.0),
        });
        let from = ENCLOSURE_FROM.get().clamp(0.0, 0.95);
        let x = ((enclosure - from) / (1.0 - from)).clamp(0.0, 1.0);
        let late = x * x * (3.0 - 2.0 * x);
        let wet = 10f32.powf(WET_DB.get() / 20.0) * if in_car { IN_CAR_WET.get().clamp(0.0, 1.0) } else { 1.0 };
        Space { enclosure, wet, late, rt60, predelay, taps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probes::Bvh;

    /// Two triangles of the quad a, b, c, d (in order round its edge).
    fn quad(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> [[Vec3; 3]; 2] {
        [[a, b, c], [a, c, d]]
    }

    fn floor(half: f32) -> [[Vec3; 3]; 2] {
        quad(Vec3::new(-half, 0.0, -half), Vec3::new(half, 0.0, -half), Vec3::new(half, 0.0, half), Vec3::new(-half, 0.0, half))
    }

    /// A wall in the plane x = `x`, from y 0 to `h`, z ±`half`.
    fn wall(x: f32, h: f32, half: f32) -> [[Vec3; 3]; 2] {
        quad(Vec3::new(x, 0.0, -half), Vec3::new(x, h, -half), Vec3::new(x, h, half), Vec3::new(x, 0.0, half))
    }

    fn run(bvh: &Bvh, pos: Vec3, frames: usize) -> (Acoustics, Env) {
        let cast = |o: Vec3, d: Vec3, max: f32| bvh.cast(o, d, max).map(|h| h.t);
        let mut a = Acoustics::new();
        let mut env = Env::default();
        for _ in 0..frames {
            env = a.step(&cast, pos, Vec3::X, false, false, 1.0 / 60.0);
        }
        (a, env)
    }

    fn tunnel() -> Bvh {
        // 8 m wide, 6 m high, 200 m long, open at both ends
        let mut t: Vec<[Vec3; 3]> = Vec::new();
        t.extend(floor(100.0).map(|tri| tri.map(|p| Vec3::new(p.x.clamp(-4.0, 4.0), p.y, p.z))));
        t.extend(floor(100.0).map(|tri| tri.map(|p| Vec3::new(p.x.clamp(-4.0, 4.0), 6.0, p.z))));
        t.extend(wall(-4.0, 6.0, 100.0));
        t.extend(wall(4.0, 6.0, 100.0));
        Bvh::new(t)
    }

    #[test]
    fn a_tunnel_is_enclosed_and_rings() {
        let (a, env) = run(&tunnel(), Vec3::new(0.0, 2.0, 0.0), 120);
        let s = a.space().unwrap();
        assert!(s.enclosure > 0.9, "enclosure {}", s.enclosure);
        assert!(s.late > 0.8, "late {}", s.late);
        assert!(env.rt60 > 1.0 && env.rt60 <= RT60.1, "rt60 {}", env.rt60);
        assert!(env.wet > 0.0 && env.taps.iter().filter(|t| t.1 + t.2 > 0.0).count() >= 6);
    }

    #[test]
    fn the_open_road_has_no_tail() {
        let (a, env) = run(&Bvh::new(floor(500.0).to_vec()), Vec3::new(0.0, 2.0, 0.0), 120);
        let s = a.space().unwrap();
        assert!(s.enclosure < 0.1, "enclosure {}", s.enclosure);
        assert!(env.late < 1e-3, "late {}", env.late);
        assert!(env.taps.iter().all(|t| t.1 == 0.0 && t.2 == 0.0), "{:?}", env.taps);
    }

    #[test]
    fn street_walls_answer_on_their_own_side() {
        // walls 12 m apart, 10 m high, no roof: the ear in the middle, facing +z with +x to its right
        let mut t: Vec<[Vec3; 3]> = floor(200.0).to_vec();
        t.extend(wall(-6.0, 10.0, 200.0));
        t.extend(wall(6.0, 10.0, 200.0));
        let (a, env) = run(&Bvh::new(t), Vec3::new(0.0, 2.0, 0.0), 120);
        let want = 2.0 * 6.0 / SOUND;
        let near = |left: bool| {
            env.taps.iter().filter(|t| if left { t.1 > t.2 } else { t.2 > t.1 }).map(|t| t.0).fold(f32::MAX, f32::min)
        };
        for left in [true, false] {
            let d = near(left);
            assert!((d - want).abs() < 0.006, "left {left}: nearest tap {d} s, want about {want}");
        }
        // a deep street (walls as high as it is wide) has some tail, well under a tunnel's
        let s = a.space().unwrap();
        assert!(s.enclosure > 0.3 && s.enclosure < 0.75 && s.late < 0.5, "enclosure {} late {}", s.enclosure, s.late);
    }

    #[test]
    fn a_cut_snaps_out_of_the_tunnel() {
        let tunnel = tunnel();
        let open = Bvh::new(floor(500.0).to_vec());
        let mut a = Acoustics::new();
        let (tc, oc) = (|o: Vec3, d: Vec3, m: f32| tunnel.cast(o, d, m).map(|h| h.t), |o: Vec3, d: Vec3, m: f32| open.cast(o, d, m).map(|h| h.t));
        for _ in 0..60 {
            a.step(&tc, Vec3::new(0.0, 2.0, 0.0), Vec3::X, false, false, 1.0 / 60.0);
        }
        assert!(a.space().unwrap().late > 0.8);
        // a cut in place: every ray afresh, no easing from the tunnel's values
        let env = a.step(&oc, Vec3::new(0.0, 2.0, 0.0), Vec3::X, false, true, 1.0 / 60.0);
        assert!(env.late < 1e-3 && a.space().unwrap().enclosure < 0.1, "late {}", env.late);
        // and without a cut it eases: a frame later in the tunnel it is still mostly open
        let env = a.step(&tc, Vec3::new(0.0, 2.0, 0.0), Vec3::X, false, false, 1.0 / 60.0);
        assert!(env.late < 0.5, "late {}", env.late);
    }

    #[test]
    fn a_wall_hides_a_car_and_a_clear_line_does_not() {
        // a wall across x = 0, 4 m high: the ear on one side, 2 m up
        let bvh = Bvh::new(wall(0.0, 4.0, 50.0).to_vec());
        let cast = |o: Vec3, d: Vec3, m: f32| bvh.cast(o, d, m).map(|h| h.t);
        let ear = Vec3::new(-10.0, 2.0, 0.0);
        assert_eq!(blocked(&cast, ear, Vec3::new(10.0, 0.5, 0.0)), 1.0);
        assert_eq!(blocked(&cast, ear, Vec3::new(-2.0, 0.5, 20.0)), 0.0);
        // a car just short of the wall on the ear's side: the wall behind it hides nothing
        assert_eq!(blocked(&cast, ear, Vec3::new(-1.0, 0.5, 0.0)), 0.0);
        // a low wall that cuts the three low lines but not the one above: partly hidden
        let crest = Bvh::new(wall(0.0, 1.8, 50.0).to_vec());
        let cast = |o: Vec3, d: Vec3, m: f32| crest.cast(o, d, m).map(|h| h.t);
        assert_eq!(blocked(&cast, ear, Vec3::new(10.0, 1.0, 0.0)), 0.75);
        // a wall that ends half way across the line of sight leaves the side that is past it open
        let end = Bvh::new(quad(Vec3::new(0.0, 0.0, -50.0), Vec3::new(0.0, 9.0, -50.0), Vec3::new(0.0, 9.0, 0.2), Vec3::new(0.0, 0.0, 0.2)).to_vec());
        let cast = |o: Vec3, d: Vec3, m: f32| end.cast(o, d, m).map(|h| h.t);
        assert_eq!(blocked(&cast, ear, Vec3::new(10.0, 0.5, 0.0)), 0.75);
    }

    #[test]
    fn occlusion_eases_and_snaps_on_a_cut() {
        let bvh = Bvh::new(wall(0.0, 4.0, 5.0).to_vec());
        let cast = |o: Vec3, d: Vec3, m: f32| bvh.cast(o, d, m).map(|h| h.t);
        let ear = Vec3::new(-10.0, 2.0, 0.0);
        let (behind, clear) = (Some(Vec3::new(10.0, 0.5, 0.0)), Some(Vec3::new(10.0, 0.5, 40.0)));
        let dt = 1.0 / 60.0;
        let mut a = Acoustics::new();
        // newly heard: the value at once; unheard: none
        a.occlude(&cast, ear, &[behind, None], false, dt);
        a.step(&cast, ear, Vec3::X, false, false, dt);
        assert_eq!(a.occlusion(), [Some(1.0), None]);
        // it opens up smoothly: one time constant leaves about 1/e
        let frames = (OCC_EASE.get() / dt).round() as usize;
        for k in 0..frames {
            a.occlude(&cast, ear, &[clear, behind], false, dt);
            a.step(&cast, ear, Vec3::X, false, false, dt);
            let v = a.occlusion()[0].unwrap();
            assert!(k > 0 || (v > 0.85 && v < 0.95), "first frame {v}");
        }
        let v = a.occlusion()[0].unwrap();
        assert!((v - (-1.0f32).exp()).abs() < 0.03, "after one time constant {v}");
        assert_eq!(a.occlusion()[1], Some(1.0));
        // a cut takes the measured value at once, and a source heard again starts there too
        a.occlude(&cast, ear, &[clear, None], true, dt);
        assert_eq!(a.occlusion(), [Some(0.0), None]);
        a.occlude(&cast, ear, &[clear, behind], false, dt);
        assert_eq!(a.occlusion()[1], Some(1.0));
    }

    #[test]
    fn muffle_runs_from_nothing_to_dull_and_quiet() {
        assert_eq!(muffle(0.0), (1.0, 0.0));
        assert_eq!(muffle(OCC_NONE * 0.5), (1.0, 0.0));
        let (g, lp) = muffle(1.0);
        assert!((20.0 * g.log10() - OCC_DB.get()).abs() < 1e-4 && (lp - OCC_LP_HZ.get()).abs() < 0.5, "{g} {lp}");
        let (gh, lph) = muffle(0.5);
        assert!(gh < 1.0 && gh > g && lph > lp && lph < OCC_OPEN_HZ, "{gh} {lph}");
        // next to clear, next to open
        let (g0, lp0) = muffle(OCC_NONE * 2.0);
        assert!(g0 > 0.99 && lp0 > 15000.0);
    }

    #[test]
    fn the_cockpit_hears_less() {
        let bvh = tunnel();
        let cast = |o: Vec3, d: Vec3, m: f32| bvh.cast(o, d, m).map(|h| h.t);
        let (mut out, mut inside) = (Acoustics::new(), Acoustics::new());
        let a = out.step(&cast, Vec3::new(0.0, 2.0, 0.0), Vec3::X, false, false, 0.0);
        let b = inside.step(&cast, Vec3::new(0.0, 2.0, 0.0), Vec3::X, true, false, 0.0);
        assert!((b.wet - a.wet * IN_CAR_WET.get()).abs() < 1e-6);
    }
}
