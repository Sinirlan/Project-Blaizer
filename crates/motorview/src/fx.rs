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
// REMASTER rain (#201 phases 4, 4b): the wheels' spray on wet road [design choice]: a mist from the rear wheels
// (`Kind::Spray`) and a fan of fine drops behind every wheel (`Kind::Drop`, drawn as motion streaks: render.rs
// `drop_quads`, spray.wgsl). Rings per car.
// (#767 phase 2: `SPRAY_RATE` 1.5 puffs a tick from each rear wheel = 180 a second, living up to 2.5 s: at most 450 in the
// air per car at full speed. The ring of 256 with 360 puffs a second dropped a puff after 0.7 s, still visible.)
const RING_SPRAY: usize = 512;
// REMASTER rain (#767 phase 2): half the width of a car's wake (m): the wake's pull on the mist falls off as
// exp(-(x / this)^2) beside the car's centreline [I: a little over half a car's width]
const WAKE_HALF: f32 = 1.3;
// (#767 phase 2) the range of the mist's noise time (age x `SPRAY_CHURN`) that fits in the fraction of the phase the
// vertex carries: shader.wgsl `MIST_TIME`, the same number
const MIST_TIME: f32 = 4.0;
// (#767 phase 2) a mist puff fades in over this time (s): short, or the cloud starts metres behind the car (0.1 s is 6 m
// at 216 km/h)
const MIST_FADE_IN: f32 = 0.03;
// (#767 phase 2) the lowest a mist puff's middle sinks over the road it was thrown on (m), so the haze lies on the road
// instead of half under it
const MIST_FLOOR: f32 = 0.12;
// REMASTER rain (#767): a tyre's radius for where a spray drop leaves its rear [I: a typical sports-car tyre; the cars'
// own wheel sizes are not used]
const TYRE_R: f32 = 0.33;
// (#767: 120 drops a tick from a rear wheel, a third of that from a front one, living ~0.11 s: ~2100 in the air per car
// at full speed, the ring held twice that; phase 5: 270 a tick, ~4700 in the air, the ring 8192, room for the F11 range's 300)
const RING_DROPS: usize = 8192;
// REMASTER rain (#767 phase 3): the water sheet lies at least this high over the road (m), and its streaks' scroll wraps
// at SHEET_WRAP metres (they pass at wheel speed, so the wrap's change of pattern does not show; small numbers keep the
// interpolated noise coordinate exact)
const SHEET_FLOOR: f32 = 0.01;
// (#767 phase 3) the fade power of a front wheel's side sheet in a full puddle (`SHEET_TAIL` on plain wet road): it holds
// its opacity to near its end, where it is widest
const SHEET_PUDDLE_TAIL: f32 = 0.35;
// (#767 phase 3) the curl of a puddle's side sheet: its edges rise this share faster again than `SHEET_PUDDLE_RISE` lifts
// its outer edge over its middle line (`SheetSprite::curl`)
const SHEET_CURL: f32 = 0.8;
const SHEET_WRAP: f32 = 1024.0;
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
    /// Remaster rain: mist puffs per rear wheel per 1/60 s at full speed (above 1.7 the ring of 512 drops puffs before
    /// their 2.5 s are over).
    /// range: 0..6
    /// area: Graphics/Rain
    SPRAY_RATE: f32 = 1.5;
    /// Remaster rain: share of the car's velocity a mist puff starts with (the tyre throws the rest back).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_INHERIT: f32 = 0.15;
    /// Remaster rain: a mist puff's opacity at its start at full speed (it thins as it spreads, `SPRAY_THIN`).
    /// (#768: 0.24 -> 0.09 with `SPRAY_SIZE` 0.6 -> 1.0: the same mist over each puff's larger face, 0.24 / (1.0 / 0.6)^2.)
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_ALPHA: f32 = 0.09;
    /// Remaster rain: a mist puff's half width at its start. (#768: large enough that the puffs ~0.6 m apart along a
    /// wheel's track overlap into one haze; at 0.6 the chase view close behind a car showed a chain of separate puffs.)
    /// range: 0.05..2
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_SIZE: f32 = 1.0;
    /// Remaster rain: a mist puff's size at the end of its life, a multiple of its start (it grows with the square root of
    /// its age: fast at first, then slowly, as a cloud spreads in the air).
    /// range: 1..8
    /// area: Graphics/Rain
    SPRAY_END_SIZE: f32 = 3.2;
    /// Remaster rain (#767): how much a mist puff thins as it spreads: its opacity is its start's times (start size /
    /// size now) to this power (0 = it keeps its opacity, 2 = the same water over the puff's larger face).
    /// range: 0..3
    /// area: Graphics/Rain
    SPRAY_THIN: f32 = 1.0;
    /// Remaster rain: a mist puff's height as a share of its width (a flat haze along the road).
    /// range: 0.2..1
    /// area: Graphics/Rain
    SPRAY_FLAT: f32 = 0.45;
    /// Remaster rain: the mist's fall (the drops in it pull it down; it sinks at this over `SPRAY_DRAG`, in m/s).
    /// range: 0..16
    /// unit: m/s2
    /// area: Graphics/Rain
    SPRAY_FALL: f32 = 1.2;
    /// Remaster rain: how fast the mist takes the speed of the air around it (still air, or the car's wake).
    /// range: 0..20
    /// unit: 1/s
    /// area: Graphics/Rain
    SPRAY_DRAG: f32 = 8.0;
    /// Remaster rain (#767): how far behind the car its wake moves the mist (the pull fades to a third over this length).
    /// range: 1..40
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_WAKE_LEN: f32 = 8.0;
    /// Remaster rain (#767): the share of the car's speed the air right behind it is dragged along with (the mist
    /// gathers into a thick cloud at the car's rear before it is left behind).
    /// range: 0..0.9
    /// area: Graphics/Rain
    SPRAY_WAKE_CARRY: f32 = 0.5;
    /// Remaster rain (#767): how fast the wake draws the mist towards the car's centreline (per metre off it).
    /// range: 0..10
    /// unit: 1/s
    /// area: Graphics/Rain
    SPRAY_WAKE_PULL: f32 = 3.0;
    /// Remaster rain (#767): the wake's upwash right behind the car as a share of its speed, at full plume
    /// (`SPRAY_PLUME_FULL`): it lifts the mist into the plume.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_WAKE_LIFT: f32 = 0.4;
    /// Remaster rain (#767): the height over the road where the upwash ends: the top of the plume at full speed (each
    /// puff has its own share of it, so the plume is filled and its top ragged).
    /// range: 0.2..5
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_PLUME_HEIGHT: f32 = 1.8;
    /// Remaster rain (#767): the mist starts to rise into a plume above this speed (30.5 m/s = 110 km/h); below it the
    /// mist stays a low haze.
    /// range: 0..90
    /// unit: m/s
    /// area: Graphics/Rain
    SPRAY_PLUME_SPEED: f32 = 30.5;
    /// Remaster rain (#767): the plume is at its full height from this speed (55 m/s = 198 km/h).
    /// range: 1..90
    /// unit: m/s
    /// area: Graphics/Rain
    SPRAY_PLUME_FULL: f32 = 55.0;
    /// Remaster rain (#767): how fast the mist's wisps change shape (the noise's phase per second of a puff's life).
    /// range: 0..4
    /// unit: 1/s
    /// area: Graphics/Rain
    SPRAY_CHURN: f32 = 0.6;
    /// Remaster rain: drops per rear wheel per 1/60 s at full speed (the fan behind the tyre; each drawn as a cluster of
    /// droplets, spray.wgsl `SPRAY_CLUSTER`).
    /// range: 0..300
    /// area: Graphics/Rain
    SPRAY_DROP_RATE: f32 = 270.0;
    /// Remaster rain (#767 phase 5): a car this far from the followed one throws all its drops (`SPRAY_DROP_RATE`); further
    /// away fewer, down to `SPRAY_DROP_FAR` of them from `SPRAY_LOD_FAR` on (a far fan is a few pixels: its drops cost the
    /// same, but more of them do not show).
    /// range: 0..200
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_LOD_NEAR: f32 = 15.0;
    /// Remaster rain (#767 phase 5): from this far from the followed car a car throws `SPRAY_DROP_FAR` of its drops.
    /// range: 0..400
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_LOD_FAR: f32 = 40.0;
    /// Remaster rain (#767 phase 5): the share of its drops a car far from the followed one throws (`SPRAY_LOD_FAR`).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_FAR: f32 = 0.45;
    /// Remaster rain: a front wheel's drops, a share of a rear wheel's.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_FRONT: f32 = 0.33;
    /// Remaster rain: share of the car's velocity a drop leaves with (on average; each takes 0.5..1.5 times it).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_INHERIT: f32 = 0.2;
    /// Remaster rain (#767): the width of the finest drop's streak (most drops are near it).
    /// range: 0.0005..0.15
    /// unit: m
    /// area: Graphics/Rain
    DROP_SIZE_MIN: f32 = 0.0015;
    /// Remaster rain (#767): the width of the largest drop's streak (few drops are near it).
    /// range: 0.0005..0.2
    /// unit: m
    /// area: Graphics/Rain
    DROP_SIZE_MAX: f32 = 0.012;
    /// Remaster rain (#767): how strongly the sizes lean to the fine end: a drop's size share is a random 0..1 to this power
    /// (1 = even, 3 = mostly fine drops and a few large ones).
    /// range: 1..6
    /// area: Graphics/Rain
    DROP_SIZE_SKEW: f32 = 3.0;
    /// Remaster rain (#767): the air's drag on the finest drop (a large one feels 0.4 of it): fine drops lose their speed
    /// at once and fade where they hang, large ones fly on in arcs.
    /// range: 0..30
    /// unit: 1/s
    /// area: Graphics/Rain
    DROP_DRAG: f32 = 6.0;
    /// Remaster rain (#767): how far up the tyre's rear a drop can leave the tread (the highest start over the road; the
    /// higher it leaves, the faster it rises and the further back it starts).
    /// range: 0..0.4
    /// unit: m
    /// area: Graphics/Rain
    DROP_RISE: f32 = 0.12;
    /// Remaster rain: a drop streak's opacity at full speed (spread thinner over a long streak, render.rs `drop_quads`).
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_DROP_ALPHA: f32 = 0.082;
    /// Remaster rain: the pull on the drops (the car's gravity is 15.81).
    /// range: 0..40
    /// unit: m/s2
    /// area: Graphics/Rain
    SPRAY_DROP_GRAVITY: f32 = 9.81;
    // REMASTER rain (#201 phase 4b): a drop leaves the tyre DROP_UP_MIN..MAX up, -DROP_OUT / 3 .. DROP_OUT outwards, level (m/s),
    // with 0.5..1.5 x `SPRAY_DROP_INHERIT` of the car's velocity, and lives DROP_LIFE_MIN..MAX (s) unless it lands first; it starts
    // DROP_BACK (m) behind the contact point, across DROP_TREAD (half width, m) of the tyre [design choice, from the footage:
    // reference_materials/rain-road/]. A max below its min is read as the min.
    /// Remaster rain: the least speed a drop leaves the tyre upwards (each takes a random one up to `DROP_UP_MAX`).
    /// range: 0..10
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_UP_MIN: f32 = 0.8;
    /// Remaster rain: the most speed a drop leaves the tyre upwards.
    /// range: 0..10
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_UP_MAX: f32 = 3.0;
    /// Remaster rain: the most speed a drop leaves the tyre sideways, level and away from the car (each takes 0.33..1 times it).
    /// range: 0..30
    /// unit: m/s
    /// area: Graphics/Rain
    DROP_OUT: f32 = 3.6;
    /// Remaster rain (#656): a front wheel in a puddle throws its drops this many times `DROP_OUT` outwards (blended in with the
    /// puddle's depth: 1 on plain wet road).
    /// range: 1..24
    /// area: Graphics/Rain
    DROP_OUT_PUDDLE_FRONT: f32 = 4.45;
    /// Remaster rain: the shortest life of a drop (it is gone earlier when it lands on the road).
    /// range: 0.02..1
    /// unit: s
    /// area: Graphics/Rain
    DROP_LIFE_MIN: f32 = 0.06;
    /// Remaster rain: the longest life of a drop (a value below `DROP_LIFE_MIN` counts as that).
    /// range: 0.005..1
    /// unit: s
    /// area: Graphics/Rain
    DROP_LIFE_MAX: f32 = 0.16;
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
    /// Remaster rain (#767 phase 3): the opacity of the water sheet behind a tyre at the tread at full speed (it fades and
    /// tears open towards its end, spray.wgsl `fs_sheet`).
    /// range: 0..1
    /// area: Graphics/Rain
    SHEET_ALPHA: f32 = 0.4;
    /// Remaster rain (#767 phase 3): the length of the water sheet behind a tyre at the least spray speed.
    /// range: 0.1..3
    /// unit: m
    /// area: Graphics/Rain
    SHEET_LEN_MIN: f32 = 0.6;
    /// Remaster rain (#767 phase 3): the length of the water sheet behind a tyre at full speed.
    /// range: 0.1..3
    /// unit: m
    /// area: Graphics/Rain
    SHEET_LEN_MAX: f32 = 1.2;
    /// Remaster rain (#767 phase 3): a front wheel's water sheet on plain wet road, a share of a rear wheel's (in a puddle
    /// it rises to the whole).
    /// range: 0..1
    /// area: Graphics/Rain
    SHEET_FRONT: f32 = 0.4;
    /// Remaster rain (#767 phase 3): how far a front wheel in a puddle throws its side sheet (its outer edge's length; blended
    /// in with the puddle's depth).
    /// range: 0.1..5
    /// unit: m
    /// area: Graphics/Rain
    SHEET_PUDDLE_LEN: f32 = 2.2;
    /// Remaster rain (#767 phase 3): how steeply a front wheel in a puddle throws its side sheet up: the water's speed
    /// upwards as a share of its speed outwards (0.35 = about 19 degrees, its outer edge curls up steeper; the drops stay
    /// flat).
    /// range: 0..1
    /// area: Graphics/Rain
    SHEET_PUDDLE_RISE: f32 = 0.35;
    /// Remaster rain (#767 phase 3): the opacity of a front wheel's side sheet in a full puddle, a multiple of a rear
    /// wheel's sheet (there is more water).
    /// range: 0..4
    /// area: Graphics/Rain
    SHEET_PUDDLE_ALPHA: f32 = 2.5;
    /// Remaster rain (#767 phase 3): how fast the water sheet behind a tyre fades towards its end: its opacity is the
    /// rest of its length to this power (1 = evenly, more = most of it at the tread; a puddle's side sheet fades at
    /// `SHEET_PUDDLE_TAIL`, late, so its wide end shows).
    /// range: 0.1..4
    /// area: Graphics/Rain
    SHEET_TAIL: f32 = 1.2;
    /// Remaster rain (#767 phase 3): how far behind the tyre's rear arc the water sheet starts (0 = on the tread; the
    /// drops' own start, `DROP_BACK`, lies under the tyre and would hide most of a sheet).
    /// range: -0.5..0.5
    /// unit: m
    /// area: Graphics/Rain
    SHEET_BACK: f32 = 0.0;
}
motor_tune::tunable! {
    /// Remaster rain: the spray drops' colour, red: a factor on the lit drop (spray.wgsl lights it with its SPRAY_TINT_R/G/B, then
    /// multiplies this; 1 = as lit, #734). A drop keeps the colour it was thrown with, so a change shows on the next drops.
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_R: f32 = 0.85;
    /// Remaster rain: the spray drops' colour, green (a factor on the lit drop, see DROP_R).
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_G: f32 = 0.85;
    /// Remaster rain: the spray drops' colour, blue (a factor on the lit drop, see DROP_R).
    /// range: 0..2
    /// area: Graphics/Rain
    DROP_B: f32 = 0.85;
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
    /// Remaster sparks' fan (a Shadertoy spark fountain's cone): the weakest lift. A spark leaves in the vertical plane
    /// behind the car at cos(angle from straight back) = sqrt(1 - a), a drawn between this and this plus the spread:
    /// 0.1 is about 18 degrees up from straight back, 0.9 about 71.
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_FAN_MIN: f32 = 0.1;
    /// Remaster sparks' fan: how far `a` runs above its minimum (0.8 reaches 71 degrees, see SPARK_FAN_MIN).
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_FAN_SPREAD: f32 = 0.8;
    /// Remaster sparks' fan: the sideways scatter that gives the flat fan a little thickness (a share of its length;
    /// biased away from the car's side).
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_FAN_JITTER: f32 = 0.3;
    /// Remaster sparks: the extra launch speed a spark may get over the slowest (0.22 = up to 22 % more).
    /// range: 0..1
    /// area: Graphics/Effects
    SPARK_SPEED_RAND: f32 = 0.22;
    /// Remaster sparks: air drag, they slow down as they fly so the streaks shorten towards the top of the arc.
    /// range: 0..10
    /// unit: 1/s
    /// area: Graphics/Effects
    SPARK_DRAG: f32 = 2.0;
}
// REMASTER sparks: the streak quad is this many times wider than the hot core, so the soft glow around it has room
// [design choice]. Keep the same as `SPARK_WIDEN` in shader.wgsl and vblur.wgsl.
const SPARK_WIDEN: f32 = 3.0;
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
    /// REMASTER rain (#201 phase 4b, #767 phase 2): the rear wheels' mist (a computed grey haze that follows the car's wake)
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
    /// REMASTER rain drops (#767): the air's drag on this drop (1/s, finer drops more); 0 for the rest
    drag: f32,
    /// REMASTER rain mist (#767 phase 2): the puff's own random number 0..1 (its noise pattern and its share of the
    /// plume's height); 0 for the rest
    seed: f32,
}

