//! Tyre smoke, grass/dirt spray and sparks (re-notes/08-missing-features.md §8.6).
//!
//! Per car the original keeps three rings of 16 particles (0x40c bytes each, list 0x738170):
//! one per rear wheel and one for sparks. `0x445f84` spawns into them once per frame and
//! `0x445518` ages them. Positions are kept in game space here.

use crate::scene::FxLayers;
use glam::Vec3;
use motor_sim::session::ViewPose;
use motor_sim::{Car, World};
use std::collections::VecDeque;

/// Particles per ring (0x4453a4 wraps at 16).
const RING: usize = 16;
// Animation rate of every effect (0x445338(30.0) at 0x445db1..0x445e66) [O].
motor_tune::tunable! {
    /// Animation rate of every effect (0x445338, 0x445db1..0x445e66) [O].
    /// range: 1..120
    /// unit: Hz
    /// area: Graphics/Effects
    ANIM_FPS: f32 = 30.0;
}
// Spawns per second. The original spawns once per rendered frame (0x445f84 from 0x45c704) and
// renders at a variable rate with no frame cap (02-architecture "Frame dt"); we spawn at a fixed
// 30 Hz, about its frame rate on period hardware, so the trail length doesn't depend on ours
// [design choice].
motor_tune::tunable! {
    /// Classic particle spawns per second: the original spawns once per rendered frame (0x445f84); we spawn at a fixed rate [design choice].
    /// range: 5..240
    /// unit: Hz
    /// area: Graphics/Effects
    SPAWN_HZ: f32 = 30.0;
}
// Smoke grows by size * 0.5 * dt per update (0x4d38bd) and rises 1 unit/s (0x4455cb) [O].
motor_tune::tunable! {
    /// Classic smoke grows by size x this x dt per update (0x4d38bd) [O].
    /// range: 0..4
    /// area: Graphics/Effects
    SMOKE_GROWTH: f32 = 0.5;
    /// Classic smoke rises this fast (0x4455cb) [O].
    /// range: -4..8
    /// unit: m/s
    /// area: Graphics/Effects
    SMOKE_RISE: f32 = 1.0;
}
// Spark strength = contact speed * 0.03 (0x4d7f66), capped at 1; sparks need >= 0.5
// (0x4d3b2d) [O]. The contact value (rb+0x74c) is taken as the hull point's speed [I].
motor_tune::tunable! {
    /// Spark strength (contact speed x 0.03, capped at 1) needed to spawn sparks (0x4d3b2d) [O].
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_MIN: f32 = 0.5;
}
// CLASSIC particle drawer (D3D, 0x43b398) [O]: every particle is record type 0x43 (flag 0x40 =
// fade), drawn into list 0x4ebe38 with textured ONE/ONE blending, no fog, no z write, colour key
// off (0x442b75..0x442bd7). With r = life left / life (1 for sparks, which never count it down):
// size factor s = (1.5 - 0.5 r)^2 (0x4d3525, 0x4d34f5) and brightness k = 3 * (40 - 17.78 s)
// (0x4d350d, 0x4d352d, 0x4d3505), x 0.75 for the smoke anim (0x4d3515); the vertex colour is
// k * rgb as a byte. The (1 - z/far/far) term at 0x43b4ad is 0.99 or more and left out.
motor_tune::tunable! {
    /// Classic particle size factor s = (FADE_BASE - FADE_SLOPE r)^2, r = life left / life (0x4d3525).
    /// range: 0.5..4
    /// area: Graphics/Effects
    FADE_BASE: f32 = 1.5;
    /// Classic particle size factor slope (0x4d34f5).
    /// range: 0..2
    /// area: Graphics/Effects
    FADE_SLOPE: f32 = 0.5;
    /// Classic particle brightness k = GLOW_GAIN (GLOW_BASE - GLOW_SLOPE s) (0x4d350d).
    /// range: 0..200
    /// area: Graphics/Effects
    GLOW_BASE: f32 = 40.0;
    /// Classic particle brightness slope (0x4d352d).
    /// range: 0..100
    /// area: Graphics/Effects
    GLOW_SLOPE: f32 = 17.78;
    /// Classic particle brightness gain (0x4d3505).
    /// range: 0..12
    /// area: Graphics/Effects
    GLOW_GAIN: f32 = 3.0;
    /// Classic smoke brightness factor (0x4d3515).
    /// range: 0..4
    /// area: Graphics/Effects
    SMOKE_GLOW: f32 = 0.75;
}
// Sparks (anim flag 1 without 4) are drawn at 0.75 of the size (0x43b53d).
motor_tune::tunable! {
    /// Classic sparks are drawn at this share of the size (0x43b53d).
    /// range: 0.1..4
    /// area: Graphics/Effects
    SPARK_SIZE: f32 = 0.75;
}
// The quad is pulled this many metres towards the camera: 1 m, sparks 2 m (0x4d3535, 0x4d353d).
motor_tune::tunable! {
    /// The Classic particle quad is pulled this many metres towards the camera (0x4d3535).
    /// range: 0..8
    /// unit: m
    /// area: Graphics/Effects
    PULL: f32 = 1.0;
    /// The same for sparks (0x4d353d).
    /// range: 0..8
    /// unit: m
    /// area: Graphics/Effects
    PULL_SPARK: f32 = 2.0;
}

