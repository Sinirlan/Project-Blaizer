//! Network cars (#7, our design; the original's DirectPlay protocol is not reused): every game simulates only its own
//! car and poses the other players' cars from the state samples their owners send. A `NetCar` keeps a few samples of
//! one car and gives its pose at any time of the shared race clock (`Race::net_clock_ms`):
//! - between two samples it interpolates; after the newest it extrapolates with the sample's velocity and angular
//!   velocity (dead reckoning) up to `NET_MAX_PREDICT`, and holds still past that (the original's `/maxpredict`, patch 1.3);
//! - a new sample that disagrees with the shown pose does not jump the car: the error is blended away over `NET_BLEND`;
//! - a respawn of the owner's car (its counter changes) or an error of `SNAP_M` or more snaps instead, and a respawn
//!   lets the car pass through others for `NET_GHOST_AFTER_RESPAWN`;
//! - a car that is not heard from (no sample, or none newer than `NET_MAX_PREDICT`) passes through the others too;
//! - a car in the air in its newest two samples falls under gravity while it is extrapolated, and `Race::pose_net` lifts
//!   one whose tyres went under the road (`sunk_by`): no network car sinks into the road after a jump (#710).
//!
//! `Race` poses its network cars itself every substep (`session.rs`); the caller only `push`es what arrives.

use std::collections::VecDeque;

use glam::{Mat3, Quat, Vec3};
use motor_data::mde::CarState;

use crate::car::CarParams;
use crate::session::Racer;
use crate::world::{Material, World};

motor_tune::tunable! {
    /// How far past its newest sample a network car is extrapolated (the original's `/maxpredict`). Past it the car
    /// holds still until the next sample arrives.
    /// range: 0..2
    /// unit: s
    /// area: Multiplayer/Network cars
    pub NET_MAX_PREDICT: f32 = 0.5;
    /// How long a network car takes to blend away the error a new sample shows against where it was drawn.
    /// range: 0..1
    /// unit: s
    /// area: Multiplayer/Network cars
    pub NET_BLEND: f32 = 0.1;
    /// How often a game sends its own car's sample.
    /// range: 5..60
    /// unit: Hz
    /// area: Multiplayer/Network cars
    pub NET_SEND_HZ: f32 = 30.0;
    /// How long a tap of the horn key stays on in the car's samples, so that at least one send carries it.
    /// range: 0.03..1
    /// unit: s
    /// area: Multiplayer/Network cars
    pub HORN_LATCH: f32 = 0.1;
    /// Ping above which a player's car passes through the others instead of hitting them. It also applies when this
    /// game's own ping is above it; the car hits again once the ping is below 80 % of this.
    /// range: 50..1000
    /// unit: ms
    /// area: Multiplayer/Network cars
    pub NET_GHOST_PING: f32 = 250.0;
    /// How long a car passes through the others after a respawn.
    /// range: 0..5
    /// unit: s
    /// area: Multiplayer/Network cars
    pub NET_GHOST_AFTER_RESPAWN: f32 = 2.0;
    /// How far above a wheel's bottom a network car looks for the road: a car whose tyres are lower than the road
    /// there (it was extrapolated into the ground after a jump) is lifted onto it. 0 switches the lift off.
    /// range: 0..5
    /// unit: m
    /// area: Multiplayer/Network cars
    pub NET_SINK_REACH: f32 = 2.0;
    /// How much of gravity pulls on a network car whose last sample had no wheel on the ground while it is
    /// extrapolated (1 = all of it, 0 = a straight line as before).
    /// range: 0..1
    /// area: Multiplayer/Network cars
    pub NET_AIR_GRAVITY: f32 = 1.0;
}

/// A correction of this size or more is a jump, not an error: the car snaps (the same 5 m as `demo::drive_remote`).
pub const SNAP_M: f32 = 5.0;