/// REMASTER rain (#767 phase 2) [design choice]: the air behind one car, which its mist follows. Still air everywhere
/// but in the wake: behind the rear face (strength `exp(-d / SPRAY_WAKE_LEN)`, d = metres behind it) and near the
/// centreline (`exp(-(x / WAKE_HALF)^2)`) the air is dragged along with the car (`SPRAY_WAKE_CARRY` of its velocity),
/// drawn to the centreline (`SPRAY_WAKE_PULL`) and blown up (`SPRAY_WAKE_LIFT` of the speed x `plume`, the speed's share
/// between `SPRAY_PLUME_SPEED` and `SPRAY_PLUME_FULL`), the upwash ending at `SPRAY_PLUME_HEIGHT` over the road.
struct Wake {
    pos: Vec3,
    rot: glam::Mat3,
    vel: Vec3,
    /// z of the car's rear face (car space)
    back: f32,
    /// the upwash right behind the car (m/s)
    lift: f32,
}

impl Wake {
    fn of(car: &Car, pose: &ViewPose) -> Wake {
        let vel = car.world_vel();
        let speed = vel.length();
        let from = SPRAY_PLUME_SPEED.get();
        let plume = ((speed - from) / (SPRAY_PLUME_FULL.get() - from).max(0.1)).clamp(0.0, 1.0);
        let back = car.p.corners.iter().map(|c| c.z).fold(0.0, f32::min);
        Wake { pos: pose.pos, rot: pose.rot, vel, back, lift: speed * SPRAY_WAKE_LIFT.get() * plume }
    }