// REMASTER particles (09-remaster 9.16) [all design choices]
/// Ring size, spawn rate and smoke life: more, longer-lived puffs than the original's 16.
const RING_MODERN: usize = 96;
motor_tune::tunable! {
    /// Remaster smoke spawn rate: more, longer-lived puffs than the original [design choice].
    /// range: 5..240
    /// unit: Hz
    /// area: Graphics/Effects
    SPAWN_HZ_MODERN: f32 = 60.0;
}
// Smoke growth per second (half-extent fraction), rise and drag of the drift velocity.
motor_tune::tunable! {
    /// Remaster smoke growth per second (half-extent fraction).
    /// range: 0..4
    /// area: Graphics/Effects
    MODERN_GROWTH: f32 = 0.9;
    /// Remaster smoke rise.
    /// range: -4..8
    /// unit: m/s
    /// area: Graphics/Effects
    MODERN_RISE: f32 = 0.7;
    /// Remaster smoke drag of the drift velocity.
    /// range: 0..10
    /// unit: 1/s
    /// area: Graphics/Effects
    MODERN_DRAG: f32 = 1.6;
}
// Share of the car's velocity a puff starts with.
motor_tune::tunable! {
    /// Remaster: share of the car's velocity a puff starts with.
    /// range: 0..1
    /// area: Graphics/Effects
    MODERN_INHERIT: f32 = 0.3;
}
// Sparks per contact (at least, and at full strength), their gravity (the car's 15.81),
// ring size, streak length per m/s and its cap. Friction leaves them behind the car: they keep
// a quarter of its velocity and leave in a cone pointing backwards.
motor_tune::tunable! {
    /// Remaster: sparks per contact at least (weakest contact).
    /// range: 0..60
    /// area: Graphics/Effects
    SPARKS_MIN: usize = 10;
    /// Remaster: sparks per contact at full strength.
    /// range: 1..120
    /// area: Graphics/Effects
    SPARKS_MAX: usize = 26;
    /// Remaster spark gravity (the car's 15.81).
    /// range: 0..60
    /// unit: m/s2
    /// area: Graphics/Effects
    SPARK_GRAVITY: f32 = 15.81;
}
const RING_SPARKS: usize = 256;
// REMASTER rain (#201 phases 4, 4b): the wheels' spray on wet road [design choice]: a low mist from the rear wheels
// (`Kind::Spray`, about 1.5 puffs a tick each over a life of 1 s) and a fan of fine drops behind every wheel
// (`Kind::Drop`, drawn as motion streaks: render.rs `drop_quads`, spray.wgsl). Rings per car.
const RING_SPRAY: usize = 256;
const RING_DROPS: usize = 1024;
motor_tune::tunable! {
    /// Remaster rain: a wheel on wet paved road throws spray (the drops and the mist) above this speed.
    /// range: 0..40
    /// unit: m/s
    /// area: Graphics/Rain
    SPRAY_MIN_SPEED: f32 = 6.0;
    /// Remaster rain (#736): where the road is less open to the sky than this (`Shelter::open_at`, 0 under cover .. 1
    /// open) it counts as dry: no spray, no tyre tracks in the water film, and the tyre smoke of a dry road. Above it the
    /// spray is as strong as the road is open.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_COVER_OPEN: f32 = 0.5;
    /// Remaster rain: the spray is at its full rate and strength from this speed.
    /// range: 1..90
    /// unit: m/s
    /// area: Graphics/Rain
    SPRAY_FULL_SPEED: f32 = 40.0;
    /// Remaster rain: mist puffs per rear wheel per 1/60 s at full speed.
    /// range: 0..6
    /// area: Graphics/Rain
    SPRAY_RATE: f32 = 3.0;
    /// Remaster rain: share of the car's velocity a mist puff starts with (the tyre throws the rest back).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_INHERIT: f32 = 0.15;
    /// Remaster rain: a mist puff's opacity at full speed.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_ALPHA: f32 = 0.065;
    /// Remaster rain: a mist puff's half width at its start.
    /// range: 0.05..2
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_SIZE: f32 = 0.48;
    /// Remaster rain: a mist puff's size at the end of its life, a multiple of its start (it grows linearly).
    /// range: 1..8
    /// area: Graphics/Rain
    SPRAY_END_SIZE: f32 = 3.0;
    /// Remaster rain: a mist puff's height as a share of its width (a flat haze along the road).
    /// range: 0.2..1
    /// area: Graphics/Rain
    SPRAY_FLAT: f32 = 0.55;
    /// Remaster rain: the mist's fall (the drops in it pull it down).
    /// range: 0..16
    /// unit: m/s2
    /// area: Graphics/Rain
    SPRAY_FALL: f32 = 2.45;
    /// Remaster rain: drag of the mist's velocity.
    /// range: 0..10
    /// unit: 1/s
    /// area: Graphics/Rain
    SPRAY_DRAG: f32 = 2.5;
    /// Remaster rain: drops per rear wheel per 1/60 s at full speed (the fan behind the tyre).
    /// range: 0..120
    /// area: Graphics/Rain
    SPRAY_DROP_RATE: f32 = 75.0;
    /// Remaster rain: a front wheel's drops, a share of a rear wheel's.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_FRONT: f32 = 0.33;
    /// Remaster rain: share of the car's velocity a drop leaves with (on average; each takes 0.5..1.5 times it).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_INHERIT: f32 = 0.2;
    /// Remaster rain: a drop streak's width.
    /// range: 0.002..0.15
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_DROP_WIDTH: f32 = 0.044;
    /// Remaster rain: a drop streak's opacity at full speed (spread thinner over a long streak, render.rs `drop_quads`).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_ALPHA: f32 = 0.3;
    /// Remaster rain: the pull on the drops (the car's gravity is 15.81).
    /// range: 0..40
    /// unit: m/s2
    /// area: Graphics/Rain
    SPRAY_DROP_GRAVITY: f32 = 0.71;
    // REMASTER rain (#201 phase 4b): a drop leaves the tyre DROP_UP_MIN..MAX up, -DROP_OUT / 3 .. DROP_OUT outwards, level (m/s),
    // with 0.5..1.5 x `SPRAY_DROP_INHERIT` of the car's velocity, and lives DROP_LIFE_MIN..MAX (s) unless it lands first; it starts
    // DROP_BACK (m) behind the contact point, across DROP_TREAD (half width, m) of the tyre [design choice, from the footage:
    // reference_materials/rain-road/]. A max below its min is read as the min.
    /// Remaster rain: the least speed a drop leaves the tyre upwards (each takes a random one up to `DROP_UP_MAX`).
    /// range: 0..10
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_UP_MIN: f32 = 0.7;
    /// Remaster rain: the most speed a drop leaves the tyre upwards.
    /// range: 0..10
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_UP_MAX: f32 = 0.7;
    /// Remaster rain: the most speed a drop leaves the tyre sideways, level and away from the car (each takes 0.33..1 times it).
    /// range: 0..30
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_OUT: f32 = 5.0;
    /// Remaster rain (#656): a front wheel in a puddle throws its drops this many times `DROP_OUT` outwards (blended in with the
    /// puddle's depth: 1 on plain wet road).
    /// range: 1..24
    /// area: Graphics/Rain
    DROP_OUT_PUDDLE_FRONT: f32 = 16.0;
    /// Remaster rain: the shortest life of a drop (it is gone earlier when it lands on the road).
    /// range: 0.02..1
    /// unit: s
    /// area: Graphics/Rain
    DROP_LIFE_MIN: f32 = 0.1;
    /// Remaster rain: the longest life of a drop (a value below `DROP_LIFE_MIN` counts as that).
    /// range: 0.005..1
    /// unit: s
    /// area: Graphics/Rain
    DROP_LIFE_MAX: f32 = 0.1;
    /// Remaster rain: how far behind the tyre's contact point a drop starts.
    /// range: -0.5..1
    /// unit: m
    /// area: Graphics/Rain
    DROP_BACK: f32 = -0.47;
    /// Remaster rain: half the width of the strip of the tyre a drop starts across.
    /// range: 0..0.5
    /// unit: m
    /// area: Graphics/Rain
    DROP_TREAD: f32 = 0.083;
    /// Remaster rain: the longest time the spray makes up for in one spawn (a slow frame rate spawns less often, up to this).
    /// range: 0.01..0.5
    /// unit: s
    /// area: Graphics/Rain
    SPAWN_GAP_MAX: f32 = 0.1;
}
motor_tune::tunable! {
    /// Remaster rain: the spray drops' colour, red: a factor on the lit drop (spray.wgsl lights it with its SPRAY_TINT_R/G/B, then
    /// multiplies this; 1 = as lit, #734). A drop keeps the colour it was thrown with, so a change shows on the next drops.
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_R: f32 = 1.0;
    /// Remaster rain: the spray drops' colour, green (a factor on the lit drop, see DROP_R).
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_G: f32 = 1.0;
    /// Remaster rain: the spray drops' colour, blue (a factor on the lit drop, see DROP_R).
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_B: f32 = 1.0;
    /// Remaster: friction leaves sparks behind the car: they keep this share of its velocity.
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_INHERIT: f32 = 0.25;
    /// Remaster spark streak length per m/s.
    /// range: 0..0.05
    /// unit: s
    /// area: Graphics/Effects
    SPARK_STREAK: f32 = 0.004;
    /// Remaster spark streak length cap.
    /// range: 0..1
    /// unit: m
    /// area: Graphics/Effects
    SPARK_STREAK_MAX: f32 = 0.12;
}
// Share of the speed and of the height a spark keeps after bouncing off the ground.
motor_tune::tunable! {
    /// Remaster: share of the speed and of the height a spark keeps after bouncing off the ground.
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_BOUNCE: f32 = 0.3;
    /// Remaster: share of the sideways speed a spark keeps after a bounce.
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_SLIDE: f32 = 0.6;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// rising, growing puff (smoke anim, flag 4)
    Smoke,
    /// grass spray (anim flag 0: plays in place)
    Grass,
    Spark,
    /// REMASTER rain (#201 phase 4b): the rear wheels' low mist (the smoke animation, white, flat)
    Spray,
    /// REMASTER rain (#201 phase 4b): a drop of a wheel's spray fan, ballistic, drawn as a motion streak
    Drop,
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    kind: Kind,
    /// game space
    pos: Vec3,
    /// half-width, half-height [I: world units]
    size: [f32; 2],
    rgb: [f32; 3],
    life: f32,
    age: f32,
    /// spark frame, picked in turn at spawn (anim flag 1)
    frame: usize,
    /// Classic sparks on the car's left side (draw mode 1, 0x446590): quad to the left, mirrored
    mirror: bool,
    /// REMASTER: spawned by the modern path (velocity, spin, ground fade, stretched sparks)
    modern: bool,
    vel: Vec3,
    rot: f32,
    spin: f32,
    /// height of the ground under the spawn point (game y)
    ground: f32,
    /// REMASTER smoke: the tyre effect's strength 0..1 (`Car::tyre_effect`); 1 for the rest
    strength: f32,
    /// REMASTER rain drops: how fast the road under the drop climbs (m/s: the car's climb times the drop's share of its
    /// velocity), so `ground` follows a slope and the drop lands on it; 0 for the rest
    climb: f32,
}

