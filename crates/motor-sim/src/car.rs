//! The car model. Section numbers refer to re-notes/03-physics.md.

use crate::body::{note_bump, wall_impulse, world_collide, world_post, CollideBody, Hull, BUMP_RESTITUTION, PUSH_OUT};
use crate::solids::{Solids, BUMP_ID};
use crate::props::Pose;
use crate::world::{Material, Surface, World};
use glam::{Mat3, Vec3};
use motor_data::cfg::Config;

/// REMASTER (#674): a car that started a substep inside a solid's column leaves it through a hull face whose normal's
/// y (body frame) is under this: a side, never the roof or the floor [design choice].
const SOLID_SIDE_NY: f32 = 0.7;
/// REMASTER (#674): a hull face hit by a solid's column must face at least this much sideways (flat part of its
/// normal) to push the car [design choice: a face that looks up or down would push it far].
const SOLID_MIN_FLAT: f32 = 0.3;

// The body's inertia is one vector in the original (0x40ced0, hard-coded): a `tunable!` holds one number, so it is three.
motor_tune::tunable! {
    /// Inertia of the car body about its x axis (pitch) [O] 0x40ced0. Scaled by the car's size and feel for a gulliver car.
    /// range: 500..8000
    /// unit: kg m²
    pub(crate) INERTIA_X: f32 = 3500.0;
    /// Inertia of the car body about its y axis (yaw) [O] 0x40ced0.
    /// range: 500..8000
    /// unit: kg m²
    pub(crate) INERTIA_Y: f32 = 2000.0;
    /// Inertia of the car body about its z axis (roll) [O] 0x40ced0.
    /// range: 500..8000
    /// unit: kg m²
    pub(crate) INERTIA_Z: f32 = 1500.0;
}

/// The base inertia of a car body (`INERTIA_X`, `INERTIA_Y`, `INERTIA_Z`).
pub(crate) fn inertia_base() -> Vec3 {
    Vec3::new(INERTIA_X.get(), INERTIA_Y.get(), INERTIA_Z.get())
}

motor_tune::tunable! {
    /// Design choice: with no wheel down and the body tilted beyond `AIR_LEVEL_FROM`, it levels itself towards world up at
    /// this rate (rad/s² per rad of tilt beyond it), so a car riding a wall on its side lands on the wheels (NeoCity node
    /// 2134: 5 of 120 `wallride` runs end on the side without it, #375). The original has no levelling.
    /// range: 0..20
    /// unit: 1/s²
    AIR_LEVEL: f32 = 6.0;
    /// Design choice: with no wheel down and the body tilted beyond `AIR_LEVEL_FROM`, the roll and pitch rates keep this
    /// share per second (1 = no damping).
    /// range: 0..1
    AIR_TILT_DAMP: f32 = 0.1;
    /// Design choice: the airborne levelling starts at this tilt from world up. The original's cars stay below it in the
    /// air (RedRock jump: 9 deg at most; 27 deg over a whole race, #375), so their jumps are untouched.
    /// range: 0..90
    /// unit: deg
    AIR_LEVEL_FROM: f32 = 30.0;
    /// Design choice: surfaces steeper than this (world normal y; 31 degrees) are walls: a hull hit on one
    /// sets `Car::on_wall`. Walls on several
    /// tracks stand on 30-55 degree chamfers (world ny 0.6-0.85: Goldbridge concrete, Okkun steel);
    /// road surfaces have ny >= 0.89 (slopescan example). The wheel rays and the hull response take
    /// any face, like the original's.
    /// range: 0.3..0.95
    pub WHEEL_MIN_NY: f32 = 0.86;
}

/// Our pieces that the original does not have, as switches for the validation against it (#266,
/// `examples/origreplay.rs`). The game always runs the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignChoices {
    /// the airborne levelling (`AIR_LEVEL`, `AIR_TILT_DAMP`)
    pub air_level: bool,
    /// the inner step the damper is scaled to (`SUSP_DAMP_REF_H3`); None = the original's raw
    /// 65000 per inner step, whatever the frame rate
    pub damper_ref: Option<f32>,
}

impl Default for DesignChoices {
    fn default() -> Self {
        DesignChoices { air_level: true, damper_ref: Some(SUSP_DAMP_REF_H3.get()) }
    }
}
motor_tune::tunable! {
    /// Steering force reaches full strength above this speed (P[0xc] = 4.0, 0x40d29c) [O].
    /// range: 0.5..20
    /// unit: m/s
    FULL_STEER_SPEED: f32 = 4.0;
    /// Suspension damper constant in normal mode (0x75689c = 65000, set at 0x40d40d) [O]. A car takes it when it is built.
    /// range: 5000..200000
    /// applies: restart
    pub SUSP_DAMP: f32 = 65000.0;
    /// The original applies the damper per inner iteration without dividing by the step, so its
    /// strength depends on the frame rate. We scale it to the step the game ran at on 1998
    /// hardware (~30 fps: one substep of 1/30 s, inner steps of 1/90 s). [APPROX: frame rate]
    /// range: 0.002..0.05
    /// unit: s
    SUSP_DAMP_REF_H3: f32 = 1.0 / 90.0;
    /// Pitch on acceleration/braking (0x47cdf4): L = (K0 - KV vz) * dvz/dt, clamped to ±`PITCH_MAX` (0x47d4a6, 0x4d7dee) [O].
    /// range: 0..2000
    PITCH_K0: f32 = 500.0;
    /// The speed term of the pitch moment (see `PITCH_K0`; 0x47d4a0, 0x4d7e06) [O].
    /// range: 0..10
    PITCH_KV: f32 = 3.0;
    /// The largest pitch moment on acceleration/braking (0x47d4b5, 0x4d7ee6 / -0x4d7eee) [O].
    /// range: 0..30000
    /// unit: N m
    PITCH_MAX: f32 = 8000.0;
    /// Body roll in corners per wheel: torque_z -= sqrt|vz| * vx * k (0x47e187, 0x4d7db6) [O].
    /// range: 0..300
    ROLL_K: f32 = 80.0;
    /// The same roll factor while the car slides (0x47d5ad, 0x4d7e0e) [O].
    /// range: 0..300
    ROLL_K_SLIDING: f32 = 10.0;
    /// Bumpy surfaces: per-wheel pitch and roll torques are clamped to this (0x4d7ea6) [O].
    /// range: 0..8000
    /// unit: N m
    BUMP_MAX: f32 = 2000.0;
    /// Bump phase wraps at 256*pi (0x4d7ed6) [O].
    /// range: 100..2000
    pub BUMP_WRAP: f32 = 804.247_7;
    /// The roll and pitch rates keep this share per second on the ground (0x3851b717 stored at 0x47d800, read for ωx and ωz at
    /// 0x47dc8b, #488) [O].
    /// range: 0..0.01
    PITCH_ROLL_DAMP: f32 = 0.00005;
    /// Downforce: F_y = DOWNFORCE * m * v_forward (0x40ec14, 0x4cf5bb) [O].
    /// range: -0.3..0.3
    DOWNFORCE: f32 = -0.05;
    /// No throttle force at a standstill: below 0.7 m/s and this much drive force the forward speed
    /// decays (0x47dd46) [O].
    /// range: 0..3000
    /// unit: N
    CREEP_DRIVE: f32 = 500.0;
    /// The engine torque estimate the wheelspin flag compares with the surface limit, first gear:
    /// Q = rpm * 0.001 * taper * SPIN_T1 (+ |steer| * `SPIN_STEER_Q`): the per-gear table 0x4ade38 [reverse 0, 400, 350,
    /// 330] that 0x40db88 copies, first gear at 0x4ade3c [O].
    /// range: 0..1000
    SPIN_T1: f32 = 400.0;
    /// The wheelspin torque estimate in second gear (see `SPIN_T1`; 0x4ade40) [O].
    /// range: 0..1000
    SPIN_T2: f32 = 350.0;
    /// The wheelspin torque estimate in third gear (see `SPIN_T1`; 0x4ade44) [O].
    /// range: 0..1000
    SPIN_T3: f32 = 330.0;
    /// The steering term of the wheelspin torque estimate in first gear (see `SPIN_T1`; 0x40dc34, 0x4cf4bb) [O].
    /// range: 0..2000
    SPIN_STEER_Q: f32 = 500.0;
    /// cap on the torque bracket of the wheelspin law, see `Car::curve` [APPROX]
    /// range: 1..100
    SPIN_CURVE_CAP: f32 = 20.0;
    /// The model origin sits this far above the physics origin along body up: world_step lowers every
    /// car's matrix by 0.32 for the substeps and raises it again after them (0x481014 / 0x481361) [O].
    /// The track scene reads it when it loads.
    /// range: 0..1
    /// unit: m
    /// applies: reload
    pub MODEL_OFFSET: f32 = 0.32;
    /// Longest physics substep (0x4814ac) [O].
    /// range: 0.005..0.1
    /// unit: s
    pub MAX_STEP: f32 = 0.04;
    /// Most physics substeps per frame (0x4814ac) [O].
    /// range: 1..40
    pub MAX_STEPS: usize = 10;
}

/// The substep lengths of a frame of `dt` seconds (0x4814ac).
pub fn substeps(dt: f32) -> impl Iterator<Item = f32> {
    let mut remaining = dt.clamp(1e-5, 1.0);
    let max_step = MAX_STEP.get();
    (0..MAX_STEPS.get()).map_while(move |_| {
        let h = (remaining > 0.0).then(|| remaining.min(max_step));
        remaining -= max_step;
        h
    })
}

motor_tune::tunable! {
    /// Grip scale at GripLevel 10 / 0 (0x4ade18, 0x4ade28; 03-physics 3.1) [O]: grip[0], the slide-speed scale, at level 10.
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_SLIDE_SPEED_MAX: f32 = 1.3;
    /// grip[0], the slide-speed scale, at GripLevel 0 (see `GRIP_SLIDE_SPEED_MAX`; 0x4ade28) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_SLIDE_SPEED_MIN: f32 = 0.75;
    /// grip[1], the slide-yaw scale, at GripLevel 10 (see `GRIP_SLIDE_SPEED_MAX`; 0x4ade1c) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_SLIDE_YAW_MAX: f32 = 1.3;
    /// grip[1], the slide-yaw scale, at GripLevel 0 (0x4ade2c) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_SLIDE_YAW_MIN: f32 = 0.75;
    /// grip[2], the lateral friction scale, at GripLevel 10 (0x4ade20) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_LATERAL_MAX: f32 = 0.75;
    /// grip[2], the lateral friction scale, at GripLevel 0 (0x4ade30) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_LATERAL_MIN: f32 = 1.3;
    /// grip[3], the yaw friction scale, at GripLevel 10 (0x4ade24) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_YAW_MAX: f32 = 0.95;
    /// grip[3], the yaw friction scale, at GripLevel 0 (0x4ade34) [O].
    /// range: 0.3..2.5
    /// applies: restart
    GRIP_YAW_MIN: f32 = 1.1;
}

motor_tune::tunable! {
    /// Rain (#201, our design): on a wet paved surface the car starts sliding at this share of the dry sideways speed and
    /// yaw (`Car::grip`'s slide limits) [I: for playtest]. The three wet factors at 0.85 / 0.75 / 0.85 make a motorrace
    /// batch (tracks 2-8, 8 cars) 7-11 % slower than dry (Classic / Rivals AI), which plans its corners and braking on
    /// these factors (`ai::AI_WET_CORNER`, #640); before that the AI braked as on dry grip and spun 5-15 times as often
    /// (re-notes/03-physics "Wet grip"). Wetter than this and the Rivals AI passes +10 % at its spin limit (#640 phase 2).
    /// range: 0.2..1
    /// area: Physics/Wet
    pub WET_SLIDE: f32 = 0.85;
    /// Rain (#201): on a wet paved surface the sideways grip works at this share of its dry rate (the exponent on the
    /// lateral retention per second) [I, 0.8 -> 0.75 in #640 phase 2].
    /// range: 0.2..1
    /// area: Physics/Wet
    pub WET_LATERAL: f32 = 0.75;
    /// Rain (#201): on a wet paved surface braking and rolling resistance work at this share of their dry rate (the
    /// exponent on the longitudinal retention, the brake included: the braking distance grows by 1 / this) [I].
    /// range: 0.2..1
    /// area: Physics/Wet
    pub WET_BRAKE: f32 = 0.85;
}

motor_tune::tunable! {
    /// Rain (#744 phase 3, our design): the drag of standing water, as the deceleration of a car with all four wheels in
    /// 1 cm of water at 100 km/h (m/s²). Each wheel adds a quarter, by its depth (`WATER_DRAG_DEPTH` at most) and the
    /// square of the speed (`WATER_DRAG_SPEED_CAP` at most); a wheel on one side only turns the nose towards the water
    /// [I: for playtest].
    /// range: 0..15
    /// unit: m/s²
    /// area: Physics/Wet
    pub WATER_DRAG: f32 = 3.0;
    /// Rain (#744): deeper water than this drags no more (m) [I].
    /// range: 0.005..0.12
    /// unit: m
    /// area: Physics/Wet
    pub WATER_DRAG_DEPTH: f32 = 0.03;
    /// Rain (#744): the drag's speed term, `(v / 100 km/h)^2`, stops growing here (2.25 = 150 km/h): a faster tyre rides
    /// up on the water [I].
    /// range: 1..6
    /// area: Physics/Wet
    pub WATER_DRAG_SPEED_CAP: f32 = 2.25;
    /// Rain (#744): a tyre starts to float (aquaplane) in water this deep (m); fully at `WATER_FLOAT_DEPTH_HI` [I].
    /// range: 0..0.05
    /// unit: m
    /// area: Physics/Wet
    pub WATER_FLOAT_DEPTH_LO: f32 = 0.005;
    /// Rain (#744): the depth at which a fast tyre floats fully (m) [I].
    /// range: 0.002..0.12
    /// unit: m
    /// area: Physics/Wet
    pub WATER_FLOAT_DEPTH_HI: f32 = 0.02;
    /// Rain (#744): a tyre in deep water starts to float from this forward speed (m/s; 25 = 90 km/h) [I: tuned in
    /// phase 5].
    /// range: 5..60
    /// unit: m/s
    /// area: Physics/Wet
    pub WATER_FLOAT_SPEED_LO: f32 = 25.0;
    /// Rain (#744): the forward speed at which a tyre in deep water floats fully (m/s; 42 = 150 km/h) [I: tuned in
    /// phase 5].
    /// range: 6..80
    /// unit: m/s
    /// area: Physics/Wet
    pub WATER_FLOAT_SPEED_HI: f32 = 42.0;
    /// Rain (#744): the share of the sideways grip, the braking and the slide limits a car loses with all its wheels
    /// floating (the mean float of the wheels down scales the retention exponents, as `WET_LATERAL` does) [I].
    /// range: 0..1
    /// area: Physics/Wet
    pub WATER_FLOAT_GRIP: f32 = 0.6;
    /// Rain (#744): the share of its steering force a fully floating front tyre loses [I].
    /// range: 0..1
    /// area: Physics/Wet
    pub WATER_FLOAT_STEER: f32 = 0.7;
}

/// 0 at `lo`, 1 at `hi`, smooth in between (GLSL `smoothstep`).
pub(crate) fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

motor_tune::tunable! {
    /// CHEAT greatscott (ours, 08 §8.14): a hovering car starts sliding at this share of the normal sideways speed and
    /// yaw (`Car::grip`'s slide limits), on every surface; with rain it multiplies the wet factor [design choice].
    /// range: 0.3..1
    /// area: Physics/Hover
    pub HOVER_SLIDE: f32 = 0.9;
    /// CHEAT greatscott: a hovering car loses its sideways speed at this share of the normal rate (the exponent on the
    /// lateral retention per second): it drifts out in a bend [design choice].
    /// range: 0.3..1
    /// area: Physics/Hover
    pub HOVER_LATERAL: f32 = 0.8;
    /// CHEAT greatscott: a hovering car's braking and rolling resistance work at this share of the normal rate (the
    /// exponent on the longitudinal retention): it coasts and brakes a little longer [design choice].
    /// range: 0.3..1
    /// area: Physics/Hover
    pub HOVER_BRAKE: f32 = 0.9;
}

/// The grip scales at GripLevel 10 and 0, `grip[0..3]` each (`GRIP_*_MAX`, `GRIP_*_MIN`).
fn grip_scales() -> ([f32; 4], [f32; 4]) {
    (
        [GRIP_SLIDE_SPEED_MAX.get(), GRIP_SLIDE_YAW_MAX.get(), GRIP_LATERAL_MAX.get(), GRIP_YAW_MAX.get()],
        [GRIP_SLIDE_SPEED_MIN.get(), GRIP_SLIDE_YAW_MIN.get(), GRIP_LATERAL_MIN.get(), GRIP_YAW_MIN.get()],
    )
}