    /// The air's velocity at `p` (game space), `height` over the road, for a puff whose plume tops out at `top` (m).
    fn air(&self, p: Vec3, height: f32, top: f32) -> Vec3 {
        let local = self.rot.transpose() * (p - self.pos);
        let behind = (self.back - local.z).max(0.0);
        let near = (-behind / SPRAY_WAKE_LEN.get().max(0.1)).exp() * (-(local.x / WAKE_HALF).powi(2)).exp();
        let up = self.lift * (1.0 - height / top.max(0.05)).max(0.0);
        let side = self.rot * Vec3::new(-local.x * SPRAY_WAKE_PULL.get(), 0.0, 0.0);
        (self.vel * SPRAY_WAKE_CARRY.get() + Vec3::new(0.0, up, 0.0) + side) * near
    }
}

impl Particle {
    /// REMASTER rain (#767 phase 2): one step of a mist puff. It follows the air (taking `follow` of the difference in
    /// speed): still, or the `wake` of the car that threw it, which carries it along, draws it in and lifts it into the
    /// plume; it sinks slowly (`SPRAY_FALL`) and lies on the road (`MIST_FLOOR`). It grows by its age (`Effects::sprites`).
    fn mist_step(&mut self, wake: Option<&Wake>, follow: f32, dt: f32) {
        let air = match wake {
            Some(w) => {
                // (each puff tops out at its own share of the plume's height, most of them low: the water stays near
                // the road, the plume's top is its thin part)
                let u = (self.seed * 7.31).fract();
                w.air(self.pos, self.pos.y - self.ground, SPRAY_PLUME_HEIGHT.get() * (0.15 + 0.85 * u * u))
            }
            None => Vec3::ZERO,
        };
        self.vel += (air - self.vel) * follow;
        self.vel.y -= SPRAY_FALL.get() * dt;
        self.pos += self.vel * dt;
        if self.pos.y < self.ground + MIST_FLOOR {
            self.pos.y = self.ground + MIST_FLOOR;
            self.vel.y = self.vel.y.max(0.0);
        }
    }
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
    /// REMASTER rain (#201 phase 4b): a spray drop: drawn as the streak it crosses in one exposure (render.rs `drop_quads`),
    /// `streak` its velocity, `half[0]` its width (m), `color[3]` its opacity
    pub drop: Option<DropSprite>,
    /// REMASTER (#757 phase 3): a VTOL jet's plume or nozzle glow (render.rs `sprite_quads`: drawn with the sparks); None
    /// for the particles
    pub jet: Option<JetSprite>,
    /// REMASTER rain (#767 phase 2): a mist puff of the wheels' spray, `Some(its noise phase)`: the whole part is its own
    /// pattern number, the fraction its noise time (age x `SPRAY_CHURN` / `MIST_TIME`); shader.wgsl `mist_density` draws its
    /// wisps from it. None for the rest
    pub mist: Option<f32>,
    /// REMASTER rain (#767 phase 3): a strip of a tyre's water sheet (render.rs `sheet_quads`): `pos` the middle of its start
    /// at the tread, `streak` the water's velocity seen from the car, `ground` the road at the wheel, `color` its colour
    /// factor and opacity. None for the rest
    pub sheet: Option<SheetSprite>,
}