/// A camera-facing textured quad, view space.
#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    pub pos: Vec3,
    pub half: [f32; 2],
    pub layer: f32,
    pub color: [f32; 4],
    /// added to the frame (every CLASSIC particle); false only for the REMASTER lit smoke
    pub additive: bool,
    pub mirror: bool,
    /// REMASTER: lit, alpha-blended smoke or dust (`Pass::Smoke`); false for the original's
    pub lit: bool,
    /// rotation about the view axis (radians)
    pub rot: f32,
    /// REMASTER sparks: velocity in view space; the quad stretches along it
    pub streak: Option<Vec3>,
    /// REMASTER smoke: ground height (y), the quad fades out below it
    pub ground: f32,
    /// CLASSIC (0x43b398): metres the quad is pulled towards the camera along its eye ray; 0 = not
    /// a Classic particle (also: its half size is capped at half the screen's half width)
    pub pull: f32,
    /// CLASSIC sparks: +1 the quad runs to the right of the point, -1 to the left, 0 centred
    pub side: f32,
    /// REMASTER rain: a wheel's spray, the mist (lit smoke that the car lights and lamps light too) or a drop
    pub spray: bool,
    /// REMASTER rain (#201 phase 4b): a spray drop, `Some(its age in s)`: drawn as the streak it crosses in one exposure
    /// (render.rs `drop_quads`), `streak` its velocity, `half[0]` its width (m), `color[3]` its opacity
    pub drop: Option<f32>,
    /// REMASTER (#757 phase 3): a VTOL jet's plume or nozzle glow (render.rs `sprite_quads`: drawn with the sparks); None
    /// for the particles
    pub jet: Option<JetSprite>,
}