/// The wheelspin torque estimate of gear `g` (`SPIN_T1..3`; neutral, reverse and higher gears 0).
fn spin_torque(g: usize) -> f32 {
    match g {
        1 => SPIN_T1.get(),
        2 => SPIN_T2.get(),
        3 => SPIN_T3.get(),
        _ => 0.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Input {
    /// 0..1
    pub throttle: f32,
    /// 0..1
    pub brake: f32,
    /// -1 (left) .. +1 (right)
    pub steer: f32,
    /// shift keys held (`ctrl+4` bits 0x10 / 0x20); used by the manual gearbox only
    pub shift_up: bool,
    pub shift_down: bool,
    /// HandBrake held (`ctrl+0x1c` → `P[0x2b]`, 0x40ec8c)
    pub handbrake: bool,
    /// the grid hold: mode 1 of the car step (0x47cdf4, 03-physics 3.4 "Arguments"), passed while
    /// the race clock has not started. Tyre forces are off and all horizontal speed is removed
    /// each substep; the springs still settle.
    pub hold: bool,
}

/// Digital (keyboard) steering as the game builds it each frame (0x45bf34 / 0x45bfd6):
/// a fresh press gives half lock; holding ramps by 0.6/s towards full lock; release is 0. Both keys held
/// steer right (the original's TurnRight query overwrites TurnLeft's).
#[derive(Debug, Clone, Copy, Default)]
pub struct SteerKeys {
    value: f32,
}

motor_tune::tunable! {
    /// Keyboard steering: a fresh press gives this much lock (0x45bf34) [O].
    /// range: 0..1
    STEER_HALF: f32 = 0.5;
    /// Keyboard steering: a key held with the steering past this (0x45bfd6) keeps ramping instead of giving half lock again [O].
    /// range: 0..1
    STEER_HELD: f32 = 0.49;
    /// Keyboard steering: how fast holding a key ramps the lock towards full (0x45bfd6) [O].
    /// range: 0..5
    /// unit: 1/s
    STEER_RAMP: f32 = 0.6;
}

impl SteerKeys {
    pub fn update(&mut self, left: bool, right: bool, dt: f32) -> f32 {
        let prev = self.value;
        let (half, held, ramp) = (STEER_HALF.get(), STEER_HELD.get(), STEER_RAMP.get());
        // CLASSIC 0x45a79a..0x45a7ef: TurnRight's query runs after TurnLeft's and overwrites its value at
        // 0x714721, so with both keys held the right key wins (#415) [O static].
        self.value = match (left, right) {
            (_, true) if prev > held => (prev + dt * ramp).min(1.0),
            (_, true) => half,
            (true, false) if prev < -held => (prev - dt * ramp).max(-1.0),
            (true, false) => -half,
            _ => 0.0,
        };
        self.value
    }
}

motor_tune::tunable! {
    /// Pedals: a digital brake (a key or button, value exactly 1) starts at this much on the first frame (0x45bed2, 0x3f333333) [O].
    /// range: 0..1
    BRAKE_START: f32 = 0.7;
    /// Pedals: a brake held past this value keeps ramping instead of starting again at `BRAKE_START` (0x45be82, 0.699) [O].
    /// range: 0..1
    BRAKE_HELD: f32 = 0.699;
    /// Pedals: how fast a held digital brake ramps towards full (0x45be93, 0.5 per second) [O].
    /// range: 0..5
    /// unit: 1/s
    BRAKE_RAMP: f32 = 0.5;
    /// Pedals: an analog pedal (throttle 0x45a6e8, brake below 1 0x45bee8) is scaled by this, clamped at 1 (1.1 at 0x4d4ed6) [O].
    /// range: 0.5..2
    PEDAL_GAIN: f32 = 1.1;
}

/// The player's pedals as the game builds them each frame (CLASSIC, player car only: the builder indexes
/// `0x712be4`, the AI cars take their inputs from `ai.rs`). Throttle: x1.1 clamped at 1 (0x45a6e8..0x45a721).
/// Brake, read only after the green light (0x45a699): exactly 1 (key, button) starts at 0.7 and rises 0.5 per
/// second from the previous frame's value (0x45be6a..0x45bedc); below 1 (analog) it is x1.1 clamped (0x45bee8..0x45bf25).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pedals {
    brake: f32,
}

impl Pedals {
    /// `throttle` and `brake` are the bindings' values (0..1); `racing` is false before the green light.
    /// Returns the (throttle, brake) the car steps with.
    pub fn update(&mut self, throttle: f32, brake: f32, racing: bool, dt: f32) -> (f32, f32) {
        let gain = PEDAL_GAIN.get();
        let throttle = if throttle > 0.0 { (throttle * gain).min(1.0) } else { 0.0 };
        let prev = self.brake;
        self.brake = if !racing || brake <= 0.0 {
            0.0
        } else if brake >= 1.0 {
            if prev > BRAKE_HELD.get() { (prev + dt * BRAKE_RAMP.get()).min(1.0) } else { BRAKE_START.get() }
        } else {
            (brake * gain).min(1.0)
        };
        (throttle, self.brake)
    }
}

/// Physics parameters derived from a `Game/carNN.car` file (§2.1, §3.1).
#[derive(Debug, Clone)]
pub struct CarParams {
    pub name: String,
    pub mass: f32,
    /// km/h top speed per gear; index 0 = reverse
    pub gear_top: Vec<f32>,
    pub min_rpm: f32,
    pub max_rpm: f32,
    pub acc_force: f32,
    pub brake_force: f32,
    pub turn_force: f32,
    pub com: Vec3,
    /// FL, FR, BR, BL hub positions
    pub wheels: [Vec3; 4],
    /// FL, FR, BR, BL hull corners
    pub corners: [Vec3; 4],
    pub spring_len: f32,
    pub spring_k: f32,
    /// the suspension damper `SUSP` (`0x75689c`): `SUSP_DAMP` = 65000, 21666 for the demon / grem cheat (#313), -50000 for g-ride / west (#314)
    pub damper: f32,
    /// grip[0..3]: slide-speed scale, slide-yaw scale, lateral friction scale, yaw friction scale
    pub grip: [f32; 4],
    /// the car's `.COL` (CollisionName): a convex hull, for contacts with props (04 §4.9.1).
    /// `from_config_levels` leaves a box over the corners; `Race` loads the file.
    pub hull: Hull,
    /// CHEAT gulliver: the size the geometry above is at (1.0 = as loaded; `scaled`).
    pub scale: f32,
    /// CHEAT gulliver: how quickly the body turns, as the car size it feels like relative to
    /// `scale` (1.0 = the full-size response; `inertia`).
    pub feel: f32,
}

/// RIVALS (#577 phase 8): how a car answers the wheel on a surface (`CarParams::handling`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handling {
    /// the heading's rate at full lock once it has settled (rad/s)
    pub turn: f32,
    /// how long the heading's rate takes to follow the wheel, and the car's path to follow its heading (s)
    pub yaw_lag: f32,
    pub slip_lag: f32,
    /// the sideways speed the car has, where the slide is tested, per m/s^2 of turning that the steering force's push
    /// does not make up for (s)
    pub slip_time: f32,
    /// the sideways acceleration of the steering force at full lock (m/s^2)
    pub push: f32,
    /// the sideways speed at which the car starts to slide (m/s)
    pub slide_speed: f32,
}

impl Handling {
    /// The fastest the car can turn at speed `v` without sliding (rad/s): its sideways speed is
    /// `w x (v - push / turn) x slip_time` in a steady bend (the lock that turns it also pushes it round).
    pub fn slide_rate(&self, v: f32) -> f32 {
        self.slide_speed / (self.slip_time * (v.abs() - self.push / self.turn).max(1.0))
    }
}

fn v3(c: &Config, k: &str) -> Result<Vec3, String> {
    let e = c.get(k).ok_or(format!("car file: no {k}"))?;
    Ok(Vec3::new(e.f32(0).unwrap_or(0.0), e.f32(1).unwrap_or(0.0), e.f32(2).unwrap_or(0.0)))
}

fn f(c: &Config, k: &str) -> Result<f32, String> {
    c.get(k).and_then(|e| e.f32(0)).ok_or(format!("car file: no {k}"))
}

impl CarParams {
    /// Height of the model origin above the physics origin (`Car::pos`), along body up:
    /// `MODEL_OFFSET` [O 0x481014]. (It used to solve the resting spring, 0.39 m for car01.)
    pub fn ride_height(&self) -> f32 {
        MODEL_OFFSET.get() * self.scale
    }

    /// Bounding radius for the sphere early-out of the contacts (rb+0x2c, read only at 0x4804ec): the larger of the
    /// flat distances of hull corners 0 and 2 (PhyCorner FL / BR) from the origin, 2.16 m (car08) to 2.38 m (car04).
    /// The corners carry the gulliver scale already.
    // CLASSIC 0x47cce8 (car setup, 0x40d3e2) [O]
    pub fn radius(&self) -> f32 {
        let flat = |c: Vec3| (c.x * c.x + c.z * c.z).sqrt();
        flat(self.corners[0]).max(flat(self.corners[2]))
    }

    /// The body's inertia: `inertia_base()`, times `scale * feel` for a scaled car.
    pub fn inertia(&self) -> Vec3 {
        inertia_base() * (self.scale * self.feel)
    }

    /// RIVALS (#577 phase 8; a driver's model of its car, no part of the physics): how this car answers the wheel on
    /// `s` when it is stepped `h` seconds at a time, worked out from what `Car::substep` and `Car::grip` do with a
    /// steady lock `u` at speed `v` on level ground with all wheels down:
    /// - yaw: every step adds `T h u` (the two front tyres' force `turn_force x s.turn x u` each, at their lever in
    ///   front of the centre of mass, over the yaw inertia), then keeps `ky = (s.yaw_keep x grip[3])^h` of the rate.
    ///   The heading moves during the step, in three parts, with the rate as it builds up: by
    ///   `K u = T h (ky / (1 - ky) + 2/3) u` a second once settled;
    /// - sideways: turning swings the velocity out of the nose's line (`-w v` a second) and the steering force pushes
    ///   the car sideways (`push x u`); every step keeps `kx = (s.side_keep x grip[2])^h` of the sideways speed. The
    ///   car slides when that speed, before the keep, passes `s.slide_speed x grip[0]`.
    ///
    /// The brakes (they lower `kx`: a braking car grips better sideways), slopes and wheels in the air are left out.
    pub fn handling(&self, h: f32, s: &Surface) -> Handling {
        let h = h.max(1e-4);
        let keep = |base: f32, rate: f32| (base.clamp(0.0, 0.99999)).powf(h * rate).min(0.9999);
        // (a dry surface's `side_rate` is 1: `h * 1.0` is `h`, the dry model's exact operations)
        let (ky, kx) = (keep(s.yaw_keep * self.grip[3], 1.0), keep(s.side_keep * self.grip[2], s.side_rate));
        let lever = 0.5 * ((self.wheels[0].z - self.com.z) + (self.wheels[1].z - self.com.z));
        let t = 2.0 * self.turn_force * s.turn * lever.abs() / self.inertia().y.max(1e-3);
        let a = ky / (1.0 - ky);
        Handling {
            turn: (t * h * (a + 2.0 / 3.0)).max(1e-3),
            // the mean age of what makes the heading's rate: the kept part (every step's share is a step older and
            // `ky` smaller) and the step's own
            yaw_lag: h * (a / (1.0 - ky) + 1.0 / 3.0) / (a + 2.0 / 3.0),
            slip_lag: h * kx / (1.0 - kx),
            slip_time: h / (1.0 - kx),
            push: 2.0 * self.turn_force * s.turn / self.mass.max(1.0),
            slide_speed: s.slide_speed * self.grip[0],
        }
    }

    /// CHEAT gulliver (ours, 08 §8.14): the car's geometry at size `s` (from the current
    /// `scale`, so `scaled(1.0)` gives the loaded values back): centre of mass, hubs, hull
    /// corners and planes, spring length. The spring rate goes up by as much as the length goes
    /// down, so the spring force at a share of its travel and the resting share (`rest_ext`) stay;
    /// mass, forces, gears and grip stay. Design choice: the inertia (`inertia`) scales with the
    /// levers (×s keeps the full-size angular response) and by `feel` on top, so the small car
    /// turns, rolls and pitches like a car of size `feel` (1/feel times quicker).
    pub fn scaled(&self, s: f32, feel: f32) -> CarParams {
        let k = s / self.scale;
        let mut p = self.clone();
        p.com *= k;
        p.wheels = self.wheels.map(|w| w * k);
        p.corners = self.corners.map(|c| c * k);
        p.spring_len *= k;
        p.spring_k /= k;
        p.hull = self.hull.scaled(k);
        (p.scale, p.feel) = (s, feel);
        p
    }

    /// CHEAT demon / grem (`0x40ced0`, #313): the spring length times `len`, the rate times `rate`
    /// and the damper set to `damper` (a ratio of the current values, so it composes with `scaled`).
    pub fn with_suspension(&self, len: f32, rate: f32, damper: f32) -> CarParams {
        let mut p = self.clone();
        p.spring_len *= len;
        p.spring_k *= rate;
        p.damper = damper;
        p
    }

    /// Spring extension (0 compressed .. 1 free) of a wheel carrying a quarter of the weight on
    /// flat ground [D]: the spring law of `substep`, `len * k * c * (c + 0.1) = m * g / 4`,
    /// solved for the compression `c`.
    pub fn rest_ext(&self, gravity: f32) -> f32 {
        let load = self.mass * gravity / 4.0;
        let q = load / (self.spring_len * self.spring_k);
        let c = (-0.1 + (0.01 + 4.0 * q).sqrt()) / 2.0;
        1.0 - c.clamp(0.0, 1.0)
    }

    /// Height of flat ground above the physics origin (`Car::pos`) when the car rests on it [D]:
    /// the mean hub height less the spring at `rest_ext`. The model origin is `MODEL_OFFSET` up,
    /// so the body sits `rest_ground - MODEL_OFFSET` below the ground (Titan 6.4 cm, R-Build 2
    /// 1.4 cm): the tyre bottoms stand that far above the model's y = 0 (drawing and the
    /// garage car use it, the physics does not).
    pub fn rest_ground(&self, gravity: f32) -> f32 {
        let hub_y = self.wheels.iter().map(|w| w.y).sum::<f32>() / 4.0;
        hub_y - self.spring_len * self.rest_ext(gravity)
    }

    pub fn from_config(c: &Config) -> Result<CarParams, String> {
        Self::from_config_levels(c, Self::levels(c))
    }

    /// (SpeedLevel, AccLevel, GripLevel) as written in the car file (clamped to 0..10).
    pub fn levels(c: &Config) -> (f32, f32, f32) {
        let level = |k: &str| c.get(k).and_then(|e| e.i64(0)).unwrap_or(5).clamp(0, 10) as f32;
        (level("SpeedLevel"), level("AccLevel"), level("GripLevel"))
    }

    /// AI cars (0x40ccc0): blend each level towards the difficulty vector `a`, fixed turn
    /// force 14000, blended brake coefficient. Levels above 10 become 5 (original quirk).
    pub fn for_ai(c: &Config, a: &[f32; 11]) -> Result<CarParams, String> {
        let (sl, al, gl) = Self::levels(c);
        let blend = |lv: f32, target: f32, k: f32| {
            let v = lv + (target.round() - lv) * k;
            if v > 10.0 { 5.0 } else { v }
        };
        let mut p = Self::from_config_levels(c, (blend(sl, a[0], a[1]), blend(al, a[2], a[3]), blend(gl, a[4], a[5])))?;
        p.turn_force = 14000.0;
        p.brake_force += (a[6] - p.brake_force) * a[7];
        Ok(p)
    }

    /// RIVALS (#577 phase 7; the `motorrace --stand-in` bench, never the game): the grip of a car whose GripLevel is
    /// `levels` higher, past 10 if need be, by the same law the levels 0..10 follow (`from_config_levels`). The two
    /// retention factors fall with the level; they stay above `RETENTION_MIN` [design choice].
    pub fn raise_grip(&mut self, levels: f32) {
        const RETENTION_MIN: f32 = 0.05;
        let (grip_max, grip_min) = grip_scales();
        for k in 0..4 {
            self.grip[k] += 0.1 * levels * (grip_max[k] - grip_min[k]);
        }
        for g in &mut self.grip[2..4] {
            *g = g.max(RETENTION_MIN);
        }
    }