/// REMASTER rain (#767 phase 5): what a spray drop's streak needs beyond the sprite (`Sprite::drop`).
#[derive(Clone, Copy, Debug)]
pub struct DropSprite {
    /// its age (s): the streak is no longer than the way it flew
    pub age: f32,
    /// its age over its life, 0..1: the cluster of droplets it is drawn as spreads apart as it flies
    pub spent: f32,
    /// its pattern number, 0..1 (where the droplets of its cluster lie, their sizes and strengths: spray.wgsl `fs_spray`)
    pub seed: f32,
}

/// REMASTER rain (#767 phase 3) [design choice]: one strip of the water sheet behind a tyre (`Sprite::sheet`). The sheet is
/// the surface the spray drops' flight paths sweep, seen from the car (the car is the emitter, so it stands still behind
/// the tyre): the water that left the tread `tau` seconds ago at `s` (-1..1 across the strip) is at
/// `pos + across * s + (vel + fan * s) * tau - g * tau^2 / 2` (`point`; plus the `curl`). Two strips per wheel, crossed so that one faces
/// any camera: a flat one across the tread, fanning out sideways, and an upright one up the tyre's rear arc. View space.
#[derive(Clone, Copy, Debug)]
pub struct SheetSprite {
    /// from the strip's middle line to its `s = 1` edge at the tread (m)
    pub across: Vec3,
    /// the `s = 1` edge's velocity over the middle line's (m/s): the strip fans out
    pub fan: Vec3,
    /// the water's flight time at the strip's end (s)
    pub t_end: f32,
    /// the strip's length (m: the path of its fastest edge)
    pub len: f32,
    /// where the streaks are: the metres of water this wheel has thrown (they scroll back with it) plus the wheel's own
    /// offset
    pub run: f32,
    /// how fast the road under the water climbs as it falls behind (m/s)
    pub climb: f32,
    /// the fade towards the strip's end: its opacity at `u` (0 at the tread .. 1) is `(1 - u)^tail` of the sprite's
    pub tail: f32,
    /// how much faster the strip's edges rise than its middle line (m/s at `s` = 1 or -1, growing with `s` squared): a
    /// puddle's side sheet curls up, so no camera sees all of it edge-on; 0 for the rest
    pub curl: f32,
}

impl SheetSprite {
    /// The sheet's point at `s` (-1..1 across) and `u` (0 at the tread .. 1 at its end) for the strip starting at `pos`
    /// with the velocity `vel` over the road at `ground` (`Sprite::pos`, `streak`, `ground`), never under the road.
    pub fn point(&self, pos: Vec3, vel: Vec3, ground: f32, s: f32, u: f32) -> Vec3 {
        let tau = u * self.t_end;
        let mut p = pos + self.across * s + (vel + self.fan * s + Vec3::Y * (self.curl * s * s)) * tau;
        p.y = (p.y - 0.5 * SPRAY_DROP_GRAVITY.get() * tau * tau).max(ground + self.climb * tau + SHEET_FLOOR);
        p
    }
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
    /// REMASTER rain (#770 phase 5): the cars near the camera carry running drops (the Car water option, "Full"); set by
    /// the hosts with `remaster`. False: `Session::step_water` runs no drops. Looks only; default on
    pub car_water: bool,
    /// CHEAT ramlosa / h2o (`0x445fb9`, #317): both rear wheels spawn smoke on every spawn, whatever the surface or
    /// slip ("bubbles"); set every frame by the session
    pub bubbles: bool,
    /// REMASTER rain (#767 phase 5): where the followed car is (game space; set every frame by the session): a car further
    /// from it throws fewer spray drops (`SPRAY_LOD_NEAR` .. `SPRAY_LOD_FAR`). None = every car throws all of them
    pub focus: Option<Vec3>,
    /// particles spawned so far: smoke (incl. dirt), grass, sparks, spray mist, spray drops (headless checks)
    pub spawned: [usize; 5],
    /// REMASTER rain (#767 phase 3): the water sheets behind the tyres as they are now (two strips per spraying wheel;
    /// rebuilt in every `step`, game space turned to view space as `sprites` does)
    sheets: Vec<Sprite>,
    /// REMASTER rain (#767 phase 3): per racer and wheel, the metres of water its sheet has carried off (the streaks' scroll)
    sheet_run: Vec<[f32; 4]>,
}

/// Watcom `rand()`: 0..=32767.
fn rand(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
    ((*seed >> 16) & 0x7fff) as f32
}

impl Effects {
    pub fn new(racers: usize) -> Effects {
        Effects { rings: (0..racers).map(|_| Default::default()).collect(), spawn_clock: 0.0, since_spawn: 0.0, spark_frame: 0, seed: 1, layers: FxLayers::default(), smoke: true, sparks: true, remaster: false, car_water: true, bubbles: false, focus: None, spawned: [0; 5], sheets: Vec::new(), sheet_run: vec![[0.0; 4]; racers] }
    }

    pub fn clear(&mut self) {
        self.rings.iter_mut().flatten().for_each(VecDeque::clear);
        self.sheets.clear();
        self.sheet_run.iter_mut().for_each(|r| *r = [0.0; 4]);
    }