/// REMASTER (#757 phase 3) a jet sprite (`Sprite::jet`): at `Sprite::pos` (the nozzle), `half[1]` its half width.
#[derive(Clone, Copy, Debug)]
pub struct JetSprite {
    /// a plume: nozzle to tail (view space, its length the plume's); None: the nozzle's glow, camera-facing
    pub axis: Option<Vec3>,
    /// the flicker phase and the thrust share 0..1 (`prop_models::Jet`)
    pub phase: f32,
    pub thrust: f32,
}

pub struct Effects {
    /// per racer: rear-left, rear-right, sparks, spray mist, spray drops
    rings: Vec<[VecDeque<Particle>; 5]>,
    spawn_clock: f32,
    /// REMASTER rain: the time since the last spawn (the drops make up for a slow frame rate)
    since_spawn: f32,
    spark_frame: usize,
    seed: u32,
    pub layers: FxLayers,
    pub smoke: bool,
    pub sparks: bool,
    /// REMASTER particles (set every frame from the view's mode)
    pub remaster: bool,
    /// CHEAT ramlosa / h2o (`0x445fb9`, #317): both rear wheels spawn smoke on every spawn, whatever the surface or
    /// slip ("bubbles"); set every frame by the session
    pub bubbles: bool,
    /// particles spawned so far: smoke (incl. dirt), grass, sparks, spray mist, spray drops (headless checks)
    pub spawned: [usize; 5],
    /// REMASTER rain (#656): how much of the road stands in puddles (the scene's `WeatherLook::puddles`, 0 in a dry race; set
    /// by `Session::set_wheels`; motorview sets it every frame from the drawn amount, F11 override included, #734)
    pub puddles: f32,
}

/// Watcom `rand()`: 0..=32767.
fn rand(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
    ((*seed >> 16) & 0x7fff) as f32
}

impl Effects {
    pub fn new(racers: usize) -> Effects {
        Effects { rings: (0..racers).map(|_| Default::default()).collect(), spawn_clock: 0.0, since_spawn: 0.0, spark_frame: 0, seed: 1, layers: FxLayers::default(), smoke: true, sparks: true, remaster: false, bubbles: false, spawned: [0; 5], puddles: 0.0 }
    }

    pub fn clear(&mut self) {
        self.rings.iter_mut().flatten().for_each(VecDeque::clear);
    }

    /// Age everything (0x445518), then spawn for each car (0x445f84) at its drawn pose (#374: `Race::view_pose`).
    /// `ground` gives each car's wheel ground points at that pose (game space; 2 and 3 are the rear wheels); `skip` is the
    /// car whose effects are not spawned (the player's in the in-car view, 0x45c6de). REMASTER rain (#656): `puddle` gives how
    /// much each wheel stands in a puddle (0..1, `procgen::road::puddle_at`; zeros in a dry race).
    pub fn step(&mut self, dt: f32, world: &World, cars: &[(&Car, ViewPose, [Vec3; 4], [f32; 4])], skip: Option<usize>) {
        for p in self.rings.iter_mut().flatten().flatten() {
            p.age += dt;
            if p.modern {
                // REMASTER: drifting, spinning, growing puffs; ballistic sparks
                p.pos += p.vel * dt;
                p.rot += p.spin * dt;
                if p.kind == Kind::Spark {
                    p.vel.y -= SPARK_GRAVITY.get() * dt;
                    // bounces on the ground it was thrown over
                    if p.pos.y < p.ground && p.vel.y < 0.0 {
                        p.pos.y = p.ground;
                        p.vel.y = -p.vel.y * SPARK_BOUNCE.get();
                        p.vel.x *= SPARK_SLIDE.get();
                        p.vel.z *= SPARK_SLIDE.get();
                    }
                } else if p.kind == Kind::Spray {
                    // REMASTER rain: a mist that is pulled down and slowed (it grows by its age, `sprites`)
                    p.vel.y -= SPRAY_FALL.get() * dt;
                    p.vel *= (-SPRAY_DRAG.get() * dt).exp();
                } else if p.kind == Kind::Drop {
                    // REMASTER rain: a falling drop, gone when it lands on the road under it
                    p.vel.y -= SPRAY_DROP_GRAVITY.get() * dt;
                    p.ground += p.climb * dt;
                    if p.pos.y < p.ground && p.vel.y < 0.0 {
                        p.age = p.life;
                    }
                } else {
                    p.vel *= (-MODERN_DRAG.get() * dt).exp();
                    p.size = p.size.map(|s| s + s * MODERN_GROWTH.get() * dt);
                }
            } else if p.kind == Kind::Smoke {
                p.pos.y += SMOKE_RISE.get() * dt;
                p.size = p.size.map(|s| s + s * SMOKE_GROWTH.get() * dt);
            }
        }
        for ring in self.rings.iter_mut().flatten() {
            ring.retain(|p| p.age < p.life);
        }
        let step = 1.0 / (if self.remaster { SPAWN_HZ_MODERN.get() } else { SPAWN_HZ.get() }).max(0.1);
        self.spawn_clock += dt;
        self.since_spawn += dt;
        if self.spawn_clock < step {
            return;
        }
        self.spawn_clock = (self.spawn_clock - step).min(step);
        // REMASTER rain: the spray makes up for the whole time since the last spawn (a slow frame rate spawns less often)
        let since = std::mem::take(&mut self.since_spawn).min(SPAWN_GAP_MAX.get());
        for (i, (car, pose, ground, puddle)) in cars.iter().enumerate().filter(|&(i, _)| Some(i) != skip) {
            let rear = [ground[2], ground[3]];
            // CHEAT greatscott (#712): a hovering car's folded wheels make no tyre smoke (or grass and dirt)
            if self.smoke && !world.hover {
                self.spawn_tyres(i, car, pose, world, &rear);
            }
            if self.sparks && !self.layers.sparks.is_empty() {
                self.spawn_sparks(i, car, pose, world, self.layers.sparks.len(), rear[0].y.min(rear[1].y));
            }
            // REMASTER rain (#201 phase 4): no rng is drawn in a dry race, so the smoke stays as it was
            if self.remaster && world.wet {
                self.spawn_spray(i, car, pose, world, ground, puddle, since);
            }
        }
    }