    pub fn from_config_levels(c: &Config, (speed_l, acc_l, grip_l): (f32, f32, f32)) -> Result<CarParams, String> {
        let gears = c.get("Gears").and_then(|e| e.i64(0)).unwrap_or(5) as usize;
        let ratios: Vec<f32> = c.get("PhyGearRatio").map(|e| e.values.iter().filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
        if ratios.len() < gears + 1 {
            return Err("car file: PhyGearRatio shorter than Gears+1".into());
        }
        // §3.1: forward gears scaled by SpeedLevel; reverse unscaled
        let scale = (speed_l - 5.0) * 0.05 + 1.05;
        let gear_top = (0..=gears).map(|i| if i == 0 { ratios[0] } else { ratios[i] * scale }).collect();
        let mut grip = [0.0; 4];
        let (grip_max, grip_min) = grip_scales();
        for k in 0..4 {
            grip[k] = grip_min[k] + 0.1 * grip_l * (grip_max[k] - grip_min[k]);
        }
        let corners = [v3(c, "PhyCornerFL")?, v3(c, "PhyCornerFR")?, v3(c, "PhyCornerBR")?, v3(c, "PhyCornerBL")?];
        let (lo, hi) = corners.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
        Ok(CarParams {
            name: c.get("CarName").map(|e| e.values.join(" ")).unwrap_or_default(),
            mass: f(c, "PhyWeight")?,
            gear_top,
            min_rpm: f(c, "PhyMinRPM")?,
            max_rpm: f(c, "PhyMaxRPM")?,
            acc_force: f(c, "PhyAccForce")? + (acc_l - 5.0) * 250.0,
            brake_force: f(c, "PhyBrakeForce")?,
            turn_force: f(c, "PhyTurnForce")?,
            com: v3(c, "PhyCenterMass")?,
            wheels: [v3(c, "PhyWheelFL")?, v3(c, "PhyWheelFR")?, v3(c, "PhyWheelBR")?, v3(c, "PhyWheelBL")?],
            corners,
            spring_len: f(c, "PhySpringLength")?,
            spring_k: f(c, "PhySpringStrength")?,
            damper: SUSP_DAMP.get(),
            grip,
            hull: Hull::from_box(lo, hi + Vec3::Y),
            scale: 1.0,
            feel: 1.0,
        })
    }
}

/// Live state of one car.
#[derive(Debug, Clone)]
pub struct Car {
    pub p: CarParams,
    /// world position of the body origin (the model's origin)
    pub pos: Vec3,
    /// body axes in world space (columns: right, up, forward)
    pub rot: Mat3,
    /// linear velocity, body frame (x right, y up, z forward)
    pub vel: Vec3,
    /// angular velocity, body frame
    pub ang: Vec3,
    /// 0 = reverse, 1..n
    pub gear: usize,
    /// manual gearbox (P[0xe]); shifts with `Input::shift_up` / `shift_down`
    pub manual: bool,
    /// a shift key went down and the shift waits for its release (latches P[0x16]/P[0x17])
    shift_pending: [bool; 2],
    pub rpm: f32,
    /// rear tyres spinning P[0x25] (03-physics 3.2): the power-slide steering, 0.8 tyre scale, engine-speed wheels
    pub wheelspin: bool,
    /// clutch in P[0x27]: the engine free-revs (airborne, grid hold, shift key held)
    pub clutch: bool,
    /// wheelspin threshold of the surface P[0x35]: mean of the rear wheels' Spin/NoSpinWheelLimit
    pub spin_limit: f32,
    pub sliding: bool,
    pub wheel_contact: [bool; 4],
    /// spring extension per wheel, 0 = fully compressed .. 1 = free (P+0x158)
    pub wheel_ext: [f32; 4],
    /// material index under each wheel (None = no contact)
    pub wheel_mat: [Option<usize>; 4],
    /// ground point and normal y under each wheel, from the same query as `wheel_mat` (telemetry for
    /// the trace audit, #279; the original's COL hit record `P+0x1a8+0x44i`, +0x30 / +0x20)
    pub wheel_ground: [Option<(Vec3, f32)>; 4],
    /// Rain (#736): how open to the sky the road under each wheel was in the last grip step (`Shelter::open_at`, 0 under
    /// cover .. 1 open); 1 in a dry race, without the shelter grip and for a wheel in the air. The Rivals driver reads it
    pub wheel_open: [f32; 4],
    /// Rain (#744 phase 3): how deep the water stood under each wheel in the last grip step (m, `WaterMap::depth_at`);
    /// 0 in a dry race, without the water drag and for a wheel in the air
    pub wheel_water: [f32; 4],
    /// Rain (#744): how far each tyre floated on that water in the last grip step (0 .. 1 aquaplaning, by depth and
    /// forward speed: `WATER_FLOAT_*`); the next step's steering force of a front tyre reads it
    pub wheel_float: [f32; 4],
    /// largest closing speed (m/s) removed by hull collisions during the last frame
    pub impact: f32,
    /// strongest hit against another body (prop or car) during the last frame: rb+0x08 /
    /// rb+0x0c / rb+0x734, which the car sound update 0x483d4c turns into a hit sound
    pub bump: Option<Bump>,
    /// the frame's two world-hit slots (0x47f5e8 step 8): A = the strongest impulse (rb+0x730/
    /// 0x73c/0x74c/0x75c), B = the largest metric (rb+0x740/0x750/0x760). Slot 0 feeds the hit
    /// sounds (0x483d4c), both feed the sparks (0x4464fa)
    pub world_hits: [Option<WorldHit>; 2],
    /// the material of the latest hit (rb+0x72c)
    pub hit_material: Option<usize>,
    /// c[0x154]: `hit_material` at the end of the previous substep (0x4813c7), so a hull point that
    /// touched the world (collide or resting pass) in the frame so far; the next substep's grip
    /// scales the Z damping bases by 0.4 while it is set (0x47d8b7, #360)
    pub chassis_mat: Option<usize>,
    /// c[0xa4] (P[0x29]): at the end of the last substep a hull point had touched the world this
    /// frame (rb+0x00 / rb+0x04, both cleared at the start of the frame, 0x4815c9) and the substep
    /// started with up.y < -0.5 (0x4813a7). The airborne grip step then freezes the car (0x47ebb3)
    /// and the reset check runs its flip timer (0x40d854), #368
    pub flip_contact: bool,
    /// a hull point touched the world during the last frame (scraping)
    pub scraping: bool,
    /// a hull point touched a wall (a surface too steep for the wheels) during the last frame
    pub on_wall: bool,
    pub steer_smooth: f32,
    /// `vel` and `ang` at the start of the previous substep (P+0x190 / P+0x19c): the extra half
    /// step of 0x47cdf4 step 0 and the pitch term use them
    prev_vel: Vec3,
    prev_ang: Vec3,
    /// 1/ny^3 of each wheel's last hit (local [170+4i] of 0x47cdf4): the weight of the lateral
    /// friction sums (3.5)
    wheel_w: [f32; 4],
    /// slide amount P[0x33] (skid sound and marks; eases the turn reduction while sliding)
    pub slide: f32,
    /// locked wheels P[0x28] (c+0xa0): the applied brake is at least 0.9 of the brake force
    /// (0x47d9d9); the skid-mark code reads it (0x4467eb, 08-missing-features 8.6)
    pub brake_locked: bool,
    /// the driving pedal P[0x3c] (c+0xf0): the throttle, or the brake in reverse with the automatic
    /// gearbox (0x40ecb6 / 0x40f009); the engine sound's on/off levels read it (07-audio 7.2)
    pub pedal: f32,
    /// overrun P[0x2c] (c+0xb0): the engine brake ran above 0.7 MaxRPM in the last engine step
    /// (0x40e175, 0x40e246, 0x40eb49; cleared 0x40dcf5); plays the exhaust burst (07-audio 7.2)
    pub overrun: bool,
    /// the horn key `P+0xb4` (.MDE flags bit 1): held, or just tapped (`netcar::HORN_LATCH`). The game sets it, the
    /// physics never reads it; it goes out with the car's samples and a network car's comes in with them (#560)
    pub horn: bool,
    /// front / rear wheel spin rate P[0xe4] / P[0xe8] (0x47dcd7; 2 vz, or the engine speed when
    /// the rear wheels are free), rad/s: 0x40ca90 turns the wheel meshes by them
    pub wheel_spin: [f32; 2],
    /// tyre effect of the rear wheels BR, BL: (ContactAnimID of the surface, strength 0..1),
    /// P[0x170+4r] / P[0x180+4r] for the smoke spawner (0x445f84, 08-missing-features)
    pub tyre_effect: [Option<(u32, f32)>; 2],
    /// driver type P[0x23] != 0 [I: AI]: the hull keeps its 4 points with fewer than 3 wheels down
    /// (0x47d7c0); a human's gets the 3 roof points
    pub ai_driver: bool,
    /// bump phase (rb+0x18)
    bump_phase: f32,
    /// the hull points the world step tests (rb+0x284 / rb+0x288), body space: 4, or 7 with the roof
    /// points when fewer than 3 wheels touch (set at the end of the car step, 0x47d7c0)
    hull: Vec<Vec3>,
    /// pose at the start of the substep (rb+0x70): where the hull points' segments begin
    start: Pose,
    /// this substep's hit record per hull point (rb+0x508): world normal and penetration
    records: Vec<Option<(Vec3, f32)>>,
    /// the hull contacts of the last substep (rb+0x2e8 records with the hit flag): the planes
    /// that cut the separation of car-car and car-prop contacts (0x480400)
    pub hull_hits: Vec<(Vec3, f32)>,
    /// our non-original pieces, on by default (validation switches)
    pub design: DesignChoices,
}

/// The per-frame contact flags of a car (`Car::contact_flags`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactFlags {
    pub impact: f32,
    pub bump: Option<Bump>,
    pub world_hits: [Option<WorldHit>; 2],
    pub hit_material: Option<usize>,
    pub scraping: bool,
    pub on_wall: bool,
}

/// A hit against another body in a frame (rb+0x0c, rb+0x734 of the car's body).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bump {
    /// the other body's id (rb+0x14): a prop's `ObjectColSound` number, 0 for a car [I]
    pub id: u16,
    /// the strongest `-2 * closing speed` (m/s) of the frame
    pub impact: f32,
}

/// A hull hit against the world kept in a slot of the frame (0x47f5e8 step 8, copied to car+0xd0,
/// +0x168, +0x178, +0x188 at 0x4813c7). Slot B keeps no impulse in the original (ours carries it, unread).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldHit {
    /// |j|, the impulse of the hit
    pub impulse: f32,
    /// the surface material
    pub material: usize,
    /// |n.x| * vz after the impulse: how much the car rubs along the surface
    pub metric: f32,
    /// the hull point's index (0..3 are the corners FL, FR, BR, BL)
    pub point: usize,
}

impl WorldHit {
    /// The rub strength car+0x178+4i, `min(metric * 0.03, 1)` (0x48141a); negative when moving
    /// backwards, which clears the spark id.
    pub fn strength(&self) -> f32 {
        (self.metric * 0.03).min(1.0)
    }