    /// Age everything (0x445518), then spawn for each car (0x445f84) at its drawn pose (#374: `Race::view_pose`).
    /// `ground` gives each car's wheel ground points at that pose (game space; 2 and 3 are the rear wheels); `skip` is the
    /// car whose effects are not spawned (the player's in the in-car view, 0x45c6de). REMASTER rain (#656): `puddle` gives how
    /// much each wheel stands in a puddle (0..1, the sim's water map as the wet road draws it: `roadwater::puddle_of`; zeros in
    /// a dry race).
    pub fn step(&mut self, dt: f32, world: &World, cars: &[(&Car, ViewPose, [Vec3; 4], [f32; 4])], skip: Option<usize>) {
        // REMASTER rain (#767 phase 2): each car's wake, for the mist it threw (none in a dry race or in Classic: no mist)
        let wakes: Vec<Wake> = if self.remaster && world.wet { cars.iter().map(|(car, pose, ..)| Wake::of(car, pose)).collect() } else { Vec::new() };
        // REMASTER rain (#767 phase 2): the mist's share of the air's speed it takes in this step
        let follow = 1.0 - (-SPRAY_DRAG.get().max(0.0) * dt).exp();
        for (i, p) in self.rings.iter_mut().enumerate().flat_map(|(i, r)| r.iter_mut().flatten().map(move |p| (i, p))) {
            p.age += dt;
            if p.kind == Kind::Spray {
                p.mist_step(wakes.get(i), follow, dt);
            } else if p.modern {
                // REMASTER: drifting, spinning, growing puffs; ballistic sparks
                p.pos += p.vel * dt;
                p.rot += p.spin * dt;
                if p.kind == Kind::Spark {
                    p.vel.y -= SPARK_GRAVITY.get() * dt;
                    // slowed by the air: the streak shortens as it flies [design choice, after the Shadertoy fountain]
                    p.vel *= (-p.drag * dt).exp();
                    // bounces on the ground it was thrown over
                    if p.pos.y < p.ground && p.vel.y < 0.0 {
                        p.pos.y = p.ground;
                        p.vel.y = -p.vel.y * SPARK_BOUNCE.get();
                        p.vel.x *= SPARK_SLIDE.get();
                        p.vel.z *= SPARK_SLIDE.get();
                    }
                } else if p.kind == Kind::Drop {
                    // REMASTER rain: a falling drop, gone when it lands on the road under it
                    p.vel.y -= SPRAY_DROP_GRAVITY.get() * dt;
                    // #767: slowed by the air (still air: the car's share it kept goes too)
                    p.vel *= (-p.drag * dt).exp();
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
        // REMASTER rain (#767 phase 3): the water sheets behind the tyres, as the cars are drawn now (no rng: the drops,
        // the mist and the smoke stay as they were)
        self.sheets.clear();
        if self.remaster && world.wet {
            for (i, (car, pose, ground, puddle)) in cars.iter().enumerate().filter(|&(i, _)| Some(i) != skip) {
                let vel = car.world_vel();
                let Some(share) = spray_share(vel.length()) else { continue };
                for (w, &at) in ground.iter().enumerate() {
                    let open = if on_wet_paved(car, world, w) { wet_road_open(world, at) } else { 0.0 };
                    if open <= 0.0 {
                        continue;
                    }
                    let Some(run) = self.sheet_run.get_mut(i).map(|r| &mut r[w]) else { continue };
                    let strips = sheet_strips(at, &pose.rot, pose.pos, vel, share, open, w >= 2, puddle[w], *run + (i * 4 + w) as f32 * 37.0);
                    // the streaks ride back with the water
                    if let Some(s) = strips.first().and_then(|s| s.sheet) {
                        *run = (*run + s.len / s.t_end.max(1e-4) * dt) % SHEET_WRAP;
                    }
                    self.sheets.extend(strips);
                }
            }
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
            let mut p = Particle { kind, pos, size, rgb, life, age: 0.0, frame: 0, mirror: false, modern: false, vel: Vec3::ZERO, rot: 0.0, spin: 0.0, ground: ground.y, strength: 1.0, climb: 0.0, drag: 0.0, seed: 0.0 };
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
    /// with `SPRAY_INHERIT` of it and rises 0.2..0.7 m/s, then follows the air (`Wake`, #767 phase 2).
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
        let (size_min, size_max, skew) = (DROP_SIZE_MIN.get(), DROP_SIZE_MAX.get().max(DROP_SIZE_MIN.get()), DROP_SIZE_SKEW.get().max(1.0));
        let (drag, rise_max) = (DROP_DRAG.get().max(0.0), DROP_RISE.get().clamp(0.0, TYRE_R));
        // a fractional count: the whole ones, and one more by chance (`u` 0..1)
        let whole = |n: f32, u: f32| n.max(0.0) as usize + usize::from(u < n.max(0.0).fract());
        // #767 phase 5: fewer drops from a car far from the followed one (the mist is not thinned)
        let lod = self.focus.map_or(1.0, |f| {
            let (near, far) = (SPRAY_LOD_NEAR.get(), SPRAY_LOD_FAR.get().max(SPRAY_LOD_NEAR.get() + 0.1));
            let t = ((pose.pos.distance(f) - near) / (far - near)).clamp(0.0, 1.0);
            1.0 + (SPRAY_DROP_FAR.get().clamp(0.0, 1.0) - 1.0) * t
        });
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
            let rate = SPRAY_DROP_RATE.get() * share * ticks * if rear { 1.0 } else { SPRAY_DROP_FRONT.get() } * lod;
            let n = whole(rate, r(0.5) + 0.5);
            let mut drops = Vec::with_capacity(n);
            for _ in 0..n {
                let tau = (r(0.5) + 0.5) * since;
                // #767: every drop its own size (mostly fine, a few large), its own place up the tyre's rear and its own
                // speed up (the higher it leaves the tread, the steeper), so the streaks fan out instead of running side by
                // side from one line
                let size_u = (r(0.5) + 0.5).powf(skew);
                let lift = r(0.5) + 0.5;
                let up = (up_min + (up_max - up_min) * (0.4 * (r(0.5) + 0.5) + 0.6 * lift)) * (0.5 + 0.5 * share);
                // (each its own share of the car's speed, so the streaks are not all alike; sideways mostly outwards)
                let keep = SPRAY_DROP_INHERIT.get() * (1.0 + r(0.5));
                let v = vel * keep + Vec3::new(0.0, up, 0.0) + out * (drop_out * (0.33 + r(0.67)));
                // up the tyre's rear arc: `rise` over the road, back along the circle
                let rise = rise_max * lift;
                let back = (rise * (2.0 * TYRE_R - rise)).max(0.0).sqrt();
                let start = at + pose.rot * Vec3::new(r(drop_tread), 0.03 + rise, -drop_back - back);
                let climb = vel.y * keep;
                // brightness: ±25 % per drop, large drops brighter
                let shade = (0.75 + 0.5 * (r(0.5) + 0.5)) * (0.85 + 0.3 * size_u);
                let life_u = 0.5 * (r(0.5) + 0.5) + 0.5 * size_u;
                drops.push(Particle {
                    kind: Kind::Drop,
                    // where the tyre was `tau` ago, flown since
                    pos: start - vel * tau + v * tau - Vec3::new(0.0, 0.5 * g * tau * tau, 0.0),
                    size: [size_min + (size_max - size_min) * size_u; 2],
                    rgb: [DROP_R.get() * shade, DROP_G.get() * shade, DROP_B.get() * shade],
                    // (large drops fly longer)
                    life: life_min + (life_max - life_min) * life_u,
                    age: tau,
                    frame: 0,
                    mirror: false,
                    modern: true,
                    vel: v - Vec3::new(0.0, g * tau, 0.0),
                    rot: 0.0,
                    spin: 0.0,
                    // (the road where the drop is: where the tyre was, plus the climb since)
                    ground: at.y - (vel.y - climb) * tau,
                    // (large drops more opaque: 0.6..1.4, about 0.8 on average)
                    strength: share * (0.6 + 0.8 * size_u),
                    climb,
                    // fine drops stall in the air, large ones keep 0.4 of the drag
                    drag: drag * (1.0 - 0.6 * size_u),
                    // #767 phase 5: its cluster's pattern, from draws it already took (a new draw would move the mist's)
                    seed: (size_u * 7.31 + lift * 13.7 + life_u * 3.17).fract(),
                });
            }
            let mut puffs = Vec::new();
            if rear {
                for _ in 0..whole(SPRAY_RATE.get() * share * ticks, r(0.5) + 0.5) {
                    // #767 phase 2: at a random moment of the time since the last spawn, as the drops (where the tyre was
                    // then, moved since: no beads at a low frame rate)
                    let tau = (r(0.5) + 0.5) * since;
                    // behind the tyre's contact, a little up, spread across it
                    let local = Vec3::new(r(0.15), 0.1 + r(0.05).abs(), -0.35 + r(0.15));
                    let spread = pose.rot * Vec3::new(r(0.4), 0.0, r(0.5) - 0.5);
                    let v = vel * SPRAY_INHERIT.get() + Vec3::new(0.0, 0.45 + r(0.25), 0.0) + spread;
                    puffs.push(Particle {
                        kind: Kind::Spray,
                        pos: at + pose.rot * local - (vel - v) * tau,
                        size: [size * (0.8 + r(0.2)); 2],
                        rgb: [0.95, 0.96, 0.98],
                        // (#767 phase 2: it lingers 1.5..2.5 s)
                        life: 2.0 + r(0.5),
                        age: tau,
                        frame: 0,
                        mirror: false,
                        modern: true,
                        vel: v,
                        rot: 0.0,
                        spin: 0.0,
                        ground: at.y,
                        strength: 0.4 + 0.6 * share,
                        climb: 0.0,
                        drag: 0.0,
                        seed: r(0.5) + 0.5,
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
                drag: 0.0,
                seed: 0.0,
            };
            self.spawned[2] += 1;
            if self.remaster {
                self.spawn_spark_shower(i, car, pose, point, strength, frames, ground);
                continue;
            }
            push(&mut self.rings[i][2], p, RING);
        }
    }

    /// REMASTER: a contact throws a fan of fine hot streaks backwards: a quarter of the
    /// car's velocity plus a push in a flat fan in the vertical plane behind the car, falling under
    /// gravity and drag and bouncing on the ground [design choice, motion and look after a Shadertoy
    /// spark fountain: fan angle, 0..22 % speed spread, staggered launches, slowing flight, ramp
    /// in `sprites`].
    #[allow(clippy::too_many_arguments)]
    fn spawn_spark_shower(&mut self, i: usize, car: &Car, pose: &ViewPose, point: Vec3, strength: f32, frames: usize, ground: f32) {
        let origin = pose.pos + pose.rot * Vec3::new(point.x, point.y - 0.3, point.z);
        let side = if point.x > 0.0 { 1.0 } else { -1.0 };
        let n = SPARKS_MIN.get() + (SPARKS_MAX.get().saturating_sub(SPARKS_MIN.get()) as f32 * strength) as usize;
        // the launches of one contact are spread over the spawn tick: each spark left `lead` seconds ago
        let tick = 1.0 / SPAWN_HZ_MODERN.get().max(0.1);
        for _ in 0..n {
            let mut r = |s: f32| (rand(&mut self.seed) - 16384.0) * 6.103_515_6e-5 * s;
            // fan: elevation from straight back with cos = sqrt(1 - a), a in [MIN, MIN + SPREAD]
            let a = (SPARK_FAN_MIN.get() + SPARK_FAN_SPREAD.get() * (r(0.5) + 0.5)).clamp(0.0, 1.0);
            let jitter = SPARK_FAN_JITTER.get() * (side * r(1.0).abs() + 0.5 * r(1.0));
            let dir = Vec3::new(jitter, a.sqrt(), -(1.0 - a).sqrt()).normalize();
            let speed = (4.0 + 10.0 * strength) * (1.0 + SPARK_SPEED_RAND.get() * (r(0.5) + 0.5));
            let mut vel = car.world_vel() * SPARK_INHERIT.get() + pose.rot * dir * speed;
            let lead = (r(0.5) + 0.5) * tick;
            let pos = origin + pose.rot * Vec3::new(0.0, 0.0, r(0.15)) + vel * lead;
            vel.y -= SPARK_GRAVITY.get() * lead;
            let w = 0.006 + 0.006 * strength;
            let life = 0.15 + r(0.125).abs() * 2.0;
            self.spark_frame = (self.spark_frame + 1) % frames;
            let p = Particle {
                kind: Kind::Spark,
                pos,
                size: [w; 2],
                rgb: [1.0, 0.85, 0.5],
                life,
                age: lead,
                frame: self.spark_frame,
                mirror: false,
                modern: true,
                vel,
                rot: 0.0,
                spin: 0.0,
                ground,
                strength: 1.0,
                climb: 0.0,
                drag: SPARK_DRAG.get(),
                seed: 0.0,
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
                // REMASTER rain: the mist rides with the lit smoke (its look is computed), the drops are streaks; only drawn in Remaster (a switch
                // to Classic hides them)
                Kind::Spray | Kind::Drop if !self.remaster => continue,
                Kind::Spray => (&fx.smoke, false),
                Kind::Drop => {
                    // fading out over its life, stronger the faster the car threw it
                    let a = (1.0 - p.age / p.life).clamp(0.0, 1.0).powf(1.5) * SPRAY_DROP_ALPHA.get() * p.strength;
                    let color = [p.rgb[0], p.rgb[1], p.rgb[2], a];
                    out.push(Sprite { pos: p.pos * flip, half: p.size, layer: 0.0, color, additive: false, mirror: false, lit: false, rot: 0.0, streak: Some(p.vel * flip), ground: p.ground, pull: 0.0, side: 0.0, spray: true, drop: Some(DropSprite { age: p.age, spent: (p.age / p.life).clamp(0.0, 1.0), seed: p.seed }), jet: None, mist: None, sheet: None });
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
            let mut sprite = Sprite { pos: p.pos * flip, half: p.size, layer: 0.0, color: [p.rgb[0], p.rgb[1], p.rgb[2], 1.0], additive, mirror: p.mirror, lit: false, rot: 0.0, streak: None, ground: 0.0, pull: 0.0, side: 0.0, spray: false, drop: None, jet: None, mist: None, sheet: None };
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
                sprite.half = [(p.vel.length() * SPARK_STREAK.get()).max(p.size[0]).min(SPARK_STREAK_MAX.get()), p.size[1] * SPARK_WIDEN];
                // full brightness to half its life, then out; cools from yellow-orange to deep red (a Shadertoy
                // fountain's ramp, linear (0.5f+0.4, 0.5f^2+0.05, 0.2f^2) with f = 1 - t, in gamma space like the rest)
                let f = (1.0 - t).clamp(0.0, 1.0);
                sprite.color[3] = (2.0 * f).min(1.0);
                sprite.color[0] = (0.5 * f + 0.4).powf(0.4545);
                sprite.color[1] = (0.5 * f * f + 0.05).powf(0.4545);
                sprite.color[2] = (0.2 * f * f).powf(0.4545);
            } else if p.modern {
                // REMASTER: the frames play over the whole life; quick fade in, long fade out
                frame = (t * set.len() as f32) as usize;
                sprite.lit = true;
                sprite.rot = p.rot;
                sprite.ground = p.ground;
                sprite.additive = false;
                if p.kind == Kind::Spray {
                    // REMASTER rain (#201 phase 4b, #767 phase 2): a flat haze that spreads to SPRAY_END_SIZE with the square
                    // root of its age and thins as it does (`SPRAY_THIN`: a thick cloud at the car, a thin haze behind);
                    // quick in, long fade; stronger with the speed it was thrown at. Its look is computed (shader.wgsl
                    // `mist_density`), not the smoke frames: `mist` is its noise phase, its own and moving with its age
                    sprite.spray = true;
                    let end = SPRAY_END_SIZE.get().max(1.0);
                    let grow = (1.0 + (end * end - 1.0) * t.clamp(0.0, 1.0)).sqrt();
                    sprite.half = [p.size[0] * grow, p.size[1] * grow * SPRAY_FLAT.get()];
                    sprite.color[3] = (p.age / MIST_FADE_IN).min(1.0) * (1.0 - t).powf(1.5) * SPRAY_ALPHA.get() * p.strength * grow.powf(-SPRAY_THIN.get().max(0.0));
                    sprite.mist = Some((p.seed * 4096.0).floor() + (p.age * SPRAY_CHURN.get() / MIST_TIME).clamp(0.0, 0.999));
                } else {
                    sprite.color[3] = (t / 0.08).min(1.0) * (1.0 - t).powf(1.3) * 0.85 * (0.4 + 0.6 * p.strength);
                }
            }
            sprite.layer = set[frame.min(set.len() - 1)] as f32;
            out.push(sprite);
        }
        // REMASTER rain (#767 phase 3): the tyres' water sheets (a switch to Classic hides them, as the drops)
        if self.remaster {
            out.extend(self.sheets.iter().copied());
        }
        out
    }

    /// REMASTER rain (#767 phase 3): the water sheets' strips now (headless checks, tests)
    pub fn sheets(&self) -> &[Sprite] {
        &self.sheets
    }

    /// REMASTER rain (#767 phase 2): every live mist puff's height over the road it was thrown on (tests)
    #[cfg(test)]
    pub(crate) fn mist_heights(&self) -> Vec<f32> {
        self.rings.iter().flatten().flatten().filter(|p| p.kind == Kind::Spray).map(|p| p.pos.y - p.ground).collect()
    }

    /// REMASTER rain: every live spray drop's height over the road under it (tests)
    #[cfg(test)]
    pub(crate) fn drop_heights(&self) -> Vec<f32> {
        self.rings.iter().flatten().flatten().filter(|p| p.kind == Kind::Drop).map(|p| p.pos.y - p.ground).collect()
    }

    /// (#767 phase 5, tests) the most drops one car has in the air (a ring at `RING_DROPS` drops its oldest early).
    #[cfg(test)]
    pub(crate) fn fullest_drop_ring(&self) -> usize {
        self.rings.iter().map(|r| r[4].len()).max().unwrap_or(0)
    }
}

fn push(ring: &mut VecDeque<Particle>, p: Particle, cap: usize) {
    if ring.len() >= cap {
        ring.pop_front();
    }
    ring.push_back(p);
}

/// REMASTER rain (#767 phase 3) [design choice]: the two strips of the water sheet behind the wheel whose ground point is
/// `at` (game space) on the car at `pos` / `rot` moving at `vel`, spraying `share` (0..1 by its speed, `spray_share`) on a
/// road `open` to the rain (`wet_road_open`); `puddle` 0..1 under a front wheel. The strips are the spray drops' launch
/// cone (`Effects::spawn_spray`, the same tunables, its random parts at their means; but from the tyre's rear arc itself,
/// `SHEET_BACK` behind it, where the drops start `DROP_BACK` off it, under the tyre): the water leaves the tread
/// `DROP_TREAD` wide, up the tyre's rear arc to `DROP_RISE`, with `SPRAY_DROP_INHERIT` of the car's velocity, up
/// `DROP_UP_MIN..MAX` (the higher on the tyre the steeper) and -1/3 .. 1 of `DROP_OUT` outwards (the outer side of the
/// tread the furthest, so the sheet fans; #656: a front wheel in a puddle `DROP_OUT_PUDDLE_FRONT` times that, the wide
/// side sheet, which is also thrown up by `SHEET_PUDDLE_RISE` of its speed outwards). `SHEET_LEN_MIN..MAX` long by the
/// speed (to `SHEET_PUDDLE_LEN` in a puddle), `SHEET_ALPHA` x share x open strong, a front wheel's `SHEET_FRONT` of it out
/// of a puddle and `SHEET_PUDDLE_ALPHA` times it in a full one. `run` is the streaks' scroll. View space sprites; none
/// when the sheet would not show.
#[allow(clippy::too_many_arguments)]
fn sheet_strips(at: Vec3, rot: &glam::Mat3, pos: Vec3, vel: Vec3, share: f32, open: f32, rear: bool, puddle: f32, run: f32) -> Vec<Sprite> {
    let puddle = if rear { 0.0 } else { puddle.clamp(0.0, 1.0) };
    let alpha = SHEET_ALPHA.get() * share * open * if rear { 1.0 } else { SHEET_FRONT.get() + (SHEET_PUDDLE_ALPHA.get() - SHEET_FRONT.get()) * puddle };
    if alpha < 1e-3 {
        return Vec::new();
    }
    let (up_min, up_max) = (DROP_UP_MIN.get(), DROP_UP_MAX.get().max(DROP_UP_MIN.get()));
    let rise_max = DROP_RISE.get().clamp(0.0, TYRE_R);
    let drop_out = DROP_OUT.get() * (1.0 + (DROP_OUT_PUDDLE_FRONT.get() - 1.0) * puddle);
    // outwards: level, away from the car's middle (as the drops)
    let side = if (rot.transpose() * (at - pos)).x < 0.0 { -1.0 } else { 1.0 };
    let right = *rot * Vec3::X;
    let out = Vec3::new(right.x, 0.0, right.z).normalize_or_zero() * side;
    // where the water leaves the tyre's rear arc at `lift` 0..1 (car space, off the ground point), and how fast upwards
    let start = |lift: f32| {
        let rise = rise_max * lift;
        Vec3::new(0.0, 0.03 + rise, -SHEET_BACK.get() - (rise * (2.0 * TYRE_R - rise)).max(0.0).sqrt())
    };
    let up = |lift: f32| (up_min + (up_max - up_min) * (0.2 + 0.6 * lift)) * (0.5 + 0.5 * share);
    let (low, high) = (*rot * start(0.0), *rot * start(1.0));
    let p0 = at + (low + high) * 0.5;
    // the middle line's velocity seen from the car: the car leaves the water behind
    // (a puddle's side sheet is also thrown up, the further out the steeper: a wing, where the drops stay flat)
    let wing = out + Vec3::Y * (SHEET_PUDDLE_RISE.get() * puddle);
    // (the drops leave -1/3 .. 1 of `drop_out` outwards: the sheet's middle line at 1/3 and its edges 2/3 to either side;
    // a puddle's side sheet is the outer part of that only, 0.2 .. 1, or its body would lie along the car's sill)
    let (mid, half) = (0.33 + 0.27 * puddle, 0.67 - 0.27 * puddle);
    let v = vel * (SPRAY_DROP_INHERIT.get() - 1.0) + Vec3::new(0.0, up(0.5), 0.0) + wing * (drop_out * mid);
    let fan = wing * (drop_out * half);
    let len = SHEET_LEN_MIN.get() + (SHEET_LEN_MAX.get() - SHEET_LEN_MIN.get()) * share;
    let len = (len + (SHEET_PUDDLE_LEN.get() - len) * puddle).max(0.05);
    let t_end = len / (v + fan).length().max(0.1);
    let tail = (SHEET_TAIL.get() + (SHEET_PUDDLE_TAIL - SHEET_TAIL.get()) * puddle).max(0.05);
    let flip = Vec3::new(1.0, 1.0, -1.0);
    let strip = |across: Vec3, fan: Vec3, curl: f32| Sprite {
        pos: p0 * flip,
        half: [0.0; 2],
        layer: 0.0,
        color: [DROP_R.get(), DROP_G.get(), DROP_B.get(), alpha],
        additive: false,
        mirror: false,
        lit: false,
        rot: 0.0,
        streak: Some(v * flip),
        ground: at.y,
        pull: 0.0,
        side: 0.0,
        spray: true,
        drop: None,
        jet: None,
        mist: None,
        sheet: Some(SheetSprite { across: across * flip, fan: fan * flip, t_end, len, run, climb: -vel.y, tail, curl }),
    };
    vec![
        // flat: across the tread, fanning outwards
        strip(right * (side * DROP_TREAD.get()), fan, SHEET_PUDDLE_RISE.get() * puddle * drop_out * half * SHEET_CURL),
        // upright: up the tyre's rear arc, the top the steepest
        strip((high - low) * 0.5, Vec3::new(0.0, (up(1.0) - up(0.0)) * 0.5, 0.0), 0.0),
    ]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// REMASTER rain (#767 phase 2): the mist behind a car going straight along +z at `speed` (m/s), one puff per seed, after
    /// `secs`: each puff's height over the road and its distance off the centreline (it started 0.8 m off).
    fn mist_after(speed: f32, secs: f32) -> Vec<(f32, f32)> {
        let dt = 1.0 / 60.0;
        let follow = 1.0 - (-SPRAY_DRAG.get() * dt).exp();
        let vel = Vec3::new(0.0, 0.0, speed);
        let from = SPRAY_PLUME_SPEED.get();
        let plume = ((speed - from) / (SPRAY_PLUME_FULL.get() - from)).clamp(0.0, 1.0);
        (0..40)
            .map(|k| {
                let mut wake = Wake { pos: Vec3::ZERO, rot: glam::Mat3::IDENTITY, vel, back: -2.0, lift: speed * SPRAY_WAKE_LIFT.get() * plume };
                let mut p = Particle {
                    kind: Kind::Spray,
                    pos: Vec3::new(0.8, 0.1, -1.6),
                    size: [0.5; 2],
                    rgb: [1.0; 3],
                    life: 2.5,
                    age: 0.0,
                    frame: 0,
                    mirror: false,
                    modern: true,
                    vel: vel * SPRAY_INHERIT.get() + Vec3::new(0.0, 0.45, 0.0),
                    rot: 0.0,
                    spin: 0.0,
                    ground: 0.0,
                    strength: 1.0,
                    climb: 0.0,
                    drag: 0.0,
                    seed: (k as f32 + 0.5) / 40.0,
                };
                for _ in 0..(secs * 60.0) as usize {
                    p.mist_step(Some(&wake), follow, dt);
                    wake.pos += vel * dt;
                }
                (p.pos.y, p.pos.x)
            })
            .collect()
    }

    /// REMASTER rain (#767 phase 3): the water sheet behind a tyre starts on the tread at the tyre's rear, runs back along
    /// the drops' launch cone and fans outwards; a front wheel in a puddle throws a wide, rising side sheet.
    #[test]
    fn sheet_follows_the_launch_cone() {
        let rot = glam::Mat3::IDENTITY;
        let vel = Vec3::new(0.0, 0.0, 50.0);
        // (view space: z negated) a strip's point in game space, relative to the wheel's ground point
        let at = |s: &Sprite, wheel: Vec3, x: f32, u: f32| {
            let p = s.sheet.unwrap().point(s.pos, s.streak.unwrap(), s.ground, x, u);
            Vec3::new(p.x, p.y, -p.z) - wheel
        };
        for side in [-1.0, 1.0] {
            let wheel = Vec3::new(0.8 * side, 0.0, -1.3);
            let strips = sheet_strips(wheel, &rot, Vec3::ZERO, vel, 1.0, 1.0, true, 0.0, 0.0);
            assert_eq!(strips.len(), 2, "a flat and an upright strip");
            for s in &strips {
                assert!(s.spray && (s.color[3] - SHEET_ALPHA.get()).abs() < 1e-5);
                for x in [-1.0, 0.0, 1.0] {
                    let (start, end) = (at(s, wheel, x, 0.0), at(s, wheel, x, 1.0));
                    assert!(start.x.abs() <= DROP_TREAD.get() + 1e-3, "starts on the tread: {start}");
                    assert!(start.y > 0.0 && start.y < 0.2 && start.z <= 1e-4 && start.z > -TYRE_R, "starts on the tyre's rear: {start}");
                    let back = start.z - end.z;
                    assert!(back > SHEET_LEN_MIN.get() && back < SHEET_LEN_MAX.get() + 0.01, "{back} m long");
                    assert!(end.y > 0.0 && end.y < 0.5, "ends {} m over the road", end.y);
                }
            }
            // the flat strip's outer edge moves away from the car, more than its inner one
            let (o0, o1, i1) = (at(&strips[0], wheel, 1.0, 0.0), at(&strips[0], wheel, 1.0, 1.0), at(&strips[0], wheel, -1.0, 1.0));
            assert!((o1.x - o0.x) * side > 0.05 && (o1.x - i1.x) * side > 2.0 * DROP_TREAD.get(), "{o0} {o1} {i1}");
        }
        // a front wheel: weaker on plain wet road; in a puddle a side sheet several times wider that rises
        let wheel = Vec3::new(0.8, 0.0, 1.3);
        let plain = sheet_strips(wheel, &rot, Vec3::ZERO, vel, 1.0, 1.0, false, 0.0, 0.0);
        let puddle = sheet_strips(wheel, &rot, Vec3::ZERO, vel, 1.0, 1.0, false, 1.0, 0.0);
        let width = |s: &Sprite| at(s, wheel, 1.0, 1.0).x - at(s, wheel, -1.0, 1.0).x;
        assert!(plain[0].color[3] < SHEET_ALPHA.get() && puddle[0].color[3] > plain[0].color[3]);
        // (the fan grows about 0.6 x `DROP_OUT_PUDDLE_FRONT`, so the bound follows that tunable: a fixed ratio went stale
        // when it was re-tuned from 16 to 4.45, #771)
        let wider = (0.5 * DROP_OUT_PUDDLE_FRONT.get()).max(1.2);
        assert!(width(&puddle[0]) > wider * width(&plain[0]), "{} against {}", width(&puddle[0]), width(&plain[0]));
        assert!(at(&puddle[0], wheel, 1.0, 1.0).y > at(&plain[0], wheel, 1.0, 1.0).y + 0.2);
        // (a rear wheel's sheet does not change in a puddle, as its drops)
        let rear = |p: f32| sheet_strips(Vec3::new(0.8, 0.0, -1.3), &rot, Vec3::ZERO, vel, 1.0, 1.0, true, p, 0.0)[0].sheet.unwrap().fan;
        assert_eq!(rear(0.0), rear(1.0));
        // none under cover or at a standstill
        assert!(sheet_strips(wheel, &rot, Vec3::ZERO, vel, 1.0, 0.0, true, 0.0, 0.0).is_empty());
        assert!(sheet_strips(wheel, &rot, Vec3::ZERO, vel, 0.0, 1.0, true, 0.0, 0.0).is_empty());
        assert!(spray_share(SPRAY_MIN_SPEED.get()).is_none());
    }

    #[test]
    fn mist_rises_into_a_plume_only_at_speed() {
        let top = |v: &[(f32, f32)]| v.iter().map(|p| p.0).fold(0.0, f32::max);
        // 90 km/h: under `SPRAY_PLUME_SPEED`, a low haze
        let slow = mist_after(25.0, 0.6);
        assert!(top(&slow) < 0.6, "the mist at 90 km/h rises {:.2} m", top(&slow));
        // 216 km/h: a plume near `SPRAY_PLUME_HEIGHT`, never well over it, most of the mist in its lower 0.6
        let fast = mist_after(60.0, 0.6);
        let h = SPRAY_PLUME_HEIGHT.get();
        assert!(top(&fast) > 0.7 * h && top(&fast) < 1.25 * h, "the plume at 216 km/h tops out at {:.2} m", top(&fast));
        let low = fast.iter().filter(|p| p.0 < 0.6 * h).count();
        assert!(low * 2 > fast.len(), "{low} of {} puffs under 0.6 of the plume's height", fast.len());
        // the wake drew it towards the centreline, and no puff lies under the road
        assert!(fast.iter().all(|p| p.1 < 0.8 && p.1 > 0.0), "{fast:?}");
        assert!(slow.iter().chain(&fast).all(|p| p.0 >= MIST_FLOOR - 1e-4));
        // left behind in still air it sinks back, but lingers over the road
        let late = mist_after(60.0, 2.5);
        assert!(top(&late) < top(&fast) && top(&late) > 0.3 * h, "after 2.5 s the plume is {:.2} m high", top(&late));
    }
}