/// Less than this deeper under the road than the newest sample was is no sinking (the 4-bit springs, the tilt).
const SINK_TOL: f32 = 0.03;
/// From `SINK_TOL` to this the lift grows from nothing to the whole depth (no jump when a car starts to sink).
const SINK_FULL: f32 = 0.2;

/// `CarState::flags` bits 5-8: a wheel touches the ground (`demo::apply_remote`).
const WHEELS_DOWN: u16 = 32 | 64 | 128 | 256;

/// Samples kept per car: enough to interpolate through jitter.
const BUFFER: usize = 8;

/// One car's state as its owner sends it. The byte layout is `motor-net`'s (phase 2 of #7), not this crate's.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NetSample {
    /// pose (the model origin), springs, steering, wheel spin, rpm, gear, tyre effects, sparks and flags
    pub state: CarState,
    /// linear velocity, world frame (m/s)
    pub vel: Vec3,
    /// angular velocity, world frame (rad/s)
    pub ang: Vec3,
    /// the owner's `Race::net_clock_ms` when the sample was taken
    pub clock_ms: f64,
    /// the owner's respawn counter (`Racer::respawns`): a change is a teleport
    pub respawns: u32,
    /// the owner's lap (`Progress::lap`), keys passed in order on it (`Progress::keys`) and finish time
    pub lap: u32,
    pub keys: u32,
    pub finished_ms: Option<u32>,
}

/// A live car as a sample (the send side).
pub fn pack(r: &Racer, clock_ms: f64, materials: &[Material]) -> NetSample {
    let car = &r.car;
    NetSample {
        state: crate::demo::car_state(car, r.brake, materials),
        vel: car.rot * car.vel,
        ang: car.rot * car.ang,
        clock_ms,
        respawns: r.respawns,
        lap: r.progress.lap,
        keys: r.progress.keys(),
        finished_ms: r.progress.finished_ms,
    }
}

/// Where a network car is drawn and collides at one time (`NetCar::pose_at`).
#[derive(Debug, Clone, Copy)]
pub struct NetPose {
    /// physics origin, as `Car::pos`
    pub pos: Vec3,
    pub rot: Mat3,
    /// world frame; zero while the car holds
    pub vel: Vec3,
    pub ang: Vec3,
    /// the springs, engine, effects and flags of the sample the pose comes from
    pub state: CarState,
    /// past `NET_MAX_PREDICT` from the newest sample: the car stands still
    pub held: bool,
}

/// A sample with its pose decoded once.
#[derive(Debug, Clone, Copy)]
struct Key {
    s: NetSample,
    pos: Vec3,
    rot: Quat,
}

/// The error being blended away: shown minus the motion, from time `from`.
#[derive(Debug, Clone, Copy)]
struct Blend {
    pos: Vec3,
    rot: Quat,
    from: f64,
}

/// The motion of the samples at one time, before the blend.
struct Raw {
    pos: Vec3,
    rot: Quat,
    vel: Vec3,
    ang: Vec3,
    held: bool,
    /// the sample whose state goes with it
    key: usize,
}

/// One network car's samples and its blend.
#[derive(Debug, Clone)]
pub struct NetCar {
    /// the car's ride height: the samples carry the model origin
    ride: f32,
    buf: VecDeque<Key>,
    err: Option<Blend>,
    /// the latest pose given out: time, position, rotation
    shown: Option<(f64, Vec3, Quat)>,
    ghost_until_ms: f64,
    /// the caller's pass-through (a player away, out or above `NET_GHOST_PING`: `netplay::NetPlayer::race_frame`)
    pub ghost: bool,
    /// the race's gravity (m/s²) for a car in the air; 0 extrapolates in a straight line (`Race::pose_net` sets it)
    pub gravity: f32,
    touching: bool,
    /// counters for `netsim`: snaps, samples dropped as out of order, poses given out and those that held
    pub snaps: u32,
    pub dropped: u32,
    pub poses: u32,
    pub held_poses: u32,
    /// horn presses heard so far (flags bit 1 going on between two samples, #560): the game plays one horn per step.
    /// Counted on arrival, so a press the poses skip over is not lost
    pub honks: u32,
}