    /// The rear wheels' effect: `Car::tyre_effect` (0x47de5d..0x47dfc5 picks the material's
    /// ContactAnimID, 03-physics step 7), spawned as 0x445fd9.. does. The original reads only the
    /// type (P[0x170+4r]); the strength (P[0x180+4r]) is packed into the net record only (0x40bc38),
    /// so only REMASTER smoke uses it. REMASTER rain (#642) [design choice]: a rear wheel on wet paved road spawns no smoke
    /// puff (type 1; water does not smoke, its spray shows instead); grass and dirt stay, and so does the smoke on the
    /// road under cover, which is dry (#736, `wet_road_open`).
    fn spawn_tyres(&mut self, i: usize, car: &Car, pose: &ViewPose, world: &World, rear: &[Vec3; 2]) {
        let seed = &mut self.seed;
        // (rand - 16384) / 16384: -1..1
        let mut r = |s: f32| (rand(seed) - 16384.0) * 6.103_515_6e-5 * s;
        for (w, &ground) in rear.iter().enumerate() {
            // CHEAT ramlosa / h2o (0x445fb9): type 1 for every rear wheel, every spawn
            let effect = if self.bubbles { Some((1, 1.0)) } else { car.tyre_effect[w] };
            let Some((anim, strength)) = effect else { continue };
            // (skipped before any rng draw, so a dry race's smoke is unchanged; the bubbles cheat keeps its puffs)
            if self.remaster && !self.bubbles && world.wet && anim == 1 && on_wet_paved(car, world, 2 + w) && wet_road_open(world, ground) > 0.0 {
                continue;
            }
            // offsets in car space: (x, y, z) spread and z shift; size spread; life spread;
            // colour (D3D path, 0x6fc340 == 2; the drawer scales it by `GLOW_*`, see `sprites`)
            let (kind, spread, dz, size_k, life_k, rgb) = match anim {
                // smoke (steel's type 4 spawns nothing: 0x4464b1 takes 0..3 only; under water every wheel is 1, 0x445fb9)
                1 => (Kind::Smoke, [0.3, 0.15, 0.3], -1.0, 0.1, 0.2, [1.5, 1.4, 1.5]),
                2 => (Kind::Grass, [0.1, 0.1, 0.3], -0.2, 0.1, 0.2, [1.2, 1.2, 1.2]),
                // dirt: the smoke animation, tinted (0.7, 0.6, 0.6)
                3 => (Kind::Smoke, [0.45, 0.15, 0.45], -1.0, 0.2, 0.3, [0.7, 0.6, 0.6]),
                _ => continue,
            };
            let dy = if kind == Kind::Grass { -0.3 } else { 0.0 };
            // APPROX: from the ground point lifted by the puff's size; the original starts at
            // the wheel record's position (P+0x35c + 0x3c * wheel)
            let local = Vec3::new(r(spread[0]), r(spread[1]) + dy + 0.3, r(spread[2]) + dz);
            let pos = ground + pose.rot * local;
            let size = [r(size_k) + 0.3, r(size_k) + 0.3];
            let life = r(life_k) + 1.0;
            self.spawned[kind as usize] += 1;
            let mut p = Particle { kind, pos, size, rgb, life, age: 0.0, frame: 0, mirror: false, modern: false, vel: Vec3::ZERO, rot: 0.0, spin: 0.0, ground: ground.y, strength: 1.0, climb: 0.0 };
            // CHEAT ramlosa / h2o: the bubbles stay the Classic puffs in Remaster too (small, rising; the modern smoke at
            // every spawn of every car fills the screen) [design choice]
            let cap = if self.remaster && !self.bubbles {
                // REMASTER: a puff that leaves with part of the car's speed, drifts up and
                // sideways, spins, and lives 1.4..2.2 s; dirt and grass are tinted dust
                p.modern = true;
                p.vel = car.world_vel() * MODERN_INHERIT.get() + Vec3::new(r(0.4), MODERN_RISE.get() + r(0.2), r(0.4));
                p.rot = r(std::f32::consts::PI);
                p.spin = r(0.8);
                p.strength = strength;
                p.size = [p.size[0] * 0.8 * (0.7 + 0.3 * strength); 2];
                p.life = 1.8 + r(0.4) + r(life_k);
                p.rgb = match anim {
                    3 => [0.62, 0.50, 0.38],
                    2 => [0.45, 0.50, 0.30],
                    _ => [0.95, 0.95, 0.95],
                };
                RING_MODERN
            } else {
                RING
            };
            push(&mut self.rings[i][w], p, cap);
        }
    }