    /// car+0x168+4i: the material's SparkAnimID, 0 when the strength is negative (0x481442).
    /// Materials beyond the table read as material 0 (0x4813f6).
    pub fn spark_anim(&self, materials: &[Material]) -> u32 {
        if self.strength() < 0.0 {
            return 0;
        }
        materials.get(self.material).or(materials.first()).map_or(0, |m| m.spark_anim)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Telemetry {
    pub kmh: f32,
    pub gear: usize,
    pub rpm: f32,
    pub drive_force: f32,
    pub contacts: usize,
    pub sliding: bool,
    pub wheelspin: bool,
}

impl Car {
    pub fn new(p: CarParams, pos: Vec3, forward: Vec3) -> Car {
        let mut c = Car {
            p,
            pos,
            rot: Mat3::IDENTITY,
            vel: Vec3::ZERO,
            ang: Vec3::ZERO,
            gear: 1,
            manual: false,
            shift_pending: [false; 2],
            rpm: 0.0,
            wheelspin: false,
            clutch: false,
            spin_limit: 0.0,
            sliding: false,
            wheel_contact: [false; 4],
            wheel_ext: [1.0; 4],
            wheel_mat: [None; 4],
            wheel_ground: [None; 4],
            wheel_open: [1.0; 4],
            wheel_water: [0.0; 4],
            wheel_float: [0.0; 4],
            impact: 0.0,
            bump: None,
            world_hits: [None; 2],
            hit_material: None,
            chassis_mat: None,
            flip_contact: false,
            scraping: false,
            on_wall: false,
            steer_smooth: 0.0,
            prev_vel: Vec3::ZERO,
            prev_ang: Vec3::ZERO,
            wheel_w: [1.0; 4],
            slide: 0.0,
            brake_locked: false,
            pedal: 0.0,
            overrun: false,
            horn: false,
            wheel_spin: [0.0; 2],
            tyre_effect: [None; 2],
            ai_driver: false,
            bump_phase: 0.0,
            hull: Vec::new(),
            start: Pose { pos, rot: Mat3::IDENTITY, scale: Vec3::ONE },
            records: Vec::new(),
            hull_hits: Vec::new(),
            design: DesignChoices::default(),
        };
        c.place(pos, forward);
        c.hull = c.hull_points();
        c.records = vec![None; c.hull.len()];
        c
    }

    /// CHEAT gulliver: switch to `self.p.scaled(s, feel)` where the car stands; the body moves
    /// along its up axis by the change of the resting ground height, so the tyres keep to the
    /// road (a car growing next to a wall can end up in it: the stuck reset takes it out).
    pub fn rescale(&mut self, s: f32, feel: f32, gravity: f32) {
        let p = self.p.scaled(s, feel);
        self.reparam(p, gravity);
    }

    /// CHEAT demon / grem (#313): switch to `self.p.with_suspension(len, rate, damper)` where the car stands.
    pub fn resuspend(&mut self, len: f32, rate: f32, damper: f32, gravity: f32) {
        let p = self.p.with_suspension(len, rate, damper);
        self.reparam(p, gravity);
    }

    /// Take new parameters where the car stands: the body moves along its up axis by the change of
    /// the resting ground height; the hull and the stuck-reset pose follow.
    fn reparam(&mut self, p: CarParams, gravity: f32) {
        self.pos += self.rot.y_axis * (self.p.rest_ground(gravity) - p.rest_ground(gravity));
        self.p = p;
        self.hull = self.hull_points();
        self.records = vec![None; self.hull.len()];
        self.start = Pose { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
    }

    /// Put the car at `pos` (body origin) facing `forward` (projected flat), at rest.
    pub fn place(&mut self, pos: Vec3, forward: Vec3) {
        let fwd = Vec3::new(forward.x, 0.0, forward.z).normalize_or(Vec3::Z);
        // left-handed axes: right = up x forward
        let right = Vec3::Y.cross(fwd);
        self.pose_at_rest(pos, Mat3::from_cols(right, Vec3::Y, fwd));
    }

    /// Put the car at `pos` (body origin) looking along `forward` with its slope, at rest: the look-at of the reset
    /// placement (forward = `forward` normalised, right horizontal, up = forward x right, so pitched but not rolled).
    // CLASSIC 0x42c334 (from 0x425910) [O]
    pub fn place_along(&mut self, pos: Vec3, forward: Vec3) {
        let fwd = forward.try_normalize().unwrap_or(Vec3::Z);
        let Some(right) = Vec3::Y.cross(fwd).try_normalize() else {
            // straight up or down: the look-at keeps the old matrix (0x42b674 fails); stand it flat instead [I]
            return self.place(pos, self.rot.z_axis);
        };
        self.pose_at_rest(pos, Mat3::from_cols(right, fwd.cross(right), fwd));
    }

    /// The model origin (the original's object matrix position, what 0x47b3e8..0x47b3f0 return): `ride_height`
    /// above the body origin along body up (0x481014 / 0x481361).
    pub fn model_pos(&self) -> Vec3 {
        self.pos + self.rot.y_axis * self.p.ride_height()
    }

    /// `place` / `place_along` past the orientation: the state wipe 0x40da34.
    fn pose_at_rest(&mut self, pos: Vec3, rot: Mat3) {
        self.rot = rot;
        self.pos = pos;
        self.vel = Vec3::ZERO;
        self.ang = Vec3::ZERO;
        self.gear = 1;
        self.shift_pending = [false; 2];
        self.rpm = self.p.min_rpm;
        (self.wheelspin, self.clutch, self.spin_limit) = (false, false, 0.0);
        self.wheel_ext = [1.0; 4];
        // the original never resets its previous-step velocities; a placed car starts from rest
        (self.prev_vel, self.prev_ang) = (Vec3::ZERO, Vec3::ZERO);
        (self.slide, self.wheel_w, self.brake_locked) = (0.0, [1.0; 4], false);
        (self.pedal, self.overrun) = (0.0, false);
        (self.wheel_spin, self.tyre_effect) = ([0.0; 2], [None; 2]);
        self.chassis_mat = None;
        self.flip_contact = false; // 0x40da6c
        self.bump_phase = 0.0; // rb+0x18 (0x40da34)
        self.hull_hits.clear();
        self.records.iter_mut().for_each(|r| *r = None);
    }

    /// Set the dynamic state to a recorded one (`origreplay`, #266): body origin, orientation,
    /// body-frame velocities, and `prev` = the velocities at the start of the previous substep
    /// (P+0x190 / P+0x19c) that the half step of step 0 uses (`None`: the current ones, as if the
    /// car had been moving evenly). The engine and gearbox are the caller's.
    pub fn set_state(&mut self, pos: Vec3, rot: Mat3, vel: Vec3, ang: Vec3, prev: Option<(Vec3, Vec3)>) {
        (self.pos, self.rot, self.vel, self.ang) = (pos, rot, vel, ang);
        (self.prev_vel, self.prev_ang) = prev.unwrap_or((vel, ang));
        self.start = Pose { pos, rot, scale: Vec3::ONE };
    }

    /// Set the pose to one of the original's (a trace row of `origreplay`, a snapshot pair of
    /// motorview `--car-states`, #275): `model` = the model origin (the matrix position, `ride
    /// height` above the body origin along the up axis), `rot` columns = the matrix rows X, Y, Z
    /// (right, up, forward), then as `set_state`.
    pub fn set_traced_pose(&mut self, model: Vec3, rot: Mat3, vel: Vec3, ang: Vec3, prev: Option<(Vec3, Vec3)>) {
        let ride = self.p.ride_height();
        self.set_state(model - rot * Vec3::new(0.0, ride, 0.0), rot, vel, ang, prev);
    }

    /// Set the engine and gearbox to a recorded state (`origreplay`, #271): the manual flag P[0xe],
    /// gear, rpm, the clutch P[0x27] (`None`: keep ours) and the shift keys held in the recorded
    /// frame (`[up, down]`, latches P[0x16] / P[0x17] at 0), which shift on their release.
    pub fn set_gearbox(&mut self, manual: bool, gear: usize, rpm: f32, clutch: Option<bool>, held: [bool; 2]) {
        (self.manual, self.gear, self.rpm, self.shift_pending) = (manual, gear, rpm, held);
        if let Some(c) = clutch {
            self.clutch = c;
        }
    }

    /// `vel` and `ang` at the start of the previous substep (P+0x190 / P+0x19c).
    pub fn prev_state(&self) -> (Vec3, Vec3) {
        (self.prev_vel, self.prev_ang)
    }

    pub fn kmh(&self) -> f32 {
        self.vel.z * 3.6
    }

    /// Linear velocity in world space (`vel` is in the body frame).
    pub fn world_vel(&self) -> Vec3 {
        self.rot * self.vel
    }

    /// Advance by one rendered frame; splits into <= 10 substeps of <= 0.04 s (0x4814ac).
    pub fn step_frame(&mut self, dt: f32, input: Input, world: &World) -> Telemetry {
        let mut t = Telemetry::default();
        self.begin_frame();
        for h in substeps(dt) {
            t = self.substep(h, input, world);
            self.collide_world(h, world, 3);
        }
        t
    }

    /// Reset the per-frame contact flags. `Race` drives the substeps itself so that props can
    /// act between them (`step_frame` is `begin_frame`, then the `substep`s).
    pub fn begin_frame(&mut self) {
        self.impact = 0.0;
        self.bump = None;
        self.world_hits = [None; 2];
        self.hit_material = None;
        self.scraping = false;
        self.on_wall = false;
    }

    /// The ground material under each wheel that touches, for a car posed from outside (a network car, #560), which
    /// never runs `substep` and so has no `wheel_mat`: the same hub ± spring segment as the wheel query in
    /// `substep` (0x47e302; kept apart so the physics loop stays as it is), against the world.
    pub fn ground_mats(&self, w: &World) -> [Option<usize>; 4] {
        let s_w = mul_add_x87(self.rot, Vec3::new(0.0, -self.p.spring_len, 0.0), Vec3::ZERO);
        std::array::from_fn(|i| {
            let hub_w = mul_add_x87(self.rot, self.p.wheels[i], self.pos);
            self.wheel_contact[i].then(|| w.raycast(hub_w - s_w, hub_w + s_w)).flatten().map(|hit| hit.material)
        })
    }

    /// The per-frame contact flags that `begin_frame` clears (what the effects, sounds and rumble read).
    pub fn contact_flags(&self) -> ContactFlags {
        ContactFlags { impact: self.impact, bump: self.bump, world_hits: self.world_hits, hit_material: self.hit_material, scraping: self.scraping, on_wall: self.on_wall }
    }

    /// Fold the flags of an earlier physics tick of the same rendered frame into this tick's (#374), after the
    /// tick ran: the physics clears them per tick (`hit_material` feeds c[0x154], cleared once per frame in the
    /// original, 0x4815d6), the frame's readers see every hit of its ticks. The strongest hit wins.
    pub fn merge_contact_flags(&mut self, e: &ContactFlags) {
        self.impact = self.impact.max(e.impact);
        if let Some(b) = e.bump.filter(|b| self.bump.is_none_or(|n| b.impact > n.impact)) {
            self.bump = Some(b);
        }
        for h in e.world_hits.into_iter().flatten() {
            keep_hit(&mut self.world_hits, h);
        }
        self.hit_material = self.hit_material.or(e.hit_material);
        self.scraping |= e.scraping;
        self.on_wall |= e.on_wall;
    }

    /// §3.2 "Traction-limit flag" and "Wheelspin flag" (0x40dc1d..0x40dce8), the head of both
    /// gearbox paths. `thr` is the clamped throttle before the locked-wheel cut. Updates
    /// `wheelspin` (P[0x25]) and returns (P[0x26], Q, g): the traction-limit flag, the engine
    /// torque estimate it compares with `spin_limit`, and the gear after a pending shift key.
    // CLASSIC 0x40db88
    fn traction(&mut self, thr: f32, steer: f32) -> (bool, f32, usize) {
        let gears = self.p.gear_top.len() - 1;
        let mut g = self.gear;
        if self.shift_pending[0] && g < gears {
            g += 1;
        }
        if self.shift_pending[1] {
            g = if self.gear != 0 { g - 1 } else { 1 };
        }
        let mut q0 = spin_torque(g);
        if self.gear == 1 {
            q0 += steer.abs() * SPIN_STEER_Q.get();
        }
        let top = self.p.gear_top[self.gear];
        let kmh = self.vel.z * 3.6;
        let taper = if kmh >= 0.3 * top { (top - kmh) / (0.7 * top) } else { 1.0 };
        let q = self.rpm * 0.001 * taper * q0;
        let spin = q > self.spin_limit && thr > 0.1 && g > 0;
        // AI cars never spin in Single/League races (0x74efc0 is set there, P[0x23] == 2) [D]
        let spin = spin && !self.ai_driver;
        self.wheelspin = spin && !self.clutch;
        (spin, q, g)
    }

    /// Drive force and the new rpm candidate for a pedal position: the speed-bound torque curve,
    /// or the wheelspin law when `spin` carries Q (P[0x26], 0x40dd9c..0x40df0c / 0x40e65c..0x40e7c6).
    /// `g` is the gear after a pending shift key (it limits the curve's x in the human path).
    // CLASSIC 0x40db88
    fn curve(&self, spin: Option<f32>, g: usize, pedal: f32, acc: f32, h: f32) -> (f32, f32) {
        let p = &self.p;
        let kmh = (self.vel.z * 3.6).abs();
        let top = p.gear_top[self.gear];
        let (mut f, cand) = match spin {
            Some(q) => {
                // the revs sag by 0.625^h and gain little; the old rpm, unclamped, feeds the curve and
                // the drive is scaled by 0.7 P35 / (0.0005 Q^2) (03-physics 3.2)
                let cand = (0.625f32.powf(h) * (self.rpm + h * 27.5 * pedal * (80.0 + 0.02 * (q - self.spin_limit)))).min(p.max_rpm);
                let x = (self.rpm - p.min_rpm) * 0.001;
                // APPROX: the original's 2 / (MaxRPM * 0.00097 - x) blows up around 10 700 rpm, which a
                // free-revved engine reaches; the bracket is capped (design choice)
                let bracket = (x.max(0.0).sqrt() - 2.0 / (p.max_rpm * 0.00097 - x)).clamp(-SPIN_CURVE_CAP.get(), SPIN_CURVE_CAP.get());
                (0.7 * self.spin_limit / (0.0005 * q * q) * bracket * pedal * acc, cand)
            }
            None => {
                let cand = (p.min_rpm + (p.max_rpm - p.min_rpm) * kmh / top).max(p.min_rpm + 1.0);
                let x = (cand - p.min_rpm) * 0.001;
                // CLASSIC 0x40e2b4 (AI driver, P[0x23] == 2) / 0x40e42a (everybody else): the AI arm caps x
                // at MaxRPM * 0.00093 and moves the pole to MaxRPM * 0.00097, so its torque falls through
                // zero near the gear top; the human curve stays positive past it (#378) [O]
                let (x, pole) = if self.ai_driver {
                    (x.min(p.max_rpm * 0.00093), p.max_rpm * 0.00097)
                } else {
                    (x.min(p.max_rpm * 0.000935 - g as f32 * 0.15), p.max_rpm * 0.001)
                };
                ((x.max(0.0).sqrt() - 2.0 / (pole - x)) * pedal * acc, cand)
            }
        };
        if kmh < 10.0 {
            f += (10.0 - kmh) * pedal * 300.0; // launch assist
        }
        (if f.is_finite() { f } else { 0.0 }, cand)
    }

    /// The clutch state P[0x27] (0x40e020..0x40e0e6, 0x40ebb7, 0x40ebdb): the rpm candidate is
    /// committed only with no shift key pending, a rear wheel on the ground (the previous car step's
    /// flags) and no grid hold. Otherwise the engine free-revs with the clutch in.
    // CLASSIC 0x40db88
    fn clutch_rpm(&mut self, cand: f32, pedal: f32, h: f32, hold: bool) {
        let pending = self.shift_pending[0] || self.shift_pending[1];
        if !pending && (self.wheel_contact[2] || self.wheel_contact[3]) && !hold {
            self.clutch = false;
            self.rpm = cand;
            return;
        }
        self.clutch = true;
        if pedal > 0.1 {
            let k = ((self.p.max_rpm - self.rpm + 3000.0) * 0.1 * pedal).max(10.0);
            self.rpm += 25.0 * h * k;
        } else {
            self.rpm = (self.rpm - 6000.0 * h).max(self.p.min_rpm);
        }
    }

    /// The engine brake (0x40e162 / 0x40e233 automatic, 0x40eabb manual): `k * rpm / top` against the
    /// direction of travel, from the stored rpm. `k` is 13, the manual path grows it over the top speed.
    // CLASSIC 0x40db88
    fn engine_brake(&mut self, vz: f32, k: f32) -> f32 {
        self.overrun = self.rpm > 0.7 * self.p.max_rpm;
        let f = k * self.rpm / self.p.gear_top[self.gear];
        if vz > 0.0 {
            -f
        } else {
            f
        }
    }

    /// §3.2 engine + automatic gearbox (0x40db88, automatic path). Returns drive force.
    /// The original compares the signed speed `rb+0x50` in m/s with the shift thresholds (2 m/s).
    fn engine(&mut self, inp: Input, h: f32) -> f32 {
        self.overrun = false;
        if self.manual {
            return self.engine_manual(inp, h);
        }
        let (thr, brk) = (inp.throttle.clamp(0.0, 1.0), inp.brake.clamp(0.0, 1.0));
        let (spin, q, g) = self.traction(thr, inp.steer);
        let vz = self.vel.z;
        // locked wheels P[0x28] (0x40dd47 / 0x40e203): the pedal that brakes in this gear is above 0.9
        // (the brake going forward, the throttle in reverse); it cuts the opposite pedal after the
        // traction flag has read it (0x40dd51 / 0x40e20d)
        let locked = if self.gear == 0 { thr } else { brk } > 0.9;
        self.brake_locked = locked; // P[0x28]: 1 at 0x40dd47 / 0x40e203, else 0 (0x40e153 / 0x40e290)
        let (thr, brk) = match (locked, self.gear) {
            (true, 0) => (thr, 0.0),
            (true, _) => (0.0, brk),
            _ => (thr, brk),
        };
        // in reverse the brake pedal drives (negative pedal)
        let pedal = if self.gear == 0 { brk } else { thr };
        let signed = if self.gear == 0 { -pedal } else { pedal };
        let (mut f, cand) = self.curve(spin.then_some(q), g, signed, self.p.acc_force, h);
        let max_rpm = self.p.max_rpm;
        // engine braking, on the stored rpm and not with the clutch in; the automatic path has no
        // over-top-speed variant
        if pedal < 0.15 && !self.clutch {
            f += self.engine_brake(vz, 13.0);
        }
        // automatic shifting runs after the force, on the new rpm candidate (0x40df13..0x40dfd9)
        if vz >= 2.0 {
            if self.gear == 0 {
                self.gear = 1;
            } else if self.gear > 1 && cand < 0.6 * max_rpm {
                self.gear -= 1;
            }
            if cand > 0.912 * max_rpm && self.gear < self.p.gear_top.len() - 1 {
                self.gear += 1;
            }
        }
        if vz <= -2.0 && brk > 0.05 {
            self.gear = 0;
        }
        // standstill; locked wheels in a forward gear skip it (0x40df8b)
        if vz.abs() < 2.0 && !(locked && self.gear != 0) {
            if brk > 0.25 && thr < 0.25 {
                self.gear = 0;
            }
            if brk < 0.25 && thr > 0.25 {
                self.gear = 1;
            }
        }
        self.clutch_rpm(cand, signed, h, inp.hold);
        f
    }

    /// §3.2 engine + manual gearbox (0x40db88, manual path 0x40e5f5..0x40e8fa) [O].
    fn engine_manual(&mut self, inp: Input, h: f32) -> f32 {
        let brk = inp.brake.clamp(0.0, 1.0);
        let (spin, q, g) = self.traction(inp.throttle.clamp(0.0, 1.0), inp.steer);
        // a full brake locks the wheels and cuts the throttle (0x40e62c)
        self.brake_locked = brk > 0.9; // P[0x28], 0x40e62c / 0x40e90a
        let thr = if brk > 0.9 { 0.0 } else { inp.throttle.clamp(0.0, 1.0) };
        let vz = self.vel.z;
        let top = self.p.gear_top[self.gear];
        // the manual gearbox gets 10 % more acc force (0x40ced0)
        let (mut f, cand) = self.curve(spin.then_some(q), g, thr, self.p.acc_force * 1.1, h);
        // a held shift key works as the clutch: no drive (0x40e7d2)
        if inp.shift_up || inp.shift_down {
            f = 0.0;
        }
        // the throttle drives in reverse too (negated by the gear after a pending shift, 0x40e7fe)
        if g == 0 {
            f = -f;
        }
        if thr < 0.15 && !self.clutch {
            // 0x40eabb: |vz| in m/s against the gear's top speed in km/h, so the over-top growth never
            // fires at real speeds [O]
            let k = if vz.abs() > top { vz.abs() / top * 13.0 } else { 13.0 };
            f += self.engine_brake(vz, k);
        }
        // service brakes, ramped in below 1 m/s (0x40e831)
        f -= vz.signum() * vz.abs().min(1.0) * brk * self.p.brake_force;
        // shifts happen when the key is released (0x40e88f / 0x40e8c9)
        let gears = self.p.gear_top.len() - 1;
        if inp.shift_down {
            self.shift_pending[1] = true;
        } else if std::mem::take(&mut self.shift_pending[1]) {
            if self.gear == 1 && vz < 5.0 {
                self.gear = 0; // reverse only below 5 m/s
            } else if self.gear > 1 {
                self.gear -= 1;
            }
        }
        if inp.shift_up {
            self.shift_pending[0] = true;
        } else if std::mem::take(&mut self.shift_pending[0]) && self.gear < gears {
            self.gear += 1;
        }
        self.clutch_rpm(cand, thr, h, inp.hold);
        f
    }

    /// One physics substep of `h` seconds: the force setup 0x40ec14 (3.3) and the car step
    /// 0x47cdf4 (3.4, 3.5), in the original's order. `Race` calls it per car and substep.
    // CLASSIC 0x40ec14 + 0x47cdf4
    #[allow(clippy::needless_range_loop)] // per-wheel arrays are indexed in parallel
    pub fn substep(&mut self, h: f32, inp: Input, w: &World) -> Telemetry {
        let p = self.p.clone();
        let m = p.mass;
        // rb+0x70: the hull segments of the world step start from here (0x481026)
        self.start = Pose { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        // ---- §3.3 forces set up per substep (0x40ec14)
        self.pedal = if !self.manual && self.gear == 0 { inp.brake } else { inp.throttle };
        let drive = self.engine(inp, h);
        let s = inp.steer.clamp(-1.0, 1.0);
        let vz = self.vel.z;
        let mut steer_f = p.turn_force * s;
        let full_steer = FULL_STEER_SPEED.get();
        if vz.abs() < full_steer {
            steer_f *= vz.abs() / full_steer;
        }
        // CLASSIC 0x40ed6d: rolling backwards reverses the steering, unless the car slides (P[0x24],
        // the previous step's flag) [O]
        if vz < 0.0 && !self.sliding {
            steer_f = -steer_f;
        }
        self.steer_smooth = (self.steer_smooth + (s - self.steer_smooth) * 0.2).clamp(-1.0, 1.0);
        // body-frame tyre forces: front wheels steer, rear wheels drive (x2 each, 0x4cf5e3);
        // the grid hold (mode 1) zeroes them (step 1, 0x47dfde)
        let tyre = if inp.hold {
            [Vec3::ZERO; 4]
        } else if self.wheelspin {
            // power slide (0x40ef50): the front gets more steering force, the rear pushes the other
            // way by a share that wobbles with the bump phase, so the tail steps out
            let b = (1.0 + (self.bump_phase * 0.033).sin()) * 0.25;
            let (front, rear) = ((b + 0.5) * steer_f, -(1.0 - b) * steer_f);
            [Vec3::new(front, 0.0, 0.0), Vec3::new(front, 0.0, 0.0), Vec3::new(rear, 0.0, drive * 2.0), Vec3::new(rear, 0.0, drive * 2.0)]
        } else {
            [Vec3::new(steer_f, 0.0, 0.0), Vec3::new(steer_f, 0.0, 0.0), Vec3::new(0.0, 0.0, drive * 2.0), Vec3::new(0.0, 0.0, drive * 2.0)]
        };
        let reverse_brakes = self.gear == 0 && !self.manual;
        let mut applied_brake = if reverse_brakes { inp.throttle } else { inp.brake }.clamp(0.0, 1.0) * p.brake_force;
        // handbrake: at least half the brake force in the grip model's brake factor (0x40dfe0) [O]
        if inp.handbrake && applied_brake < 0.5 * p.brake_force {
            applied_brake += 0.5 * p.brake_force;
        }
        // locked wheels P[0x28]: written by the engine alone (0x40dd47 / 0x40e203 / 0x40e62c); the car step only reads it, so the
        // handbrake's extra brake does not lock the wheels (#488) [O]
        let locked = self.brake_locked;
        // Gravity and downforce go into the wheels' extra-force slots (0x40ed94..0x40eef4), body
        // frame from the pose at the start of the substep: a quarter of the weight at every hub,
        // the world-vertical downforce split 0.3/0.3/0.2/0.2 FL/FR/BR/BL. Applied at the hubs
        // they make a torque about the centre of mass.
        let to_body = self.rot.transpose();
        let gravity_b = to_body * Vec3::new(0.0, -w.gravity * m, 0.0);
        let downforce_b = to_body * Vec3::new(0.0, DOWNFORCE.get() * m * vz, 0.0);
        let mut extra: [Vec3; 4] = std::array::from_fn(|i| gravity_b * 0.25 + downforce_b * if i < 2 { 0.3 } else { 0.2 });

        // ---- §3.4 step 0 (0x47ce14): the second half of the previous step, an extra half step
        // proportional to the change of v and ω since the previous call
        let (vold, wold) = (self.prev_vel, self.prev_ang);
        (self.prev_vel, self.prev_ang) = (self.vel, self.ang);
        self.rotate_move((self.ang - wold) * (0.5 * h), (self.vel - vold) * (0.5 * h));

        // ---- §3.4 step 2 (0x47d1d5): pre-pass over the wheels, once per call; the contact
        // flags and materials are the previous call's
        let n_on = self.wheel_contact.iter().filter(|&&c| c).count();
        let vz = self.vel.z;
        let mut scale = [1.0f32; 4]; // tyre-force scale s[i]
        let mut torque0 = Vec3::ZERO;
        for i in 0..4 {
            if let Some(mi) = self.wheel_mat[i] {
                let mat = &w.materials[mi];
                let pitch = (vz * 80.0 * (self.bump_phase * 0.75 + vz).sin()).clamp(-BUMP_MAX.get(), BUMP_MAX.get());
                torque0.x += mat.bumpy * pitch;
                self.bump_phase += h * 7.6;
                let roll = (vz * 140.0 * (self.bump_phase * 0.63 + vz + 0.7).cos()).clamp(-BUMP_MAX.get(), BUMP_MAX.get());
                torque0.z += mat.bumpy * roll;
                self.bump_phase += h * 8.0;
                // the turn reduction of a sliding car eases with the slide amount (10/slide, at most 1)
                scale[i] *= if self.sliding { mat.spin_turn_reduce * (10.0 / self.slide).clamp(0.0, 1.0) } else { mat.nospin_turn_reduce };
                // Rain (#744 phase 3): a floating front tyre steers less (its float of the previous step, as the
                // materials here are the previous call's); none floats in a dry race, so nothing changes there
                if i < 2 && self.wheel_float[i] > 0.0 {
                    scale[i] *= 1.0 - WATER_FLOAT_STEER.get() * self.wheel_float[i];
                }
                if self.wheelspin && self.gear > 0 && !self.clutch {
                    // wheelspin (0x47e06a, 0x47e087): less lateral grip, and the rear hubs shake
                    scale[i] *= 0.8;
                    if i >= 2 {
                        let (t, a) = (vz.min(5.0), 0.5 * self.bump_phase);
                        extra[i].x += (0.73 * (0.26 * a + 0.8).sin()).sin() * t * 500.0 + (0.11 * a + 1.6).sin() + (0.06 * a + 4.7).sin();
                    }
                }
                if self.bump_phase > BUMP_WRAP.get() {
                    self.bump_phase -= BUMP_WRAP.get();
                }
            }
            if n_on == 4 {
                // pitch: braking (L > 0) loads the front, accelerating loads the rear
                let l = ((vold.z - vz) / h * (PITCH_K0.get() - vz * PITCH_KV.get())).clamp(-PITCH_MAX.get(), PITCH_MAX.get());
                extra[i].y += match (l > 0.0, i < 2) {
                    (true, true) => -l,
                    (true, false) => 0.5 * l,
                    (false, true) => -0.5 * l,
                    (false, false) => l,
                };
                // roll in corners, with the sign of -vx for both signs of vz
                let k = if self.sliding { ROLL_K_SLIDING.get() } else { ROLL_K.get() };
                torque0.z -= k * self.vel.x * vz.abs().sqrt();
            }
        }
        // CHEAT gulliver: these torques have no lever, so they shrink with the car like the
        // levered ones (`inertia`)
        torque0 *= p.scale;

        // ---- §3.4 step 5 (0x47e1d2): three inner iterations of h/3, k = 2, 1, 0
        let hs = h / 3.0;
        let damp = self.design.damper_ref.map_or(p.damper, |r| p.damper * r / hs); // APPROX: frame-rate scaling, see SUSP_DAMP_REF_H3
        let spring = Vec3::new(0.0, -p.spring_len, 0.0);
        // the plane of each wheel's latest query hit (the local hit records of the loop)
        let mut planes: [Option<(Vec3, f32, usize)>; 4] = [None; 4];
        for k in (0..3).rev() {
            let s_w = mul_add_x87(self.rot, spring, Vec3::ZERO); // S: wheel 0's spring vector serves all four
            let mut force = Vec3::ZERO;
            let mut torque = torque0;
            for i in 0..4 {
                let mut fi = extra[i];
                // CLASSIC 0x47e302: the hub is stored as f32 (rec+0x0c), then each end is an f32 sum
                let hub_w = mul_add_x87(self.rot, p.wheels[i], self.pos);
                // the segment runs from PhySpringLength above the hub (t = 0) to as far below it
                // (t = 1); t = 0.5 is the hub and only the lower half counts as contact
                let (a, b) = (hub_w - s_w, hub_w + s_w);
                let hit = if k == 0 && self.wheel_contact[i] {
                    // third iteration, a wheel that touched in the second: re-test its plane (0x416480)
                    planes[i].and_then(|(n, d, mat)| World::plane_hit(n, d, a, b).map(|t| (t, n, mat)))
                } else {
                    w.raycast(a, b).map(|hit| {
                        planes[i] = Some((hit.normal, hit.plane_d, hit.material));
                        (hit.t, hit.normal, hit.material)
                    })
                };
                self.wheel_contact[i] = false;
                self.wheel_mat[i] = None;
                self.wheel_ground[i] = None;
                match hit {
                    None => self.wheel_ext[i] = 1.0,
                    Some((t, ..)) if t <= 0.5 => self.wheel_ext[i] = 0.5, // ground above the hub: no contact
                    Some((t, n, mat)) => {
                        let u = ((t - 0.5) * 2.0).clamp(0.0, 1.0); // 0 = fully compressed, 1 = free
                        let c = (1.0 - u).max(0.0);
                        let uprev = std::mem::replace(&mut self.wheel_ext[i], u);
                        let ny = n.y;
                        let ny3 = ny * ny * ny;
                        self.wheel_w[i] = if ny3 == 0.0 { 10000.0 } else { 1.0 / ny3 };
                        let nb = self.rot.transpose() * n; // contact normal, body frame
                        let tf = Vec3::new(scale[i] * tyre[i].x, tyre[i].y, tyre[i].z); // only x is scaled
                        // tyre force in the contact plane, weighted ny^3 * nb.y^2
                        fi += (tf - nb * tf.dot(nb)) * (ny3 * nb.y * nb.y);
                        // damper (up while compressing) and progressive spring, along body up
                        fi.y += (uprev - u) * damp + p.spring_len * p.spring_k * c * (c + 0.1) * ny * ny;
                        self.wheel_contact[i] = true;
                        self.wheel_mat[i] = Some(mat);
                        self.wheel_ground[i] = Some((a + (b - a) * t, ny));
                    }
                }
                force += fi;
                torque += (p.wheels[i] - p.com).cross(fi); // about the CoM, from the hub
            }
            self.vel += force * (hs / m);
            self.ang += torque / p.inertia() * hs;
            if self.vel.x.abs() < 0.7 && self.vel.z.abs() < 3.0 {
                self.vel.x = 0.0; // stop creep
            }
            self.rotate_move(self.ang * hs, self.vel * hs);
        }

        // ---- §3.5 grip: velocity retention per second (step 6, once per call with the full h)
        self.grip(h, applied_brake, inp.handbrake, inp.hold, w);

        // ---- §3.4 step 7 (0x47dcd7): wheel spin rates, creep stop, tyre effects
        let vz = self.vel.z;
        let (spin_a, spin_b) = if locked { (0.0, 0.0) } else { (2.0 * vz, p.gear_top[self.gear] * 6e-5 * self.rpm) };
        let rear_down = self.wheel_contact[2] || self.wheel_contact[3];
        // a wheelspin car shows the engine speed; so does one with both rear wheels in the air and
        // no shift key pending (0x47dd0f, 0x47ecdc..0x47ed35)
        let rear_spin = if self.wheelspin {
            spin_b
        } else if rear_down || self.shift_pending[0] || self.shift_pending[1] {
            spin_a
        } else if self.gear > 0 {
            spin_b
        } else {
            -spin_b
        };
        self.wheel_spin = [spin_a, rear_spin];
        if vz.abs() < 0.7 && drive.abs() < CREEP_DRIVE.get() {
            self.vel.z = if locked { 0.0 } else { vz * 0.8f32.powf(h) };
        }
        // P[0x35]: the mean over the rear wheels on a material of the limit that applies (0x47dd84..0x47de57)
        let limits: Vec<f32> = (2..4).filter_map(|i| self.wheel_mat[i]).map(|m| if self.wheelspin { w.materials[m].spin_wheel_limit } else { w.materials[m].nospin_wheel_limit }).collect();
        self.spin_limit = limits.iter().sum::<f32>() / limits.len().max(1) as f32;
        for r in 0..2 {
            self.tyre_effect[r] = None;
            let Some(mi) = self.wheel_mat[2 + r] else { continue };
            let kind = w.materials[mi].contact_anim;
            if kind == 0 {
                continue;
            }
            // the later rule wins
            if self.sliding && vz > 3.0 {
                self.tyre_effect[r] = Some((kind, (0.5 * self.slide).min(1.0)));
            }
            if self.wheelspin {
                self.tyre_effect[r] = Some((kind, (0.000_175 * self.rpm).min(1.0)));
            }
            if locked && vz > 3.0 {
                self.tyre_effect[r] = Some((kind, (0.1 * vz).min(1.0)));
            }
        }

        // the hull set for the world step, after the iterations (0x47d7c0), and cleared hit records
        // (0x481067); the passes, the resting pass and the copy follow in `collide_world`
        self.hull = self.hull_points();
        self.records = vec![None; self.hull.len()];

        Telemetry {
            kmh: self.kmh(),
            gear: self.gear,
            rpm: self.rpm,
            drive_force: drive,
            contacts: self.wheel_contact.iter().filter(|&&c| c).count(),
            sliding: self.sliding,
            wheelspin: self.wheelspin,
        }
    }

    /// Turn the body about its own axes, X then Y then Z (0x42bf84 / 0x42c030 / 0x42c0d8), move
    /// it along the turned axes (0x42bf0c..0x42bf5c) and re-express the body-frame velocity so
    /// the world velocity is unchanged (0x47cdf4 builds the same rotation from identity, "v = R v")
    /// [D: the sign convention of the original's rotations was not traced; this keeps the world
    /// velocity, the only reading under which the cars are drivable]. No orthonormalisation
    /// here: the original does that once per substep.
    fn rotate_move(&mut self, ang: Vec3, lin: Vec3) {
        let r = Mat3::from_rotation_x(ang.x) * Mat3::from_rotation_y(ang.y) * Mat3::from_rotation_z(ang.z);
        self.rot *= r;
        self.pos += self.rot * lin;
        self.vel = r.transpose() * self.vel;
    }

    /// §3.5 (0x47d68a..0x47dcd7). `hold` is the grid hold (mode 1).
    fn grip(&mut self, h: f32, applied_brake: f32, handbrake: bool, hold: bool, w: &World) {
        // the wheels with a material after the last iteration, with their 1/ny^3 weights
        let on: Vec<(&crate::world::Material, f32)> = (0..4).filter_map(|i| self.wheel_mat[i].map(|m| (&w.materials[m], self.wheel_w[i]))).collect();
        let n = on.len() as f32;
        if on.is_empty() {
            // airborne (0x47ebb3)
            self.sliding = false;
            // (#744: no water under a wheel in the air)
            (self.wheel_water, self.wheel_float) = ([0.0; 4], [0.0; 4]);
            // CLASSIC 0x47ebb3: upside down against the world (c[0xa4], set by `end_substep`) the car
            // freezes, in place of the damping below (0.001 = 0x4d7e26, 0.01 = 0x4d7e2e). The air
            // levelling (ours) is skipped too: a car on its roof is the 2 s flip reset's (0x40d854)
            if self.flip_contact {
                self.vel *= 0.001f32.powf(h);
                self.ang *= 0.01f32.powf(h);
                return;
            }
            let kv = 0.99f32.powf(h);
            self.vel.x *= kv;
            self.vel.z *= kv;
            self.ang *= 0.95f32.powf(h);
            if !self.design.air_level {
                return;
            }
            // design choice: level towards world up (AIR_LEVEL, AIR_TILT_DAMP), only the tilt beyond
            // AIR_LEVEL_FROM, so ordinary jumps fly like the original's (#375)
            let up = self.rot.y_axis;
            let axis = self.rot.transpose() * up.cross(Vec3::Y);
            let excess = up.angle_between(Vec3::Y) - AIR_LEVEL_FROM.get().to_radians();
            if excess <= 0.0 {
                return;
            }
            let lev = if axis.length_squared() > 1e-8 { axis.normalize() * excess * AIR_LEVEL.get() * h } else { Vec3::ZERO };
            let kt = AIR_TILT_DAMP.get().powf(h);
            self.ang.x = self.ang.x * kt + lev.x;
            self.ang.z = self.ang.z * kt + lev.z;
            return;
        }
        let avg = |f: fn(&crate::world::Material) -> f32| on.iter().map(|(m, _)| f(m)).sum::<f32>() / n;
        let avg_w = |f: fn(&crate::world::Material) -> f32| on.iter().map(|(m, wi)| f(m) * wi).sum::<f32>() / n;
        let g = self.p.grip;
        let sl = avg(|m| m.spin_speed_limit) * g[0];
        let rl = avg(|m| m.spin_rot_limit) * g[1];
        // Rain (#201, our design): the share of the wheels on a wet paved surface. A dry race (and a wet one off the road)
        // takes none of the wet branches below, so it runs the exact float operations of before.
        // #736: a paved wheel counts by how open its road is to the sky (`World::shelter`): under cover it grips as dry.
        // In the open each counts exactly 1.0, so the sum is the count of before, bit for bit
        let sheltered = w.wet && w.shelter_grip && !w.shelter.is_empty();
        self.wheel_open = std::array::from_fn(|i| self.wheel_ground[i].filter(|_| sheltered).map_or(1.0, |(p, _)| w.shelter.open_at(p)));
        let wet = if !w.wet {
            0.0
        } else if sheltered {
            (0..4).filter(|&i| self.wheel_mat[i].is_some_and(|m| w.materials[m].paved)).map(|i| self.wheel_open[i]).sum::<f32>() / n
        } else {
            on.iter().filter(|(m, _)| m.paved).count() as f32 / n
        };
        let (sl, rl) = if wet > 0.0 {
            let k = 1.0 - (1.0 - WET_SLIDE.get()) * wet;
            (sl * k, rl * k)
        } else {
            (sl, rl)
        };
        // Rain (#744 phase 3): the water under the wheels; a floating car (`float` > 0) slides sooner and holds less.
        // No water (a dry race, an old replay, no wheel in a puddle) runs the exact float operations of before
        let float = self.water_under(w);
        let (sl, rl) = if float > 0.0 {
            let k = 1.0 - WATER_FLOAT_GRIP.get() * float;
            (sl * k, rl * k)
        } else {
            (sl, rl)
        };
        // CHEAT greatscott (ours): a hovering car slides sooner and glides on every surface; off, no float operation of
        // before changes
        let (sl, rl) = if w.hover { (sl * HOVER_SLIDE.get(), rl * HOVER_SLIDE.get()) } else { (sl, rl) };
        // brake factor (0x47d8ee); the grid hold forces it to 0, so all horizontal speed goes (0x47d9d9)
        let bf = self.p.brake_force;
        let q = (1.1 / bf - 1.0) / 6.0;
        let vzs = self.vel.z.abs();
        let taper = if vzs >= 6.0 { 1.0 } else { (6.0 * q + 1.0) - q * vzs };
        let a = if hold { 0.0 } else { (1.0 - applied_brake * (1.0 - 0.007 * vzs) * taper).clamp(0.0, 1.0) };
        let cap = |x: f32| x.min(0.99999);
        let (xs, xn) = (cap(avg_w(|m| m.x_spin) * g[2] * a), cap(avg_w(|m| m.x_nospin) * g[2] * a));
        // CLASSIC 0x47d8aa..0x47d8e7: a hull contact in the substep before (c[0x154] != -1) scales both
        // Z bases by 0.4 (f64 0x4d7e36), i.e. vz loses a further 0.4^h: ~1.5 % of the speed per 60 fps frame
        let zk = if self.chassis_mat.is_some() { 0.4 } else { 1.0 };
        let (zs, zn) = (cap(avg(|m| m.z_spin) * zk * a), cap(avg(|m| m.z_nospin) * zk * a));
        let (rs, rn) = (cap(avg(|m| m.rot_spin) * g[3]), cap(avg(|m| m.rot_nospin) * g[3]));
        let yaw_term = self.ang.y.abs() * (self.vel.z * self.vel.z + self.vel.x * self.vel.x);
        let locked = self.brake_locked; // set by the engine (see `substep`)
        let lateral = self.vel.x.abs() - sl;
        // the handbrake (P[0x2b], set at 0x40ec8f) always slides (§3.5); reverse never does
        self.sliding = self.gear != 0 && (handbrake || lateral > 0.0 || yaw_term > rl || self.wheelspin || locked);
        if self.sliding {
            // slide amount P[0x33] (0x47db1c..0x47dc19): the last rule that applies wins
            if handbrake {
                self.slide = 0.0;
            }
            if lateral > 0.0 {
                self.slide = lateral;
            }
            if yaw_term > rl {
                self.slide = 0.001 * yaw_term;
            }
            if self.wheelspin {
                self.slide = (self.gear as f32 * 500.0 + self.rpm) * 0.0007;
            }
            if locked {
                self.slide = (self.vel.x.abs() + self.vel.z.abs()) * 0.3;
            }
        } else {
            self.slide = 0.0; // 0x47eb3b
        }
        let (x, z, r) = if self.sliding { (xs, zs, rs) } else { (xn, zn, rn) };
        // design choice: a wheel whose hit normal points down (ny < 0) gives a negative weight 1/ny^3 and
        // so a negative base for `powf`: NaN, and a car that is gone for good. The original's clamp is above only.
        let (x, z, r) = (x.max(0.0), z.max(0.0), r.max(0.0));
        if wet > 0.0 || w.hover {
            // Rain (#201): an exponent on the retention scales its rate, so `WET_BRAKE` lengthens the braking too (the brake
            // works through `a` inside `z`); greatscott's factors multiply in the same way (1.0 without it: exact).
            let rate = |k: f32| 1.0 + (k - 1.0) * wet;
            let (hl, hb) = if w.hover { (HOVER_LATERAL.get(), HOVER_BRAKE.get()) } else { (1.0, 1.0) };
            if float > 0.0 {
                // #744 phase 3: floating tyres hold sideways and brake at `1 - WATER_FLOAT_GRIP x float` of that. Only the
                // brake's share of `z` goes light: the rolling share keeps its rate (the water's drag is `water_drag`'s)
                let fl = 1.0 - WATER_FLOAT_GRIP.get() * float;
                let (hl, hb) = (h * rate(WET_LATERAL.get()) * hl, h * rate(WET_BRAKE.get()) * hb);
                let roll = cap(if self.sliding { avg(|m| m.z_spin) } else { avg(|m| m.z_nospin) } * zk).max(0.0);
                let brake = if roll > 0.0 { (z / roll).min(1.0) } else { 1.0 };
                self.vel.x *= x.powf(hl * fl);
                self.vel.z *= roll.powf(hb) * brake.powf(hb * fl);
            } else {
                self.vel.x *= x.powf(h * rate(WET_LATERAL.get()) * hl);
                self.vel.z *= z.powf(h * rate(WET_BRAKE.get()) * hb);
            }
        } else {
            self.vel.x *= x.powf(h);
            self.vel.z *= z.powf(h);
        }
        // CLASSIC 0x47dc89..0x47dcd4 / 0x47eb86..0x47ebae: ωx *and ωz* take the 0x3851b717 constant (5e-5, stored at
        // 0x47d800), only ωy takes the surface's yaw base (x87 stack traced by hand, #488) [O]
        let pitch_roll = PITCH_ROLL_DAMP.get().powf(h);
        self.ang.x *= pitch_roll;
        self.ang.y *= r.powf(h);
        self.ang.z *= pitch_roll;
        self.water_drag(h);
    }

    /// Rain (#744 phase 3): read the water under each wheel down (`wheel_water`) and how far its tyre floats on it at the
    /// car's forward speed (`wheel_float`); returns the mean float of the wheels down. All 0 without water to drag (a
    /// dry race, `World::water_drag` off, the greatscott hover).
    fn water_under(&mut self, w: &World) -> f32 {
        self.wheel_water = [0.0; 4];
        self.wheel_float = [0.0; 4];
        let Some(map) = w.water.as_deref().filter(|_| w.wet && w.water_drag && !w.hover) else { return 0.0 };
        let (mut sum, mut n) = (0.0f32, 0u32);
        let fast = smoothstep(WATER_FLOAT_SPEED_LO.get(), WATER_FLOAT_SPEED_HI.get(), self.vel.z.abs());
        for i in 0..4 {
            let Some((p, _)) = self.wheel_ground[i].filter(|_| self.wheel_mat[i].is_some()) else { continue };
            n += 1;
            let d = map.depth_at(&w.water_state, p);
            if d > 0.0 {
                self.wheel_water[i] = d;
                self.wheel_float[i] = smoothstep(WATER_FLOAT_DEPTH_LO.get(), WATER_FLOAT_DEPTH_HI.get(), d) * fast;
                sum += self.wheel_float[i];
            }
        }
        if sum > 0.0 { sum / n as f32 } else { 0.0 }
    }

    /// Rain (#744 phase 3, our design): the standing water pushes back on each wheel in it, by its depth and the square
    /// of the forward speed (`WATER_DRAG*`), never past a stop; the pushes about the centre of mass turn the car towards
    /// the wetter side. APPROX: along the car only, and only the yaw of it (no pitch).
    fn water_drag(&mut self, h: f32) {
        if self.wheel_water == [0.0; 4] {
            return;
        }
        let v = self.vel.z;
        let speed = ((v / 27.78) * (v / 27.78)).min(WATER_DRAG_SPEED_CAP.get().max(0.0));
        let (mut dv, mut yaw) = (0.0f32, 0.0f32);
        for i in 0..4 {
            let d = self.wheel_water[i];
            if d <= 0.0 {
                continue;
            }
            let a = WATER_DRAG.get() * 0.25 * d.min(WATER_DRAG_DEPTH.get()) / 0.01 * speed;
            dv += a;
            let f = Vec3::new(0.0, 0.0, -v.signum() * self.p.mass * a);
            yaw += (self.p.wheels[i] - self.p.com).cross(f).y;
        }
        self.vel.z = if v > 0.0 { (v - dv * h).max(0.0) } else { (v + dv * h).min(0.0) };
        self.ang.y += yaw / self.p.inertia().y * h;
    }

    /// Hull test points in body space: 4 corners at CoM height and the three roof points when
    /// fewer than 3 wheels touch and the driver is not an AI (0x47d7c0..0x47d7e1).
    fn hull_points(&self) -> Vec<Vec3> {
        let mut pts: Vec<Vec3> = self.p.corners.iter().map(|c| Vec3::new(c.x, self.p.com.y, c.z)).collect();
        if !self.ai_driver && self.wheel_contact.iter().filter(|&&c| c).count() < 3 {
            pts.extend([Vec3::new(0.0, 1.3, 1.0), Vec3::new(1.0, 1.3, -1.0), Vec3::new(-1.0, 1.3, -1.0)].map(|r| r * self.p.scale));
        }
        pts
    }

    /// A car posed from outside (a network car, #7) sets its hull points as its own step would (`end_substep`), so
    /// the roof points follow its wheel contacts.
    pub(crate) fn refresh_hull(&mut self) {
        self.hull = self.hull_points();
        if self.records.len() != self.hull.len() {
            self.records = vec![None; self.hull.len()];
        }
    }

    /// The hull points a prop or another car can be hit by.
    pub(crate) fn body_points(&self) -> Vec<Vec3> {
        self.hull.clone()
    }

    fn collide_body(&self) -> CollideBody<'_> {
        CollideBody { points: &self.hull, com: self.p.com, mass: self.p.mass, inertia: self.p.inertia(), scale: self.p.scale * self.p.feel, car: true }
    }

    /// One pass of the world collide `0x47f5e8` for this car (the car path, 04 §4.9.1), the hull
    /// against the track. Returns whether a hull point hit; the caller loops up to three passes
    /// with the car-car contacts in between (`Race::step`, 0x481149).
    // CLASSIC 0x47f5e8
    pub fn world_collide(&mut self, w: &World, h: f32) -> bool {
        let mut pose = Pose { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        let (mut vel, mut ang) = (self.vel, self.ang);
        let mut records = std::mem::take(&mut self.records);
        let rb = self.collide_body();
        let impact = world_collide(&rb, &mut vel, &mut ang, &mut pose, &self.start, h, &|a, b| w.raycast(a, b), &mut |k, hit, d| {
            records[k] = Some((hit.normal, (-d.dot(hit.normal) * (1.0 - hit.t)).max(0.0)));
        });
        self.records = records;
        let Some(hit) = impact else { return false };
        (self.pos, self.rot, self.vel, self.ang) = (pose.pos, pose.rot, vel, ang);
        // step 8: rb+0x72c is the nearest hit's material
        self.hit_material = Some(hit.hit.material);
        keep_hit(&mut self.world_hits, WorldHit { impulse: hit.impulse.abs(), material: hit.hit.material, metric: hit.metric, point: hit.point });
        // wall drag (ours)
        self.scraping = true;
        // a wall: steeper than the wheels take (WHEEL_MIN_NY) and not a ceiling
        self.on_wall |= (-0.5..WHEEL_MIN_NY.get()).contains(&hit.hit.normal.y);
        if hit.closing < 0.0 {
            self.impact = self.impact.max(-hit.closing);
        }
        true
    }

    /// REMASTER (#674): one pass of the car against the race's static solids (`solids`), in `Race::world_step`'s collide
    /// passes after the world collide. First the hull points swept over the substep against the solids' faces, through
    /// the world collide 0x47f5e8 itself (a solid answers like a wall of the track); when none hits, the solids' upright
    /// columns swept through the hull (a post between two hull points), the deepest one pushed out flat with the same
    /// impulse (`wall_impulse`). A hit sounds as a `Bump` of `solids::BUMP_ID` and counts as a world impact. Returns
    /// whether something hit.
    pub fn solid_collide(&mut self, solids: &Solids, h: f32) -> bool {
        if solids.is_empty() {
            return false;
        }
        let travel = (self.pos - self.start.pos).length();
        let tall = self.hull.iter().fold(0.0f32, |m, p| m.max(p.length())) + travel;
        let near = solids.near(self.pos, self.p.radius() + travel, tall);
        if near.is_empty() {
            return false;
        }
        let mut pose = Pose { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        let (mut vel, mut ang) = (self.vel, self.ang);
        let rb = self.collide_body();
        if let Some(hit) = world_collide(&rb, &mut vel, &mut ang, &mut pose, &self.start, h, &|a, b| solids.cast(&near, a, b), &mut |_, _, _| {}) {
            (self.pos, self.rot, self.vel, self.ang) = (pose.pos, pose.rot, vel, ang);
            self.solid_hit(hit.closing);
            return true;
        }
        let mut pts = Vec::new();
        for &i in &near {
            solids.columns(i, self.pos.y - tall, self.pos.y + tall, &mut pts);
        }
        let (to, to0) = (self.rot.transpose(), self.start.rot.transpose());
        // (push along u, contact point in the body frame, u)
        let mut best: Option<(f32, Vec3, Vec3)> = None;
        for &(p, r) in &pts {
            let (q0, q1) = (to0 * (p - self.start.pos), to * (p - self.pos));
            let Some((depth, n)) = self.p.hull.sweep_in(q0, q1, r, |n| n.y.abs() < SOLID_SIDE_NY) else { continue };
            if depth <= 0.0 {
                continue;
            }
            // the car leaves the column against the face's normal, flat (a solid is never a floor)
            let w = self.rot * n;
            let flat = Vec3::new(-w.x, 0.0, -w.z);
            let len = flat.length();
            if len < SOLID_MIN_FLAT {
                continue;
            }
            let push = depth / len;
            if best.is_none_or(|b| push > b.0) {
                // the point of the face (not grown by r) nearest the column point
                best = Some((push, q1 - n * (r - depth), flat / len));
            }
        }
        let Some((push, c, u)) = best else { return false };
        pose.pos += u * (push * PUSH_OUT.get());
        let closing = wall_impulse(&rb, &mut vel, &mut ang, &mut pose, c, to * u, 0.0, h);
        (self.pos, self.rot, self.vel, self.ang) = (pose.pos, pose.rot, vel, ang);
        self.solid_hit(closing);
        true
    }

    /// The bookkeeping of a solid hit with this closing speed (`solid_collide`).
    fn solid_hit(&mut self, closing: f32) {
        self.on_wall = true;
        if closing < 0.0 {
            self.impact = self.impact.max(-closing);
            note_bump(self, BUMP_ID, -BUMP_RESTITUTION.get() * closing);
        }
    }

    /// The car's resting pass `0x47eda0`, after the collide passes.
    // CLASSIC 0x47eda0
    pub fn world_post(&mut self, w: &World, h: f32) {
        let mut pose = Pose { pos: self.pos, rot: self.rot, scale: Vec3::ONE };
        let material = world_post(&self.hull, &mut self.vel, &mut pose, &self.start, h, &|a, b| w.raycast(a, b));
        self.pos = pose.pos;
        if let Some(m) = material {
            self.hit_material.get_or_insert(m);
        }
    }

    /// The world step of one substep for this car alone: up to `passes` collide passes, the
    /// resting pass, and `end_substep`. `Race` runs the same with car-car contacts in the loop.
    pub fn collide_world(&mut self, h: f32, w: &World, passes: usize) {
        for _ in 0..passes {
            if !self.world_collide(w, h) {
                break;
            }
        }
        self.world_post(w, h);
        self.end_substep();
    }

    /// The hit records go to the last-substep copy (0x4811cd) and the matrix is re-orthonormalised
    /// (0x42c180, at the end of the world step); c[0x154] takes rb+0x72c (0x4813c7, every substep:
    /// rb+0x72c is cleared only at the start of the frame, 0x4815d6); c[0xa4] is set from the frame's
    /// world touch and the substep's start matrix (0x4813a7).
    pub fn end_substep(&mut self) {
        self.hull_hits = self.records.iter().flatten().copied().collect();
        self.rot = orthonormalize(self.rot);
        self.chassis_mat = self.hit_material;
        // CLASSIC 0x4813a7: rb+0x00 or rb+0x04 (a resting-pass or collide touch this frame, which is
        // exactly when rb+0x72c is set) and up.y of the start matrix (rb+0x80) below -0.5 (f64 0x4d7f6e)
        self.flip_contact = self.hit_material.is_some() && self.start.rot.y_axis.y < -0.5;
    }
}

/// The slot update of `0x47f5e8` step 8 (0x47fd9b..0x47fede): a stronger impulse pushes slot A
/// to slot B and takes A; otherwise a larger metric takes B. The empty slots read 0 (0x4815d6),
/// so a negative metric never takes B.
fn keep_hit(slots: &mut [Option<WorldHit>; 2], new: WorldHit) {
    let [a, b] = *slots;
    if new.impulse > a.map_or(0.0, |a| a.impulse) {
        *slots = [Some(new), a];
    } else if new.metric > b.map_or(0.0, |b| b.metric) {
        slots[1] = Some(new);
    }
}

motor_tune::tunable! {
    /// The slide amount P[0xcc] above which a wheel marks the ground (0x4d3b65, 08-missing-features 8.6) [O].
    /// range: 1..30
    SKID_SLIDE: f32 = 8.0;
}

/// A skid segment is committed once the wheel is `t` metres from its start (compared as d² > t²):
/// `t = (vx² + vz² + 650) * 0.0015` from the body velocity, squared again and capped at 9
/// (0x4469ac..0x4469e5; 0x4d3b6d = 650, 0x4d3b55 = 0.0015, 0x4d3b75 = 9). Returns that t² cap.
pub fn skid_step2(vel: Vec3) -> f32 {
    let t = (vel.x * vel.x + vel.z * vel.z + 650.0) * 0.0015;
    (t * t).min(9.0)
}

impl Car {
    /// Which wheels (FL, FR, BR, BL) the skid-mark code asks to mark, before the wheel-on-ground and
    /// surface tests (CLASSIC 0x4467d5..0x446926): the rear wheels on a slide amount above `SKID_SLIDE`,
    /// wheelspin P[0x25] or locked brakes P[0x28]; the front wheels on locked brakes, or a big slide
    /// without wheelspin.
    pub fn skid_marking(&self) -> [bool; 4] {
        let slid = self.slide > SKID_SLIDE.get();
        let front = self.brake_locked || (!self.wheelspin && slid);
        let rear = self.brake_locked || self.wheelspin || slid;
        [front, front, rear, rear]
    }
}

impl Car {
    /// The bump phase rb+0x18. A replay of the original sets it at its anchors (#371): in a power slide
    /// it sets the front/rear force split and the rear-hub shake.
    pub fn bump_phase(&self) -> f32 {
        self.bump_phase
    }

    pub fn set_bump_phase(&mut self, phase: f32) {
        self.bump_phase = phase;
    }

    /// The hull points that hit the world in the last substep's collide passes as a bit mask
    /// (bit k = point k), and the smallest world normal y among them: the tracer's `hull_hits` /
    /// `hull_ny` (#266).
    pub fn hull_contacts(&self) -> (u32, Option<f32>) {
        self.records.iter().enumerate().filter_map(|(k, r)| r.map(|(n, _)| (k, n.y))).fold((0, None), |(mask, ny), (k, y)| (mask | 1 << k, Some(ny.map_or(y, |m: f32| m.min(y)))))
    }

    /// Hull point `k` in body space (P+0x540 + 12k, read when the sparks spawn, 0x446530).
    pub fn hull_point(&self, k: usize) -> Vec3 {
        self.hull.get(k).copied().unwrap_or(Vec3::ZERO)
    }
}

/// `m·v + add`, rounded to f32 once per component, as the original computes the wheel segment
/// (CLASSIC 0x47e22a spring vector, 0x47e302 hub, #373). The x87 runs at 53 bits while the sim runs
/// (05-formats "Precision"): each product of two f32s is exact in f64, the sums are rounded to f64 in
/// the order `((v.x·M[j] + v.y·M[3+j]) + v.z·M[6+j]) + add[j]` (M row k = `m` column k), and only the
/// stored result is rounded to f32 [O]. A plain f32 `m * v + add` rounds after every operation and
/// can end one ulp away, which moves the wheel ray and with it the coplanar tie at 0x416be9.
fn mul_add_x87(m: Mat3, v: Vec3, add: Vec3) -> Vec3 {
    let c = |j: usize| {
        let p = |k: usize| f64::from(v[k]) * f64::from(m.col(k)[j]);
        (((p(0) + p(1)) + p(2)) + f64::from(add[j])) as f32
    };
    Vec3::new(c(0), c(1), c(2))
}

fn orthonormalize(m: Mat3) -> Mat3 {
    let z = m.z_axis.normalize();
    let x = m.y_axis.cross(z).normalize();
    let y = z.cross(x);
    Mat3::from_cols(x, y, z)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 0x45a79a..0x45a7ef: both steering keys held is the right key alone (#415).
    #[test]
    fn steer_keys_both_held_is_right() {
        let dt = 0.02;
        let mut k = SteerKeys::default();
        assert_eq!(k.update(true, true, dt), STEER_HALF.get());
        let ramped = k.update(true, true, dt);
        assert!((ramped - (STEER_HALF.get() + dt * STEER_RAMP.get())).abs() < 1e-6);
        // right alone then both: the ramp continues
        assert!(k.update(false, true, dt) > ramped);
        assert!(k.update(true, true, dt) > ramped);
        // left then both: a fresh right press
        let mut k = SteerKeys::default();
        assert!(k.update(true, false, dt) < 0.0);
        assert_eq!(k.update(true, true, dt), STEER_HALF.get());
        assert_eq!(k.update(false, false, dt), 0.0);
    }

    fn hit(impulse: f32, metric: f32, point: usize) -> WorldHit {
        WorldHit { impulse, material: 0, metric, point }
    }

    /// 0x47e302: the sums stay at double precision until the store, so two half-ulp terms add
    /// up to one ulp where f32 arithmetic drops each of them (ties to even).
    #[test]
    fn hub_sums_round_once_like_the_x87() {
        let e = 2f32.powi(-24);
        let m = Mat3::from_cols(Vec3::X, Vec3::X, Vec3::X);
        let v = Vec3::new(1.0, e, e);
        assert_eq!((m * v).x, 1.0);
        assert_eq!(mul_add_x87(m, v, Vec3::ZERO).x, 1.0 + 2.0 * e);
        // the position joins the same unrounded sum
        assert_eq!(mul_add_x87(m, Vec3::new(e, e, 0.0), Vec3::ONE).x, 1.0 + 2.0 * e);
        assert_eq!((m * Vec3::new(e, e, 0.0) + Vec3::ONE).x, 1.0 + 2.0 * e); // e + e is exact in f32 too
        assert_eq!(mul_add_x87(m, Vec3::new(e, 0.0, e), Vec3::ONE).x, 1.0 + 2.0 * e);
    }

    #[test]
    fn slots_follow_step_8() {
        let mut c = [None; 2];
        keep_hit(&mut c, hit(10.0, 5.0, 0));
        assert_eq!(c, [Some(hit(10.0, 5.0, 0)), None]);
        // weaker impulse, larger metric: B only
        keep_hit(&mut c, hit(4.0, 20.0, 1));
        assert_eq!(c, [Some(hit(10.0, 5.0, 0)), Some(hit(4.0, 20.0, 1))]);
        // weaker on both: unchanged
        keep_hit(&mut c, hit(3.0, 7.0, 2));
        assert_eq!(c[1], Some(hit(4.0, 20.0, 1)));
        // stronger impulse: A moves to B
        keep_hit(&mut c, hit(30.0, 1.0, 3));
        assert_eq!(c, [Some(hit(30.0, 1.0, 3)), Some(hit(10.0, 5.0, 0))]);
        // a negative metric never takes an empty B
        let mut c = [None; 2];
        keep_hit(&mut c, hit(1.0, 0.0, 0));
        keep_hit(&mut c, hit(0.5, -3.0, 1));
        assert_eq!(c[1], None);
    }

    pub(crate) fn test_car() -> Car {
        let wheels = [Vec3::new(-0.8, 0.0, 1.3), Vec3::new(0.8, 0.0, 1.3), Vec3::new(0.8, 0.0, -1.3), Vec3::new(-0.8, 0.0, -1.3)];
        let p = CarParams {
            name: "test".into(),
            mass: 1000.0,
            gear_top: vec![50.0, 77.0, 121.0, 176.0, 225.0, 275.0, 330.0],
            min_rpm: 1000.0,
            max_rpm: 10000.0,
            acc_force: 5000.0,
            brake_force: 1.0,
            turn_force: 1000.0,
            com: Vec3::ZERO,
            wheels,
            corners: wheels,
            spring_len: 0.3,
            spring_k: 1000.0,
            damper: SUSP_DAMP.get(),
            grip: [1.0; 4],
            hull: Hull::from_box(Vec3::splat(-1.0), Vec3::splat(1.0)),
            scale: 1.0,
            feel: 1.0,
        };
        Car::new(p, Vec3::ZERO, Vec3::Z)
    }

    /// RIVALS (#577 phase 8): the driver's model of its car against the car itself (needs the install): a steady lock
    /// on Atlantika's grid in a Titan, as the Hard level's AI car and as the player's.
    /// #640: the driver's model of its car on a wet paved surface slides at a lower turn rate (the slide limit
    /// `WET_SLIDE` lower, the slip time about `1 / WET_LATERAL` longer); a dry one's is the exact model of before.
    #[test]
    fn wet_handling_slides_sooner() {
        let p = test_car().p;
        let mat = crate::world::Material { paved: true, ..Default::default() };
        let (dry, wet) = (p.handling(0.04, &mat.surface()), p.handling(0.04, &mat.wet_surface()));
        let k = WET_SLIDE.get() * WET_LATERAL.get();
        for v in [20.0, 40.0, 60.0] {
            let r = wet.slide_rate(v) / dry.slide_rate(v);
            assert!(r < 1.0 && (r / k - 1.0).abs() < 0.1, "v {v}: {r} vs {k}");
        }
        assert_eq!((wet.turn, wet.yaw_lag, wet.push), (dry.turn, dry.yaw_lag, dry.push));
        let dry_again = p.handling(0.04, &crate::world::Material { paved: false, ..Default::default() }.wet_surface());
        assert_eq!((dry_again.slip_time.to_bits(), dry_again.slide_speed.to_bits()), (dry.slip_time.to_bits(), dry.slide_speed.to_bits()));
    }

    #[test]
    fn handling_is_what_the_car_does() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let race = crate::session::Race::load_with(&root, 4, &[10], None, Some(1), crate::session::Difficulty::Hard).unwrap();
        let ai = race.racers[0].car.clone();
        let own = CarParams::from_config(&motor_data::fs::config(&root, "Game/car10.car").unwrap()).unwrap();
        let (dt, lock) = (1.0 / 60.0, 0.3);
        for (who, p) in [("the AI's", ai.p.clone()), ("the player's", own)] {
            let mut car = Car::new(p, ai.pos, ai.rot * Vec3::Z);
            car.ai_driver = true;
            for _ in 0..120 {
                car.step_frame(dt, Input::default(), &race.world);
            }
            car.vel.z = 45.0;
            let heading = |c: &Car| {
                let f = c.rot * Vec3::Z;
                f.x.atan2(f.z)
            };
            for _ in 0..45 {
                car.step_frame(dt, Input { steer: lock, ..Default::default() }, &race.world);
            }
            let (h0, n) = (heading(&car), 30);
            let (mut side, mut speed) = (0.0, 0.0);
            for _ in 0..n {
                car.step_frame(dt, Input { steer: lock, ..Default::default() }, &race.world);
                (side, speed) = (side + car.vel.x / n as f32, speed + car.vel.z / n as f32);
            }
            let rate = (heading(&car) - h0) / (n as f32 * dt);
            let mats: Vec<_> = car.wheel_mat.iter().flatten().map(|&m| race.world.materials[m].surface()).collect();
            assert_eq!(mats.len(), 4, "{who} car: not on its wheels");
            let m = car.p.handling(dt, &Surface::mean(mats.into_iter()).unwrap());
            assert!(!car.sliding, "{who} car slides");
            assert!((rate.abs() / (m.turn * lock) - 1.0).abs() < 0.03, "{who} car turns at {rate:.4} rad/s, the model says {:.4} ({m:?})", m.turn * lock);
            // the sideways speed after the step's keep: `slip_lag` of what swings and pushes it
            let model = (m.push * lock - rate.abs() * speed) * m.slip_lag;
            assert!((side.abs() / model.abs() - 1.0).abs() < 0.08, "{who} car: {side:.3} m/s sideways, the model says {model:.3}");
            assert!(m.slide_rate(speed) > rate.abs());
        }
    }

    /// Rain (#201): on wet asphalt a braking car keeps more of its speed and a car starts sliding at a lower sideways speed;
    /// a world that is not wet steps exactly as before. Needs the install (skipped without it).
    #[test]
    fn wet_asphalt_brakes_longer_and_slides_sooner() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let mut race = crate::session::Race::load_with(&root, 2, &[1], None, Some(1), crate::session::Difficulty::Hard).unwrap();
        let mut start = race.racers[0].car.clone();
        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            start.step_frame(dt, Input::default(), &race.world);
        }
        assert!(start.wheel_mat.iter().flatten().all(|&m| race.world.materials[m].paved), "the grid is paved");
        let brake = |race: &crate::session::Race| {
            let mut c = start.clone();
            c.vel.z = 40.0;
            for _ in 0..30 {
                c.step_frame(dt, Input { brake: 1.0, ..Default::default() }, &race.world);
            }
            c
        };
        let dry = brake(&race);
        assert_eq!(brake(&race).vel, dry.vel, "the same steps");
        race.world.wet = true;
        let wet = brake(&race);
        assert!(wet.vel.z > dry.vel.z + 0.5, "wet {} m/s after braking, dry {}", wet.vel.z, dry.vel.z);
        // between the wet and the dry slide limit (`sl`): only the wet car slides
        let limit = start.wheel_mat.iter().flatten().map(|&m| race.world.materials[m].spin_speed_limit).sum::<f32>() / 4.0 * start.p.grip[0];
        let side = |race: &crate::session::Race| {
            let mut c = start.clone();
            c.vel.x = limit * (1.0 + WET_SLIDE.get()) / 2.0;
            c.grip(dt, 0.0, false, false, &race.world);
            c.sliding
        };
        assert!(side(&race));
        race.world.wet = false;
        assert!(!side(&race));
    }

    /// #736: a wet car on road the shelter map covers brakes and slides exactly as a dry one; on open road (a map that
    /// lists nothing near it) and with the shelter grip off exactly as the wet one of before; half open in between.
    /// Needs the install (skipped without it).
    #[test]
    fn sheltered_road_grips_dry() {
        use crate::shelter::Shelter;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let mut race = crate::session::Race::load_with(&root, 2, &[1], None, Some(1), crate::session::Difficulty::Hard).unwrap();
        let mut start = race.racers[0].car.clone();
        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            start.step_frame(dt, Input::default(), &race.world);
        }
        // a hard stop with a slide in it
        let run = |race: &crate::session::Race| {
            let mut c = start.clone();
            (c.vel.z, c.vel.x) = (40.0, 9.0);
            for _ in 0..40 {
                c.step_frame(dt, Input { brake: 1.0, steer: 0.6, ..Default::default() }, &race.world);
            }
            (c.pos, c.vel, c.ang, c.rot)
        };
        // a patch round the grid at `open`, its layers a metre apart so a wheel is always within half a metre of one
        let patch = |open: f32, dx: i32| {
            let mut s = Shelter::default();
            let p = start.pos.as_ivec3();
            for x in p.x - 80..=p.x + 80 {
                for z in p.z - 80..=p.z + 80 {
                    for y in p.y - 4..=p.y + 2 {
                        s.add(x + dx, z, y as f32, open);
                    }
                }
            }
            s
        };
        race.world.shelter = Shelter::default();
        let dry = run(&race);
        race.world.wet = true;
        let wet = run(&race);
        assert_ne!(dry, wet);
        race.world.shelter = patch(0.0, 0);
        assert_eq!(run(&race), dry, "covered: the dry car's steps, bit for bit");
        race.world.shelter_grip = false;
        assert_eq!(run(&race), wet, "the shelter grip off: the wet car of before");
        race.world.shelter_grip = true;
        race.world.shelter = patch(0.0, 1000);
        assert_eq!(run(&race), wet, "the cover elsewhere: the wet car of before");
        race.world.shelter = patch(0.5, 0);
        let half = run(&race);
        let speed = |r: &(Vec3, Vec3, Vec3, Mat3)| r.1.z;
        assert!(speed(&half) < speed(&wet) && speed(&half) > speed(&dry), "half open between: {} {} {}", speed(&dry), speed(&half), speed(&wet));
    }

    /// #744 phase 3: the track 2 grid car settled on its wheels, in a wet race (needs the install: `None` without it).
    fn water_start() -> Option<(crate::session::Race, Car)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return None;
        }
        let mut race = crate::session::Race::load_with(&root, 2, &[1], None, Some(1), crate::session::Difficulty::Hard).unwrap();
        let mut start = race.racers[0].car.clone();
        for _ in 0..120 {
            start.step_frame(1.0 / 60.0, Input::default(), &race.world);
        }
        race.world.wet = true;
        race.world.water = None;
        Some((race, start))
    }