impl NetCar {
    pub fn new(ride: f32) -> NetCar {
        NetCar { ride, buf: VecDeque::with_capacity(BUFFER + 1), err: None, shown: None, ghost_until_ms: f64::NEG_INFINITY, ghost: false, gravity: 0.0, touching: false, snaps: 0, dropped: 0, poses: 0, held_poses: 0, honks: 0 }
    }

    /// Start again with no samples (#578: a new driver in a weekly run's seat, or a best-lap ghost's next lap): no
    /// blend from the old pose, no respawn mark; the horn count carries on (the game compares counts).
    pub fn restart(&mut self) {
        *self = NetCar { honks: self.honks, ..NetCar::new(self.ride) };
    }

    /// A sample arrived. One no newer than the newest is dropped (a duplicate or a late packet).
    pub fn push(&mut self, s: NetSample) {
        if self.buf.back().is_some_and(|k| s.clock_ms <= k.s.clock_ms) {
            self.dropped += 1;
            return;
        }
        let respawned = self.buf.back().is_some_and(|k| k.s.respawns != s.respawns);
        if s.state.flags & 2 != 0 && self.buf.back().is_none_or(|k| k.s.state.flags & 2 == 0) {
            self.honks += 1;
        }
        let p = crate::demo::pose(&s.state, s.clock_ms, 0.0, self.ride);
        self.buf.push_back(Key { s, pos: p.pos, rot: Quat::from_mat3(&p.rot).normalize() });
        if self.buf.len() > BUFFER {
            self.buf.pop_front();
        }
        if respawned {
            self.ghost_until_ms = s.clock_ms + f64::from(NET_GHOST_AFTER_RESPAWN.get()) * 1000.0;
        }
        // the shown car against the new motion at the same time: blend that away, or snap
        let Some((t, pos, rot)) = self.shown else { return };
        let Some(raw) = self.raw(t) else { return };
        let dp = pos - raw.pos;
        if respawned || dp.length() >= SNAP_M {
            self.err = None;
            self.snaps += 1;
        } else {
            self.err = Some(Blend { pos: dp, rot: (rot * raw.rot.inverse()).normalize(), from: t });
        }
    }