    /// REMASTER rain (#201 phases 4, 4b) [design choice; the footage in reference_materials/rain-road/]: every wheel in
    /// contact with a wet paved surface (`Material::paved`) above `SPRAY_MIN_SPEED` throws a fan of fine drops, more up to
    /// `SPRAY_FULL_SPEED` (`SPRAY_DROP_RATE` per 1/60 s from a rear wheel, `SPRAY_DROP_FRONT` of that from a front one),
    /// as much of it as the road under the wheel is open to the sky (#736, `wet_road_open`: none under cover); the
    /// rear wheels also leave a low mist (`SPRAY_RATE`). The counts cover the time `since` the last spawn. A drop starts at
    /// the contact's rear edge, across the tread, at a random moment of that time (moved back along the car's travel and
    /// flown since, so the fan is a sheet, not beads), with `SPRAY_DROP_INHERIT` of the car's velocity, DROP_UP up and up
    /// to DROP_OUT outwards (#656: a front wheel up to `DROP_OUT_PUDDLE_FRONT` times that in a `puddle`). A mist puff leaves
    /// with `SPRAY_INHERIT` of it and rises 0.2..0.7 m/s.
    #[allow(clippy::too_many_arguments)]
    fn spawn_spray(&mut self, i: usize, car: &Car, pose: &ViewPose, world: &World, ground: &[Vec3; 4], puddle: &[f32; 4], since: f32) {
        let vel = car.world_vel();
        let speed = vel.length();
        let Some(share) = spray_share(speed) else {
            return;
        };
        let ticks = since * 60.0;
        let size = SPRAY_SIZE.get();
        let g = SPRAY_DROP_GRAVITY.get();
        let (up_min, up_max) = (DROP_UP_MIN.get(), DROP_UP_MAX.get().max(DROP_UP_MIN.get()));
        let (life_min, life_max) = (DROP_LIFE_MIN.get(), DROP_LIFE_MAX.get().max(DROP_LIFE_MIN.get()));
        let (drop_out, drop_back, drop_tread) = (DROP_OUT.get(), DROP_BACK.get(), DROP_TREAD.get());
        // a fractional count: the whole ones, and one more by chance (`u` 0..1)
        let whole = |n: f32, u: f32| n.max(0.0) as usize + usize::from(u < n.max(0.0).fract());
        for (w, &at) in ground.iter().enumerate() {
            if !on_wet_paved(car, world, w) {
                continue;
            }
            // #736: less spray where cover keeps the rain off the road, none under it
            let open = wet_road_open(world, at);
            if open <= 0.0 {
                continue;
            }
            let share = share * open;
            let rear = w >= 2;
            // #656: a front wheel in a puddle throws its drops wider (no rng drawn: the draws stay as they were)
            let drop_out = if rear { drop_out } else { drop_out * (1.0 + (DROP_OUT_PUDDLE_FRONT.get() - 1.0) * puddle[w].clamp(0.0, 1.0)) };
            // outwards: level, away from the car's middle (the car's roll or a banked bend would throw the drops up)
            let right = pose.rot * Vec3::X;
            let out = Vec3::new(right.x, 0.0, right.z).normalize_or_zero() * if (pose.rot.transpose() * (at - pose.pos)).x < 0.0 { -1.0 } else { 1.0 };
            let seed = &mut self.seed;
            // -s..s (so r(0.5) + 0.5 is 0..1)
            let mut r = |s: f32| (rand(seed) - 16384.0) * 6.103_515_6e-5 * s;
            let rate = SPRAY_DROP_RATE.get() * share * ticks * if rear { 1.0 } else { SPRAY_DROP_FRONT.get() };
            let n = whole(rate, r(0.5) + 0.5);
            let mut drops = Vec::with_capacity(n);
            for _ in 0..n {
                let tau = (r(0.5) + 0.5) * since;
                let up = up_min + (up_max - up_min) * (r(0.5) + 0.5);
                // (each its own share of the car's speed, so the streaks are not all alike; sideways mostly outwards)
                let keep = SPRAY_DROP_INHERIT.get() * (1.0 + r(0.5));
                let v = vel * keep + Vec3::new(0.0, up, 0.0) + out * (drop_out * (0.33 + r(0.67)));
                let start = at + pose.rot * Vec3::new(r(drop_tread), 0.03, -drop_back);
                let climb = vel.y * keep;
                drops.push(Particle {
                    kind: Kind::Drop,
                    // where the tyre was `tau` ago, flown since
                    pos: start - vel * tau + v * tau - Vec3::new(0.0, 0.5 * g * tau * tau, 0.0),
                    size: [SPRAY_DROP_WIDTH.get(); 2],
                    rgb: [DROP_R.get(), DROP_G.get(), DROP_B.get()],
                    life: life_min + (life_max - life_min) * (r(0.5) + 0.5),
                    age: tau,
                    frame: 0,
                    mirror: false,
                    modern: true,
                    vel: v - Vec3::new(0.0, g * tau, 0.0),
                    rot: 0.0,
                    spin: 0.0,
                    // (the road where the drop is: where the tyre was, plus the climb since)
                    ground: at.y - (vel.y - climb) * tau,
                    strength: share,
                    climb,
                });
            }
            let mut puffs = Vec::new();
            if rear {
                for _ in 0..whole(SPRAY_RATE.get() * share * ticks, r(0.5) + 0.5) {
                    // behind the tyre's contact, a little up, spread across it
                    let local = Vec3::new(r(0.15), 0.1 + r(0.05).abs(), -0.35 + r(0.15));
                    let spread = pose.rot * Vec3::new(r(0.4), 0.0, r(0.5) - 0.5);
                    puffs.push(Particle {
                        kind: Kind::Spray,
                        pos: at + pose.rot * local,
                        size: [size * (0.8 + r(0.2)); 2],
                        rgb: [0.95, 0.96, 0.98],
                        life: 1.0 + r(0.2),
                        age: 0.0,
                        frame: 0,
                        mirror: false,
                        modern: true,
                        vel: vel * SPRAY_INHERIT.get() + Vec3::new(0.0, 0.45 + r(0.25), 0.0) + spread,
                        rot: 0.0,
                        spin: 0.0,
                        ground: at.y,
                        strength: 0.4 + 0.6 * share,
                        climb: 0.0,
                    });
                }
            }
            self.spawned[3] += puffs.len();
            self.spawned[4] += drops.len();
            for p in puffs {
                push(&mut self.rings[i][3], p, RING_SPRAY);
            }
            for p in drops {
                push(&mut self.rings[i][4], p, RING_DROPS);
            }
        }
    }