    /// #744 phase 3: a full pool `depth` deep (a flat bed at the car's ground height less `depth`) where `wet(ahead, side)`
    /// holds, in metres along and across the car `start` from its position; the rest of a 120 m square round it is dry
    /// road at the ground height, draining off its edges.
    fn pool(start: &Car, depth: f32, wet: impl Fn(f32, f32) -> bool) -> (std::sync::Arc<crate::water::WaterMap>, crate::water::WaterState) {
        let cell = 0.5;
        let y = start.wheel_ground.iter().flatten().map(|g| g.0.y).sum::<f32>() / 4.0;
        let (fwd, right) = (start.rot.z_axis, start.rot.x_axis);
        let (cx, cz) = ((start.pos.x / cell).round() as i32, (start.pos.z / cell).round() as i32);
        let mut samples = Vec::new();
        for ix in cx - 120..cx + 120 {
            for iz in cz - 120..cz + 120 {
                let d = Vec3::new((ix as f32 + 0.5) * cell, 0.0, (iz as f32 + 0.5) * cell) - Vec3::new(start.pos.x, 0.0, start.pos.z);
                samples.push((ix, iz, if wet(d.dot(fwd), d.dot(right)) { y - depth } else { y }));
            }
        }
        let map = crate::water::WaterMap::from_samples(cell, samples, |_, _| false, |_| 1.0);
        let mut s = map.empty_state(0);
        map.step(&mut s, 0.01, 10_000.0);
        (std::sync::Arc::new(map), s)
    }