    /// The pose at net time `t` (ms), blend included; `None` before the first sample.
    pub fn pose_at(&mut self, t: f64) -> Option<NetPose> {
        let raw = self.raw(t)?;
        let (mut pos, mut rot) = (raw.pos, raw.rot);
        if let Some(e) = self.err {
            let span = f64::from(NET_BLEND.get()) * 1000.0;
            let w = if span > 0.0 { (1.0 - (t - e.from) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
            if w > 0.0 {
                pos += e.pos * w;
                rot = (Quat::IDENTITY.slerp(e.rot, w) * rot).normalize();
            } else if t >= e.from {
                self.err = None;
            }
        }
        self.shown = Some((t, pos, rot));
        self.poses += 1;
        self.held_poses += u32::from(raw.held);
        Some(NetPose { pos, rot: Mat3::from_quat(rot), vel: raw.vel, ang: raw.ang, state: self.buf[raw.key].s.state, held: raw.held })
    }

    fn raw(&self, t: f64) -> Option<Raw> {
        let n = self.buf.len();
        let newest = self.buf.back()?;
        if t >= newest.s.clock_ms {
            let ahead = ((t - newest.s.clock_ms) / 1000.0) as f32;
            let max = NET_MAX_PREDICT.get().max(0.0);
            let held = ahead > max;
            let dt = ahead.min(max);
            // a turning car's path bends with it: the velocity turns at the yaw rate (about the world's up only, so a car
            // tumbling in the air still flies straight), the step at the midpoint's heading
            let yaw = newest.s.ang.y;
            let mut pos = newest.pos + Quat::from_rotation_y(yaw * dt * 0.5) * newest.s.vel * dt;
            let mut vel = Quat::from_rotation_y(yaw * dt) * newest.s.vel;
            // design choice: a car with no wheel on the ground in its last samples falls on a parabola. A straight line
            // carried it into the road after a jump (the sample shows the fall speed, the car is drawn a ping later)
            let g = self.gravity * NET_AIR_GRAVITY.get().clamp(0.0, 1.0);
            // two samples in a row, so that a bump that lifts the wheels for one tick is no flight
            let air = |k: &Key| k.s.state.flags & WHEELS_DOWN == 0;
            if g > 0.0 && air(newest) && n >= 2 && air(&self.buf[n - 2]) {
                pos.y -= 0.5 * g * dt * dt;
                vel.y -= g * dt;
            }
            let ang = if held { Vec3::ZERO } else { newest.s.ang };
            if held {
                vel = Vec3::ZERO;
            }
            let rot = (Quat::from_scaled_axis(newest.s.ang * dt) * newest.rot).normalize();
            return Some(Raw { pos, rot, vel, ang, held, key: n - 1 });
        }
        // before the newest sample (jitter, a clock that runs early): between the two around `t`
        let Some(i) = self.buf.iter().rposition(|k| k.s.clock_ms <= t) else {
            let k = &self.buf[0];
            return Some(Raw { pos: k.pos, rot: k.rot, vel: k.s.vel, ang: k.s.ang, held: false, key: 0 });
        };
        let (a, b) = (&self.buf[i], &self.buf[i + 1]);
        let f = ((t - a.s.clock_ms) / (b.s.clock_ms - a.s.clock_ms)).clamp(0.0, 1.0) as f32;
        Some(Raw { pos: a.pos.lerp(b.pos, f), rot: a.rot.slerp(b.rot, f).normalize(), vel: a.s.vel.lerp(b.s.vel, f), ang: a.s.ang.lerp(b.s.ang, f), held: false, key: i })
    }

    /// The shown pose was moved up by `dy` (the ground clamp, `sunk_by`): the next sample's error is measured from
    /// where the car is drawn, not from under the road.
    pub fn lift(&mut self, dy: f32) {
        if let Some((_, pos, _)) = self.shown.as_mut() {
            pos.y += dy;
        }
    }

    /// The newest sample's pose as the owner's car stood: physics origin, rotation, spring extensions.
    pub fn newest_pose(&self) -> Option<(Vec3, Mat3, [f32; 4])> {
        let k = self.buf.back()?;
        Some((k.pos, Mat3::from_quat(k.rot), k.s.state.spring))
    }

    /// The newest sample.
    pub fn latest(&self) -> Option<&NetSample> {
        self.buf.back().map(|k| &k.s)
    }

    /// The latest pose given out by `pose_at`: net time, position (physics origin), rotation.
    pub fn shown(&self) -> Option<(f64, Vec3, Quat)> {
        self.shown
    }

    /// Whether the car passes through the others at net time `t`: the caller's ghost, just after a respawn, or a car
    /// that is not heard from (#7 phase 6c, design choice: no sample yet, or the newest is older than
    /// `NET_MAX_PREDICT`, so the car is a guess that stands still; hitting it would be hitting nothing).
    pub fn ghosted(&self, t: f64) -> bool {
        self.ghost || t < self.ghost_until_ms || self.silent(t)
    }

    /// No sample, or none newer than `NET_MAX_PREDICT` before `t`.
    pub fn silent(&self, t: f64) -> bool {
        self.buf.back().is_none_or(|k| t - k.s.clock_ms > f64::from(NET_MAX_PREDICT.get().max(0.0)) * 1000.0)
    }

    /// Whether the local car touched this one in the latest step.
    pub fn touching(&self) -> bool {
        self.touching
    }

    pub(crate) fn set_touching(&mut self, on: bool) {
        self.touching = on;
    }
}

/// How far the lowest tyre of a car posed at `pos` / `rot` with springs `ext` is below the road (m, 0 when none is):
/// a tyre's bottom is its hub plus the spring vector times the extension (the segment of the wheel query in
/// `Car::substep`, 0x47e302), looked for the road from `reach` above it. Only floors count (normal up). The car lifted
/// by this much has no tyre under the road [design choice, network cars only]. The ray query's skin puts a hit up to
/// 0.08 m above a tyre that rests on the road (owners' resting cars read 0.078 m [O, netsim]), more on a slope, so a
/// car is judged by how much deeper it is than its newest sample (`NetCar::newest_pose`), see `Race::pose_net`.
pub fn sunk_by(p: &CarParams, pos: Vec3, rot: Mat3, ext: [f32; 4], w: &World, reach: f32) -> f32 {
    if reach <= 0.0 {
        return 0.0;
    }
    let spring = rot * Vec3::new(0.0, -p.spring_len, 0.0);
    (0..4)
        .filter_map(|i| {
            let bottom = rot * p.wheels[i] + pos + spring * ext[i];
            let hit = w.raycast(bottom + Vec3::Y * reach, bottom).filter(|h| h.normal.y > 0.5)?;
            Some(hit.point.y - bottom.y)
        })
        .fold(0.0, f32::max)
}

/// How far to lift a car that is `d` deeper under the road than its newest sample was: nothing for `SINK_TOL`, all of
/// `d` from `SINK_FULL`, a smooth ramp between (a jump of the lift would show as jitter).
pub fn lift_for(d: f32) -> f32 {
    let x = ((d - SINK_TOL) / (SINK_FULL - SINK_TOL)).clamp(0.0, 1.0);
    (d - SINK_TOL).max(0.0) + SINK_TOL * x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample of a car at `pos` (physics origin with ride 0) heading +z, moving with `vel`.
    fn sample(t: f64, pos: Vec3, vel: Vec3, respawns: u32) -> NetSample {
        let state = CarState { pos: pos.to_array(), ..Default::default() };
        NetSample { state, vel, clock_ms: t, respawns, ..Default::default() }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-3
    }

    #[test]
    fn extrapolates_straight_motion() {
        let mut c = NetCar::new(0.0);
        assert!(c.pose_at(0.0).is_none(), "nothing before the first sample");
        let v = Vec3::new(0.0, 0.0, 30.0);
        c.push(sample(1000.0, Vec3::ZERO, v, 0));
        let p = c.pose_at(1200.0).unwrap();
        assert!(close(p.pos, Vec3::new(0.0, 0.0, 6.0)), "{:?}", p.pos);
        assert!(!p.held);
        assert_eq!(p.vel, v);
    }

    /// One horn press is one honk however many samples carry it; a late sample does not count (#560).
    #[test]
    fn counts_horn_presses() {
        let mut c = NetCar::new(0.0);
        let horn = |t: f64, on: bool| {
            let mut s = sample(t, Vec3::ZERO, Vec3::ZERO, 0);
            s.state.flags = (on as u16) << 1;
            s
        };
        for (t, on) in [(0.0, false), (33.0, true), (66.0, true), (50.0, false), (100.0, false), (133.0, true)] {
            c.push(horn(t, on));
        }
        assert_eq!(c.honks, 2);
    }

    /// The pack side sets bit 1 from `Car::horn` (#560).
    #[test]
    fn packs_the_horn() {
        let mut car = crate::car::tests::test_car();
        assert_eq!(crate::demo::car_state(&car, 0.0, &[]).flags & 2, 0);
        car.horn = true;
        assert_eq!(crate::demo::car_state(&car, 0.0, &[]).flags & 2, 2);
    }

    #[test]
    fn turns_with_its_angular_velocity() {
        let mut c = NetCar::new(0.0);
        let mut s = sample(0.0, Vec3::ZERO, Vec3::ZERO, 0);
        s.ang = Vec3::new(0.0, 1.0, 0.0);
        c.push(s);
        let p = c.pose_at(250.0).unwrap();
        let want = Mat3::from_rotation_y(0.25);
        assert!(p.rot.z_axis.distance(want.z_axis) < 1e-4, "{:?}", p.rot);
    }

    #[test]
    fn holds_after_max_predict() {
        let mut c = NetCar::new(0.0);
        c.push(sample(0.0, Vec3::ZERO, Vec3::Z * 10.0, 0));
        let max = NET_MAX_PREDICT.get();
        let p = c.pose_at(f64::from(max) * 1000.0 + 500.0).unwrap();
        assert!(p.held);
        assert!(close(p.pos, Vec3::Z * 10.0 * max));
        assert_eq!(p.vel, Vec3::ZERO);
    }

    #[test]
    fn blends_a_correction_away() {
        let mut c = NetCar::new(0.0);
        c.push(sample(0.0, Vec3::ZERO, Vec3::ZERO, 0));
        c.pose_at(100.0);
        // the owner was 1 m further than we thought
        c.push(sample(50.0, Vec3::X, Vec3::ZERO, 0));
        let p = c.pose_at(100.0).unwrap();
        assert!(close(p.pos, Vec3::ZERO), "no jump: {:?}", p.pos);
        let half = f64::from(NET_BLEND.get()) * 500.0;
        let p = c.pose_at(100.0 + half).unwrap();
        assert!(close(p.pos, Vec3::X * 0.5), "half way: {:?}", p.pos);
        let p = c.pose_at(100.0 + 2.0 * half + 1.0).unwrap();
        assert!(close(p.pos, Vec3::X), "blended: {:?}", p.pos);
        assert_eq!(c.snaps, 0);
    }

    #[test]
    fn snaps_on_a_jump_and_on_a_respawn() {
        let mut c = NetCar::new(0.0);
        c.push(sample(0.0, Vec3::ZERO, Vec3::ZERO, 0));
        c.pose_at(30.0);
        c.push(sample(20.0, Vec3::X * 6.0, Vec3::ZERO, 0));
        assert!(close(c.pose_at(30.0).unwrap().pos, Vec3::X * 6.0));
        assert!(!c.ghosted(30.0), "a jump is no respawn");
        c.push(sample(40.0, Vec3::X * 7.0, Vec3::ZERO, 1));
        assert!(close(c.pose_at(50.0).unwrap().pos, Vec3::X * 7.0));
        assert_eq!(c.snaps, 2);
        assert!(c.ghosted(50.0), "ghost after a respawn");
        // the respawn's ghost time is over (the car is heard from, else it would be ghosted for being silent)
        let later = 40.0 + f64::from(NET_GHOST_AFTER_RESPAWN.get()) * 1000.0 + 1.0;
        c.push(sample(later - 10.0, Vec3::X * 7.0, Vec3::ZERO, 1));
        assert!(!c.ghosted(later));
    }

    #[test]
    fn a_car_not_heard_from_passes_through() {
        let mut c = NetCar::new(0.0);
        assert!(c.ghosted(0.0), "no sample yet");
        c.push(sample(1000.0, Vec3::ZERO, Vec3::ZERO, 0));
        let max = f64::from(NET_MAX_PREDICT.get()) * 1000.0;
        assert!(!c.ghosted(1000.0 + max), "a guess within max-predict is a car");
        assert!(c.ghosted(1000.0 + max + 1.0), "past it nobody knows where it is");
        c.push(sample(1000.0 + max + 20.0, Vec3::X, Vec3::ZERO, 0));
        assert!(!c.ghosted(1000.0 + max + 30.0), "heard again");
    }

    #[test]
    fn drops_older_samples_and_interpolates_between() {
        let mut c = NetCar::new(0.0);
        c.push(sample(0.0, Vec3::ZERO, Vec3::Z * 10.0, 0));
        c.push(sample(100.0, Vec3::Z, Vec3::Z * 10.0, 0));
        c.push(sample(50.0, Vec3::X * 3.0, Vec3::ZERO, 0));
        assert_eq!(c.dropped, 1);
        // a time between the two: interpolated, not extrapolated from the newest
        assert!(close(c.pose_at(25.0).unwrap().pos, Vec3::Z * 0.25));
    }

    #[test]
    fn ride_height_is_taken_off() {
        let mut c = NetCar::new(0.4);
        c.push(sample(0.0, Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, 0));
        assert!(close(c.pose_at(0.0).unwrap().pos, Vec3::new(1.0, 1.6, 3.0)));
    }

    /// A sample with every wheel off the ground (flags bits 5-8 clear) or on it.
    fn flying(t: f64, pos: Vec3, vel: Vec3, air: bool) -> NetSample {
        let mut s = sample(t, pos, vel, 0);
        s.state.flags = if air { 0 } else { WHEELS_DOWN };
        s
    }

    /// #710: a car in the air in its last two samples falls on a parabola, not in a straight line past the road.
    #[test]
    fn a_car_in_the_air_falls() {
        let mut c = NetCar::new(0.0);
        c.gravity = 15.0;
        let v = Vec3::new(0.0, 0.0, 30.0);
        c.push(flying(0.0, Vec3::ZERO, v, true));
        c.push(flying(33.0, Vec3::Z, v, true));
        let p = c.pose_at(133.0).unwrap(); // 0.1 s past the newest
        assert!(close(p.pos, Vec3::new(0.0, -0.5 * 15.0 * 0.01, 1.0 + 3.0)), "{:?}", p.pos);
        assert!((p.vel.y + 1.5).abs() < 1e-4, "{:?}", p.vel);
    }

    /// One tick of lifted wheels (a bump) is no flight; nor is a car without gravity set (a recorded ghost).
    #[test]
    fn a_bump_or_a_ghost_does_not_fall() {
        let v = Vec3::new(0.0, 0.0, 30.0);
        let mut c = NetCar::new(0.0);
        c.gravity = 15.0;
        c.push(flying(0.0, Vec3::ZERO, v, false));
        c.push(flying(33.0, Vec3::Z, v, true));
        assert!(close(c.pose_at(133.0).unwrap().pos, Vec3::Z * 4.0), "grounded before");
        let mut g = NetCar::new(0.0);
        g.push(flying(0.0, Vec3::ZERO, v, true));
        g.push(flying(33.0, Vec3::Z, v, true));
        assert!(close(g.pose_at(133.0).unwrap().pos, Vec3::Z * 4.0), "no gravity set");
    }

    /// The lift is nothing for noise, all of the depth for a car that is really sunk, and has no jump between.
    #[test]
    fn the_lift_grows_smoothly() {
        assert_eq!(lift_for(-1.0), 0.0);
        assert_eq!(lift_for(SINK_TOL), 0.0);
        assert!((lift_for(SINK_FULL) - SINK_FULL).abs() < 1e-6);
        assert!((lift_for(1.5) - 1.5).abs() < 1e-6);
        let mut last = 0.0;
        for k in 0..=200 {
            let l = lift_for(k as f32 * 0.005);
            assert!(l >= last && l - last < 0.01, "k {k}: {last} -> {l}");
            last = l;
        }
    }

    /// `lift` moves the pose the next sample's blend starts from.
    #[test]
    fn a_lift_moves_the_shown_pose() {
        let mut c = NetCar::new(0.0);
        c.push(sample(0.0, Vec3::ZERO, Vec3::ZERO, 0));
        c.pose_at(50.0);
        c.lift(0.4);
        assert!(close(c.shown().unwrap().1, Vec3::Y * 0.4));
        c.push(sample(40.0, Vec3::Y * 0.4, Vec3::ZERO, 0));
        let p = c.pose_at(60.0).unwrap();
        assert!(close(p.pos, Vec3::Y * 0.4), "no error left to blend: {:?}", p.pos);
    }
}