    /// Sparks (0x4464fa..0x4465f3) at the frame's two world-hit slots (0x4813c7) whose material
    /// has SparkAnimID 1, size = strength * 0.75 (0x4d3b05), life 0.2 s cut to two updates.
    fn spawn_sparks(&mut self, i: usize, car: &Car, pose: &ViewPose, world: &World, frames: usize, ground: f32) {
        for h in car.world_hits.iter().flatten() {
            let strength = h.strength();
            if h.spark_anim(&world.materials) != 1 || strength < SPARK_MIN.get() {
                continue;
            }
            let point = car.hull_point(h.point);
            // pulled 0.4..1.4 towards the car's middle along z, 0.3 down (0x446540..)
            let u = rand(&mut self.seed) / 32768.0;
            let z = if point.z <= 0.0 { point.z + u + 0.4 } else { point.z - u - 0.4 };
            let local = Vec3::new(point.x, point.y - 0.3, z);
            let s = strength * 0.75;
            self.spark_frame = (self.spark_frame + 1) % frames;
            let p = Particle {
                kind: Kind::Spark,
                pos: pose.pos + pose.rot * local,
                size: [s, s],
                rgb: [6.0; 3],
                life: 2.0 / SPAWN_HZ.get().max(0.1), // Classic sparks live two updates (anim flag 1, 0x44555a) [O], at our spawn rate
                age: 0.0,
                frame: self.spark_frame,
                // draw mode 1 (x <= 0) runs the quad to the left with the texture mirrored, mode 3
                // (x > 0) to the right (0x4465a1, 0x43b612) [O]
                mirror: point.x <= 0.0,
                modern: false,
                vel: Vec3::ZERO,
                rot: 0.0,
                spin: 0.0,
                ground: 0.0,
                strength: 1.0,
                climb: 0.0,
            };
            self.spawned[2] += 1;
            if self.remaster {
                self.spawn_spark_shower(i, car, pose, point, strength, frames, ground);
                continue;
            }
            push(&mut self.rings[i][2], p, RING);
        }
    }

    /// REMASTER: a contact throws a shower of fine hot streaks backwards: a quarter of the
    /// car's velocity plus a random push in a cone about the car's -z, falling under gravity
    /// and bouncing on the ground [design choice].
    #[allow(clippy::too_many_arguments)]
    fn spawn_spark_shower(&mut self, i: usize, car: &Car, pose: &ViewPose, point: Vec3, strength: f32, frames: usize, ground: f32) {
        let origin = pose.pos + pose.rot * Vec3::new(point.x, point.y - 0.3, point.z);
        let side = if point.x > 0.0 { 1.0 } else { -1.0 };
        let n = SPARKS_MIN.get() + (SPARKS_MAX.get().saturating_sub(SPARKS_MIN.get()) as f32 * strength) as usize;
        for _ in 0..n {
            let mut r = |s: f32| (rand(&mut self.seed) - 16384.0) * 6.103_515_6e-5 * s;
            let dir = Vec3::new(side * 0.3 * r(1.0).abs() + r(0.35), 0.2 + 0.6 * r(1.0).abs(), -1.0).normalize();
            let speed = (4.0 + 10.0 * strength) * (1.0 + r(0.4));
            let vel = car.world_vel() * SPARK_INHERIT.get() + pose.rot * dir * speed;
            let pos = origin + pose.rot * Vec3::new(0.0, 0.0, r(0.15));
            let w = 0.006 + 0.006 * strength;
            let life = 0.15 + r(0.125).abs() * 2.0;
            self.spark_frame = (self.spark_frame + 1) % frames;
            let p = Particle {
                kind: Kind::Spark,
                pos,
                size: [w; 2],
                rgb: [1.0, 0.85, 0.5],
                life,
                age: 0.0,
                frame: self.spark_frame,
                mirror: false,
                modern: true,
                vel,
                rot: 0.0,
                spin: 0.0,
                ground,
                strength: 1.0,
                climb: 0.0,
            };
            push(&mut self.rings[i][2], p, RING_SPARKS);
        }
    }