    /// #744 phase 3: a car coasting through a puddle loses more speed than on the wet road; with the water drag off (an
    /// old replay) or in a dry race the map changes nothing, bit for bit.
    #[test]
    fn a_puddle_drags_the_car() {
        let Some((mut race, start)) = water_start() else { return };
        let run = |race: &crate::session::Race| {
            let mut c = start.clone();
            c.vel.z = 30.0;
            let mut wet_steps = 0;
            for _ in 0..40 {
                c.step_frame(1.0 / 60.0, Input::default(), &race.world);
                wet_steps += usize::from(c.wheel_water.iter().any(|&d| d > 0.005));
            }
            (c.pos, c.vel, c.ang, c.rot, wet_steps)
        };
        let road = run(&race);
        let dry_road = {
            race.world.wet = false;
            let r = run(&race);
            race.world.wet = true;
            r
        };
        (race.world.water, race.world.water_state) = {
            let (m, s) = pool(&start, 0.01, |a, side| (3.0..40.0).contains(&a) && side.abs() < 10.0);
            (Some(m), s)
        };
        let puddle = run(&race);
        assert!(puddle.4 > 20, "the car ran through the water: {} steps", puddle.4);
        assert!(puddle.1.z < road.1.z - 0.3, "the puddle slowed it: {} m/s, the road {}", puddle.1.z, road.1.z);
        race.world.water_drag = false;
        assert_eq!(run(&race), road, "the water drag off: the wet car of before");
        race.world.water_drag = true;
        race.world.wet = false;
        assert_eq!(run(&race), dry_road, "a dry race: the map does nothing");
    }