    /// Sprites for the renderer (view space = game space with z negated).
    pub fn sprites(&self) -> Vec<Sprite> {
        let fx = &self.layers;
        let mut out = Vec::new();
        let flip = Vec3::new(1.0, 1.0, -1.0);
        for p in self.rings.iter().flatten().flatten() {
            let (set, additive) = match p.kind {
                Kind::Smoke => (&fx.smoke, false),
                Kind::Grass => (&fx.grass, true),
                Kind::Spark => (&fx.sparks, true),
                // REMASTER rain: the mist is the smoke animation, the drops are streaks; only drawn in Remaster (a switch
                // to Classic hides them)
                Kind::Spray | Kind::Drop if !self.remaster => continue,
                Kind::Spray => (&fx.smoke, false),
                Kind::Drop => {
                    // fading out over its life, stronger the faster the car threw it
                    let a = (1.0 - p.age / p.life).clamp(0.0, 1.0).powf(1.5) * SPRAY_DROP_ALPHA.get() * p.strength;
                    let color = [p.rgb[0], p.rgb[1], p.rgb[2], a];
                    out.push(Sprite { pos: p.pos * flip, half: p.size, layer: 0.0, color, additive: false, mirror: false, lit: false, rot: 0.0, streak: Some(p.vel * flip), ground: p.ground, pull: 0.0, side: 0.0, spray: true, drop: Some(p.age), jet: None });
                    continue;
                }
            };
            if set.is_empty() {
                continue;
            }
            // frame = elapsed * 30, held on the last one (0x445613)
            let frame = match p.kind {
                Kind::Spark => p.frame,
                _ => (p.age * ANIM_FPS.get()) as usize,
            };
            let t = p.age / p.life;
            let mut sprite = Sprite { pos: p.pos * flip, half: p.size, layer: 0.0, color: [p.rgb[0], p.rgb[1], p.rgb[2], 1.0], additive, mirror: p.mirror, lit: false, rot: 0.0, streak: None, ground: 0.0, pull: 0.0, side: 0.0, spray: false, drop: None, jet: None };
            let mut frame = frame;
            if !p.modern {
                // CLASSIC 0x43b398: every particle adds (ONE/ONE), grows to 2.25 times its size
                // and fades out as it ages
                let left = if p.kind == Kind::Spark { 1.0 } else { (1.0 - t).clamp(0.0, 1.0) };
                let grow = (FADE_BASE.get() - FADE_SLOPE.get() * left).powi(2);
                let glow = (GLOW_GAIN.get() * (GLOW_BASE.get() - GLOW_SLOPE.get() * grow)).max(0.0) / 255.0;
                let glow = if p.kind == Kind::Smoke { glow * SMOKE_GLOW.get() } else { glow };
                let k = if p.kind == Kind::Spark { SPARK_SIZE.get() } else { 1.0 };
                sprite.additive = true;
                sprite.half = [p.size[0] * grow * k, p.size[1] * grow * k];
                sprite.color = [(p.rgb[0] * glow).min(1.0), (p.rgb[1] * glow).min(1.0), (p.rgb[2] * glow).min(1.0), 1.0];
                sprite.pull = if p.kind == Kind::Spark { PULL_SPARK.get() } else { PULL.get() };
                if p.kind == Kind::Spark {
                    sprite.side = if p.mirror { -1.0 } else { 1.0 };
                }
            } else if p.modern && p.kind == Kind::Spark {
                // REMASTER: a streak along its velocity, fading out
                sprite.streak = Some(p.vel * flip);
                sprite.half = [(p.vel.length() * SPARK_STREAK.get()).max(p.size[0]).min(SPARK_STREAK_MAX.get()), p.size[1]];
                sprite.color[3] = (1.0 - t).clamp(0.0, 1.0);
                // cools from white-yellow to orange
                sprite.color[1] = 0.85 - 0.4 * t;
                sprite.color[2] = 0.5 - 0.38 * t;
            } else if p.modern {
                // REMASTER: the frames play over the whole life; quick fade in, long fade out
                frame = (t * set.len() as f32) as usize;
                sprite.lit = true;
                sprite.rot = p.rot;
                sprite.ground = p.ground;
                sprite.additive = false;
                if p.kind == Kind::Spray {
                    // REMASTER rain (#201 phase 4b): a flat haze that grows linearly to SPRAY_END_SIZE; quick in, long
                    // fade; stronger with the speed it was thrown at
                    sprite.spray = true;
                    let grow = 1.0 + (SPRAY_END_SIZE.get() - 1.0) * t.clamp(0.0, 1.0);
                    sprite.half = [p.size[0] * grow, p.size[1] * grow * SPRAY_FLAT.get()];
                    sprite.color[3] = (t / 0.1).min(1.0) * (1.0 - t).powf(1.5) * SPRAY_ALPHA.get() * p.strength;
                } else {
                    sprite.color[3] = (t / 0.08).min(1.0) * (1.0 - t).powf(1.3) * 0.85 * (0.4 + 0.6 * p.strength);
                }
            }
            sprite.layer = set[frame.min(set.len() - 1)] as f32;
            out.push(sprite);
        }
        out
    }

    /// REMASTER rain: every live spray drop's height over the road under it (tests)
    #[cfg(test)]
    pub(crate) fn drop_heights(&self) -> Vec<f32> {
        self.rings.iter().flatten().flatten().filter(|p| p.kind == Kind::Drop).map(|p| p.pos.y - p.ground).collect()
    }
}

fn push(ring: &mut VecDeque<Particle>, p: Particle, cap: usize) {
    if ring.len() >= cap {
        ring.pop_front();
    }
    ring.push_back(p);
}

/// REMASTER rain: wheel `w` (0..4, rear 2 and 3) touches a paved material (the caller checks `world.wet`).
fn on_wet_paved(car: &Car, world: &World, w: usize) -> bool {
    car.wheel_contact[w] && car.wheel_mat[w].and_then(|m| world.materials.get(m)).is_some_and(|m| m.paved)
}

/// REMASTER rain (#736): how wet the road at `p` (game space, a wheel's contact) is by the cover over it, whatever the
/// race's grip rule (the road is drawn dry under cover in every wet race, #641): 0 under cover (below
/// `SPRAY_COVER_OPEN` open to the sky: no spray, a dry road's smoke), else the share it is open, 1 in the open.
pub fn wet_road_open(world: &World, p: Vec3) -> f32 {
    let open = world.shelter.open_at(p);
    if open < SPRAY_COVER_OPEN.get() { 0.0 } else { open }
}

/// REMASTER rain: how strongly a wheel at `speed` (m/s) on wet paved road sprays, 0..1 (full at `SPRAY_FULL_SPEED`); None at or under
/// `SPRAY_MIN_SPEED`. Shared by the spray particles and `grime::spray_cones`.
pub fn spray_share(speed: f32) -> Option<f32> {
    let min = SPRAY_MIN_SPEED.get();
    (speed > min).then(|| ((speed - min) / (SPRAY_FULL_SPEED.get() - min).max(0.1)).clamp(0.0, 1.0))
}