    /// #744 phase 3: water under the wheels of one side turns the nose towards it.
    #[test]
    fn a_puddle_on_one_side_tugs_towards_it() {
        let Some((mut race, start)) = water_start() else { return };
        let turn = |race: &crate::session::Race| {
            let mut c = start.clone();
            c.vel.z = 30.0;
            for _ in 0..30 {
                c.step_frame(1.0 / 60.0, Input::default(), &race.world);
            }
            // > 0: the nose went right of where it started
            c.rot.z_axis.dot(start.rot.x_axis)
        };
        let straight = turn(&race);
        for (sign, name) in [(-1.0f32, "left"), (1.0, "right")] {
            let (m, s) = pool(&start, 0.02, move |a, side| (3.0..40.0).contains(&a) && side * sign > 0.0 && side * sign < 10.0);
            (race.world.water, race.world.water_state) = (Some(m), s);
            let t = turn(&race);
            assert!((t - straight) * sign > 0.005, "water on the {name}: the nose {t:+.4}, without {straight:+.4}");
        }
    }

    /// #744 phase 3: fast through deep water the tyres float, so the brakes and the steering do less than on the wet road;
    /// slow, or in a film thinner than `WATER_FLOAT_DEPTH_LO`, they do not float.
    #[test]
    fn fast_in_deep_water_the_tyres_float() {
        let Some((mut race, start)) = water_start() else { return };
        let run = |race: &crate::session::Race, v: f32, inp: Input, frames: usize| {
            let mut c = start.clone();
            c.vel.z = v;
            let mut float = 0.0f32;
            for _ in 0..frames {
                c.step_frame(1.0 / 60.0, inp, &race.world);
                float = float.max(c.wheel_float.iter().copied().fold(0.0, f32::max));
            }
            (c.vel.z, c.rot.z_axis.dot(start.rot.x_axis), float)
        };
        let (brake, steer) = (Input { brake: 1.0, ..Default::default() }, Input { steer: 1.0, ..Default::default() });
        let effects = |race: &crate::session::Race| {
            let coast = run(race, 40.0, Input::default(), 12);
            let braked = run(race, 40.0, brake, 12);
            let turned = run(race, 40.0, steer, 12);
            (coast.0 - braked.0, (turned.1 - coast.1).abs(), coast.2)
        };
        let road = effects(&race);
        let (m, s) = pool(&start, 0.03, |a, side| (-5.0..60.0).contains(&a) && side.abs() < 10.0);
        (race.world.water, race.world.water_state) = (Some(m), s);
        let deep = effects(&race);
        assert!(deep.2 > 0.9, "the tyres float: {}", deep.2);
        assert!(deep.0 < road.0 * 0.9, "the brakes go light: {} m/s off, the road {}", deep.0, road.0);
        assert!(deep.1 < road.1 * 0.9, "the steering goes light: {} turned, the road {}", deep.1, road.1);
        assert_eq!(run(&race, 10.0, Input::default(), 12).2, 0.0, "slow: no float");
        let (m, s) = pool(&start, 0.0025, |a, side| (-5.0..60.0).contains(&a) && side.abs() < 10.0);
        (race.world.water, race.world.water_state) = (Some(m), s);
        assert_eq!(run(&race, 40.0, Input::default(), 12).2, 0.0, "a film: no float");
    }

    #[test]
    fn gulliver_scale_keeps_the_rest_and_comes_back() {
        let p = test_car().p;
        let small = p.scaled(0.2, 0.6);
        assert!((small.rest_ext(15.81) - p.rest_ext(15.81)).abs() < 1e-5);
        assert!((small.rest_ground(15.81) - 0.2 * p.rest_ground(15.81)).abs() < 1e-5);
        assert!((small.ride_height() - 0.2 * p.ride_height()).abs() < 1e-6);
        assert!((small.inertia() - inertia_base() * 0.12).abs().max_element() < 1e-2);
        // a point inside the full hull is inside the small one at 0.2 of the way
        let inside = Vec3::new(0.5, 0.5, -0.5);
        assert!(p.hull.exit(inside, Vec3::Y).is_some() && small.hull.exit(inside * 0.2, Vec3::Y).is_some());
        assert!(small.hull.exit(inside * 0.2 + Vec3::Y * 0.3, Vec3::Y).is_none());
        let back = small.scaled(1.0, 1.0);
        assert!((back.wheels[0] - p.wheels[0]).length() < 1e-6 && (back.spring_k - p.spring_k).abs() < 1e-3);
        assert_eq!((back.scale, back.feel), (1.0, 1.0));
    }

    #[test]
    fn skid_marking_is_the_original_rule() {
        let mut c = test_car();
        for bits in 0..8u32 {
            (c.brake_locked, c.wheelspin, c.slide) = (bits & 1 != 0, bits & 2 != 0, if bits & 4 != 0 { 9.0 } else { 8.0 });
            let slid = c.slide > 8.0;
            let (front, rear) = (c.brake_locked || (!c.wheelspin && slid), c.brake_locked || c.wheelspin || slid);
            assert_eq!(c.skid_marking(), [front, front, rear, rear], "bits {bits}");
        }
    }

    #[test]
    fn ai_torque_curve_dies_at_the_gear_top() {
        // 0x40e2b4 against 0x40e42a (#378): at the top of the gear the AI arm has run out of torque,
        // the human arm still pulls; well below the top the two are close
        let mut c = test_car();
        c.gear = c.p.gear_top.len() - 1;
        let top = c.p.gear_top[c.gear];
        let force = |c: &mut Car, ai: bool, kmh: f32| {
            c.ai_driver = ai;
            c.vel.z = kmh / 3.6;
            c.curve(None, c.gear, 1.0, c.p.acc_force, 0.01).0
        };
        let (hu, ai) = (force(&mut c, false, top), force(&mut c, true, top));
        assert!(hu > 0.0 && ai < 0.1 * hu, "human {hu}, AI {ai}");
        let (hu, ai) = (force(&mut c, false, 0.5 * top), force(&mut c, true, 0.5 * top));
        assert!((ai - hu).abs() < 0.3 * hu.abs(), "human {hu}, AI {ai}");
    }

    #[test]
    fn wheelspin_flag_has_hysteresis_and_skips_ai() {
        let mut c = test_car();
        // 1st gear, standstill, 8000 rpm: Q = 8 * 400 = 3200
        c.rpm = 8000.0;
        c.spin_limit = 3000.0;
        assert!(c.traction(1.0, 0.0).0);
        // 7000 rpm: Q = 2800 starts nothing at the gripping limit, but keeps spinning under the spinning one
        c.rpm = 7000.0;
        assert!(!c.traction(1.0, 0.0).0);
        c.spin_limit = 2000.0;
        assert!(c.traction(1.0, 0.0).0);
        // no throttle, or the clutch in: no wheelspin flag
        assert!(!c.traction(0.05, 0.0).0);
        c.clutch = true;
        assert!(c.traction(1.0, 0.0).0 && !c.wheelspin);
        // AI cars never spin
        c.clutch = false;
        c.ai_driver = true;
        assert!(!c.traction(1.0, 0.0).0 && !c.wheelspin);
        // 4th gear has no torque entry
        c.ai_driver = false;
        c.gear = 4;
        assert!(!c.traction(1.0, 0.0).0);
    }

    #[test]
    fn spin_law_follows_the_formula() {
        let mut c = test_car();
        c.rpm = 6000.0;
        c.spin_limit = 2000.0;
        let (spin, q, g) = c.traction(1.0, 0.0);
        assert!(spin && g == 1);
        let h = 0.02;
        let (f, cand) = c.curve(Some(q), g, 1.0, 5000.0, h);
        let want = 0.625f32.powf(h) * (6000.0 + h * 27.5 * (80.0 + 0.02 * (q - 2000.0)));
        assert!((cand - want).abs() < 1e-2, "{cand} vs {want}");
        let x = 5.0f32;
        let want_f = 0.7 * 2000.0 / (0.0005 * q * q) * (x.sqrt() - 2.0 / (9.7 - x)) * 5000.0 + 10.0 * 300.0;
        assert!((f - want_f).abs() < 1.0, "{f} vs {want_f}");
        // the cap keeps the singularity near 10 700 rpm finite
        c.rpm = 10700.0;
        assert!(c.curve(Some(q), g, 1.0, 5000.0, h).0.abs() < 1e6);
    }

    #[test]
    fn clutch_commits_or_free_revs() {
        let mut c = test_car();
        c.rpm = 5000.0;
        // rear wheel down, no key: the candidate is committed
        c.wheel_contact = [false, false, true, false];
        c.clutch_rpm(3000.0, 1.0, 0.02, false);
        assert!(!c.clutch && c.rpm == 3000.0);
        // grid hold, a pending shift key, or both rear wheels airborne: free revs
        for (contact, pending, hold) in [(true, false, true), (true, true, false), (false, false, false)] {
            let mut c = test_car();
            c.rpm = 5000.0;
            c.wheel_contact = [false, false, contact, false];
            c.shift_pending[0] = pending;
            c.clutch_rpm(3000.0, 1.0, 0.02, hold);
            assert!(c.clutch);
            assert!((c.rpm - (5000.0 + 25.0 * 0.02 * 800.0)).abs() < 1e-2, "{}", c.rpm);
            c.clutch_rpm(3000.0, 0.0, 0.02, hold);
            assert!((c.rpm - (5400.0 - 6000.0 * 0.02)).abs() < 1e-2);
        }
        // never below the idle speed
        let mut c = test_car();
        c.rpm = 1010.0;
        c.clutch_rpm(3000.0, 0.0, 0.02, true);
        assert_eq!(c.rpm, 1000.0);
    }

    #[test]
    fn strength_and_spark_id() {
        let mats = [Material { spark_anim: 1, ..Default::default() }];
        assert!((hit(1.0, 10.0, 0).strength() - 0.3).abs() < 1e-6);
        assert_eq!(hit(1.0, 100.0, 0).strength(), 1.0);
        assert_eq!(hit(1.0, 10.0, 0).spark_anim(&mats), 1);
        // moving backwards clears the id (0x481442)
        assert_eq!(hit(1.0, -10.0, 0).spark_anim(&mats), 0);
    }

    #[test]
    fn pedals_brake_ramp() {
        let mut p = Pedals::default();
        // before the green light the brake waits
        assert_eq!(p.update(1.0, 1.0, false, 0.016), (1.0, 0.0));
        let (_, b0) = p.update(0.0, 1.0, true, 0.016);
        assert_eq!(b0, 0.7);
        let mut t = 0.0f32;
        let mut b = b0;
        while b < 1.0 {
            t += 1.0 / 60.0;
            b = p.update(0.0, 1.0, true, 1.0 / 60.0).1;
            assert!(t < 1.0);
        }
        // 0.7 + 0.5 t = 1 at t = 0.6 s
        assert!((t - 0.6).abs() < 0.02, "full after {t}");
        assert_eq!(p.update(0.0, 1.0, true, 0.016).1, 1.0);
        // release, then a new press starts again at 0.7
        assert_eq!(p.update(0.0, 0.0, true, 0.016).1, 0.0);
        assert_eq!(p.update(0.0, 1.0, true, 0.016).1, 0.7);
    }

    #[test]
    fn pedals_analog_gain() {
        let mut p = Pedals::default();
        let (t, b) = p.update(0.5, 0.5, true, 0.016);
        assert!((t - 0.55).abs() < 1e-6 && (b - 0.55).abs() < 1e-6);
        let (t, b) = p.update(0.95, 0.95, true, 0.016);
        assert_eq!((t, b), (1.0, 1.0));
        // a throttle key (1) stays 1
        assert_eq!(p.update(1.0, 0.0, true, 0.016), (1.0, 0.0));
    }

    /// The first frames of the original's key brake (trace p5manual2, track 8, ASC, rows 1065..1084): each row's frame time
    /// and the brake value the original recorded.
    #[test]
    fn pedals_match_original_trace() {
        let rec: [(f32, f32); 20] = [(0.0161264, 0.7), (0.0170119, 0.708506), (0.0158391, 0.716425), (0.0176414, 0.725246), (0.016281, 0.733387), (0.0162578, 0.741516), (0.0148716, 0.748951), (0.0183644, 0.758134), (0.0170126, 0.76664), (0.0166607, 0.77497), (0.0168656, 0.783403), (0.0170635, 0.791935), (0.0155011, 0.799685), (0.016687, 0.808029), (0.0166479, 0.816353), (0.0166905, 0.824698), (0.016759, 0.833077), (0.0166222, 0.841389), (0.0167673, 0.849772), (0.0163205, 0.857933)];
        let mut p = Pedals::default();
        for (k, &(dt, want)) in rec.iter().enumerate() {
            let got = p.update(0.0, 1.0, true, dt).1;
            assert!((got - want).abs() < 2e-5, "frame {k}: {got} vs {want}");
        }
    }
}
