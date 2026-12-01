//! wgpu renderer: sky pass, one textured triangle pipeline, one line pipeline, a 2D texture
//! array. Colours are kept in gamma space end to end (non-sRGB textures and targets), as the
//! original's D3D5/Glide output did.

use crate::pick::edges;
use crate::wire::{self, WireStats, WireStyle};
use crate::fx::Sprite;
use crate::scene::{HaloInst, HaloStrip, LampLight, Look, PointLights, PropLamps, Scene, Vertex, CAR_MESHES, TEX};
use crate::ui::{Atlas, Canvas, Rect, UiVertex, ATLAS};
use crate::ui_sdf::SdfAtlas;
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::cell::{Cell, OnceCell, RefCell};
use wgpu::util::DeviceExt;

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// REMASTER: the HDR scene and bloom targets (linear light, values above 1 kept)
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// REMASTER velocity blur (#690): the scene pass's second target, the car shadows' factor (shader.wgsl `px_shade`)
const SHADE: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// REMASTER: `Globals.env.w` bit of a draw into the HDR target: the shaders output linear,
/// unclamped colour
const LINEAR_FLAG: u32 = 8;
/// REMASTER: `Globals.env.w` bit of an HDR view with bloom and smooth halos: halos draw a hot
/// core over the bloom threshold and a faint tail (fs_halo_remaster, 09-remaster 9.11)
const HALO_BLOOM_FLAG: u32 = 32;
/// REMASTER: `Globals.env.w` bit of a view that samples the car shadow map (set per view,
/// fs_remaster)
const SHADOW_FLAG: u32 = 128;
/// REMASTER car shadows [design choice]: map size, cars farther than `SHADOW_RANGE` from the
/// camera are left out of the fit (they cast into the map only if inside it), the margin
/// around the cars' centres, the depth bias (metres) and the largest sun slant from vertical
/// the map is set up for.
const SHADOW_SIZE: u32 = 2048;
motor_tune::tunable! {
    /// Cars farther than this from the camera are left out of the car shadow map fit (they cast into it only if they fall inside it).
    /// range: 20..400
    /// unit: m
    /// area: Graphics/Shadows
    SHADOW_RANGE: f32 = 400.0;
    /// Margin around the cars' centres when the car shadow map is fitted.
    /// range: 0..20
    /// unit: m
    /// area: Graphics/Shadows
    SHADOW_MARGIN: f32 = 4.5;
    /// Smallest radius the car shadow map covers, however close the cars are together.
    /// range: 1..40
    /// unit: m
    /// area: Graphics/Shadows
    SHADOW_MIN_RADIUS: f32 = 8.0;
    /// Depth bias of the car shadow lookup. Too small speckles the cars, too large detaches the shadow.
    /// range: 0..0.5
    /// unit: m
    /// area: Graphics/Shadows
    SHADOW_BIAS: f32 = 0.08;
}
// REMASTER overhead car shadow [design choice]: on tracks darker than `OVERHEAD_DARKNESS`
// (`Look::darkness`: 1, 3, 7, 8) the map looks straight down instead of along the MYW sun, which
// cannot tell dusk from night (9.15). The shadow gets a soft edge of `OVERHEAD_SOFT` metres and
// the shader's fixed `OVERHEAD_WORLD` strength; lit objects are not shadowed.
motor_tune::tunable! {
    /// Tracks darker than this (`Look::darkness`, or a night drawn darker, `Night::amount`) cast the car shadow straight down
    /// instead of along the MYW sun.
    /// range: 0..1
    /// area: Graphics/Shadows
    OVERHEAD_DARKNESS: f32 = 0.3;
    /// Time of day: over how much more night (`Night::amount` above `OVERHEAD_DARKNESS`) the overhead car shadow fades in when a
    /// night is drawn darker than the track's own (#444 phase 7).
    /// range: 0..0.5
    /// area: Graphics/Time of day
    OVERHEAD_RAMP: f32 = 0.04;
    /// Time of day: over how much night (`Night::amount` from 0) the street lamps' shadow on the world fades in when a night is
    /// drawn darker than the track's own (#444 phase 7).
    /// range: 0..1
    /// area: Graphics/Time of day
    LAMP_SHADOW_RAMP: f32 = 0.3;
    /// Soft edge of the overhead car shadow.
    /// range: 0..5
    /// unit: m
    /// area: Graphics/Shadows
    OVERHEAD_SOFT: f32 = 1.0;
    /// Strength of the overhead car shadow on the world (the shader's fixed value).
    /// range: 0..1
    /// area: Graphics/Shadows
    OVERHEAD_WORLD: f32 = 0.55;
}
/// REMASTER world sun shadows (#444 phase 6, 09-remaster 9.15): `Globals.env.w` bit of a view that samples the cascades
const CASCADE_FLAG: u32 = 8192;
/// REMASTER world sun shadows: edge of each cascade (texels) and their count (shader.wgsl `CascadeU`).
const CASCADE_SIZE: u32 = 2048;
const CASCADES: usize = 3;
/// REMASTER world sun shadows (#444 phase 6 stage B): the cars also cast into the first this many cascades, in layers of
/// their own after the world's (`CASCADES + n` at layer `n`'s matrix): sharper than the car map there (about 2 and 8 cm a
/// texel against its 3 cm on the grid and 15 cm or more once the field spreads out); past them the car map. Cars only, so
/// the velocity blur can divide out exactly what they cast.
const CAR_CASCADES: usize = 2;
// REMASTER world sun shadows (#444 phase 6) [design choice]: the world, its fill and the scene objects cast into three
// cascades along the live sun (`Look::sun_dir`), each a sphere round its slice of the main view's frustum; every sun shadow
// on the world (cars' too) darkens by today's car-shadow strength, capped by the 1998 light's own sun share.
motor_tune::tunable! {
    /// World sun shadows: 1 = the world, the fill and the scene objects cast sun shadows (cascades) on the world, grass,
    /// cars and props; 0 = only the cars cast (before #444 phase 6).
    /// range: 0..1
    /// area: Graphics/Shadows
    WORLD_SHADOWS: f32 = 1.0;
    /// World sun shadows: the first cascade covers the view from the camera to this depth.
    /// range: 4..60
    /// unit: m
    /// area: Graphics/Shadows
    CASCADE_NEAR: f32 = 15.0;
    /// World sun shadows: the second cascade ends at this depth.
    /// range: 20..200
    /// unit: m
    /// area: Graphics/Shadows
    CASCADE_MID: f32 = 55.0;
    /// World sun shadows: the last cascade ends at this depth; past it the shadows have faded out.
    /// range: 60..600
    /// unit: m
    /// area: Graphics/Shadows
    CASCADE_FAR: f32 = 200.0;
    /// World sun shadows: the shadows fade out over this distance before `CASCADE_FAR`.
    /// range: 1..100
    /// unit: m
    /// area: Graphics/Shadows
    CASCADE_FADE: f32 = 25.0;
    /// World sun shadows: depth bias of the lookup, in texels of the cascade (larger in the far cascades by their texel).
    /// range: 0..6
    /// area: Graphics/Shadows
    CASCADE_BIAS: f32 = 1.5;
    /// World sun shadows: a sun shadow on the world darkens by at most this times the 1998 light's sun share there (the
    /// light split's directional share), and never more than a car's shadow does today: authored shade under bridges and
    /// in tunnels has little sun share left, so it does not go double dark.
    /// range: 0..6
    /// area: Graphics/Shadows
    SUN_SHADOW_SHARE_K: f32 = 2.0;
    /// World sun shadows: where the probes see this share of the sky straight above or less (0 = none, 1 = all of it), the
    /// place counts as covered and keeps its baked light: the lower walls of the Olympos tunnel see over half of it through
    /// the light slots (#665). 0 with `CASCADE_OPEN_FULL` 0.5 = the rain shelter's rule, as before #665.
    /// range: 0..1
    /// area: Graphics/Shadows
    CASCADE_OPEN_MIN: f32 = 0.75;
    /// World sun shadows: from this open share up the world takes the sun's shade in full; between `CASCADE_OPEN_MIN` and
    /// here it ramps in.
    /// range: 0..1
    /// area: Graphics/Shadows
    CASCADE_OPEN_FULL: f32 = 0.95;
    /// Unshade (#691): how much of the 1998 authored shade (the tracks' negative lights, baked into the corner colours) the
    /// world loses where the moving sun shadows stand in: 1 = all of it, 0 = the bake as it is (as before #691). In the
    /// open it goes at every distance, under cover only within the cascades; the night tracks' overhead mode, views without
    /// the world sun shadows and `Shade off` cover boxes keep it. With it go the 1998 shadow polygons (painted darker under
    /// decks and gantries, `lightsplit::shadow_patches`).
    /// range: 0..1
    /// area: Graphics/Shadows
    WORLD_UNSHADE: f32 = 1.0;
    /// World sun shadows: they fade in from the sun at `CASCADE_SUN_START`° above the horizon to full at this elevation.
    /// range: 3..30
    /// unit: °
    /// area: Graphics/Shadows
    CASCADE_SUN_FULL: f32 = 8.0;
    /// World sun shadows: 1 = the cars cast into the two near cascades (sharp mid-race), the car map only past them;
    /// 0 = the car map everywhere (#444 phase 6 stage A).
    /// range: 0..1
    /// area: Graphics/Shadows
    CASCADE_CARS: f32 = 1.0;
    /// World sun shadows: how deep the dry clouds' shadow is on the world, grass and skid marks within the cascades, as a
    /// share of a sun shadow's (1 = the same rule as a building's shadow; without the cascades `CLOUD_WORLD` stays).
    /// range: 0..1
    /// area: Graphics/Shadows
    CASCADE_CLOUDS: f32 = 1.0;
}
/// World sun shadows: no cascades with the sun under this elevation (degrees; the car map's own limit, `sun.y` 0.05).
const CASCADE_SUN_START: f32 = 3.0;
// REMASTER light split (#444 phase 2, lightsplit.rs, 09-remaster 9.48) [design choice]: the baked world light by source,
// each source's share scaled by its gain in `fs_remaster` (`Globals::split`). All at 1 = the bake as it is.
motor_tune::tunable! {
    /// World light split: gain of the baked ambient (sky and bounce) share of the world's light. 1 = the bake.
    /// range: 0..2
    /// area: Graphics/World light
    WORLD_GAIN_SKY: f32 = 1.0;
    /// World light split: gain of the baked directional (sun) share of the world's light. 1 = the bake.
    /// range: 0..2
    /// area: Graphics/World light
    WORLD_GAIN_SUN: f32 = 1.0;
    /// World light split: gain of the baked lamp share (the MYW positive lights' pools) of the world's light. 1 = the bake.
    /// range: 0..2
    /// area: Graphics/World light
    WORLD_GAIN_LAMP: f32 = 1.0;
}
// REMASTER local lights (#444 phase 4, 09-remaster 9.48) [design choice]: the dynamic lights on a world surface that has
// light shares (`Globals::wlight`, shader `world_lit`): summed in linear light over the bake with the smoothed normals and
// the material's hue, and a car's shadow under a street lamp takes the lamps' share of the light.
motor_tune::tunable! {
    /// World local lights: 1 = headlights, brake lights and prop lights on the world are summed in linear light over the
    /// baked light, with smoothed normals and the surface's colour; 0 = added in gamma space on flat faces (before #444
    /// phase 4).
    /// range: 0..1
    /// area: Graphics/World light
    WORLD_LIGHT_LINEAR: f32 = 1.0;
    /// World local lights: how much of the surface's colour (estimated from the bake) a dynamic light takes; 0 = white.
    /// range: 0..1
    /// area: Graphics/World light
    WORLD_TINT: f32 = 0.5;
    /// World local lights: share of the lamps' part of the baked light that a car's lamp shadow takes away (with
    /// World local lights on; off, the old estimate `LampLightTune::shadow` applies).
    /// range: 0..1.5
    /// area: Graphics/World light
    LAMP_SHADOW_SHARE: f32 = 1.0;
    /// World local lights: gain of the car lights (headlights, tail and brake lights) on the world in linear light (with
    /// World local lights on), so a beam's hot spot on a dark road is as bright as it was added in gamma space (a car's two
    /// headlights no longer double up there); the cars lit by them keep theirs.
    /// range: 0..12
    /// area: Graphics/World light
    WORLD_LIGHT_GAIN: f32 = 7.0;
    /// World local lights: gain of the scene objects' lights (blinkers, flashing cones) on the world in linear light (with
    /// World local lights on); the cars lit by them keep `PROP_LIGHT_GAIN`.
    /// range: 0..12
    /// area: Graphics/World light
    WORLD_PROP_GAIN: f32 = 3.0;
}
// REMASTER street-lamp pools (#444 phase 4 stage C, 09-remaster 9.48) [design choice]: near the camera the baked lamp share
// of a world surface is replaced by the MYW positive lights that made it, lit per pixel on the smoothed normal with the
// track's fitted formula (`world_pools`, `Globals::pools`, shader `pool_share`); further away the bake, with a soft hand-over.
motor_tune::tunable! {
    /// Street-lamp pools: 1 = near the camera the street lamps' pools on the world are lit per pixel (round and smooth);
    /// 0 = the pools as baked per corner (before #444 phase 4 stage C).
    /// range: 0..1
    /// area: Graphics/World light
    WORLD_POOLS: f32 = 1.0;
    /// Street-lamp pools: gain of the per-pixel pools against the bake's (1 = the 1998 brightness).
    /// range: 0..2
    /// area: Graphics/World light
    POOL_GAIN: f32 = 1.0;
    /// Street-lamp pools: the distance from the camera where the per-pixel pools have handed over to the baked ones
    /// (shorter when the 32 nearest lights do not reach that far).
    /// range: 20..200
    /// unit: m
    /// area: Graphics/World light
    POOL_DISTANCE: f32 = 90.0;
    /// Street-lamp pools: the width of the hand-over from the per-pixel pools to the baked ones.
    /// range: 1..60
    /// unit: m
    /// area: Graphics/World light
    POOL_FADE: f32 = 20.0;
    /// Street-lamp pools, developer test: the index of one pool light (the track's positive MYW lights in file order) that
    /// `POOL_TEST_GAIN` and `POOL_TEST_HZ` act on; -1 = none.
    /// range: -1..80
    /// area: Graphics/World light
    POOL_TEST_LAMP: f32 = -1.0;
    /// Street-lamp pools, developer test: the gain of the light `POOL_TEST_LAMP` (0 = off).
    /// range: 0..2
    /// area: Graphics/World light
    POOL_TEST_GAIN: f32 = 0.0;
    /// Street-lamp pools, developer test: the light `POOL_TEST_LAMP` flickers between its gain and full at this rate; 0 =
    /// steady.
    /// range: 0..20
    /// unit: Hz
    /// area: Graphics/World light
    POOL_TEST_HZ: f32 = 0.0;
}
/// REMASTER street-lamp pools: lights per frame (`world_pools`, shader `pool_light`).
const MAX_POOLS: usize = 32;
// REMASTER night versions (#444 phase 5, 09-remaster 9.48) [design choice]: under the Dynamic sky a sun placed below the
// horizon makes the track's night (`Night`, `night_of`): the car lights, street lamps and the overhead car shadow follow it,
// the world's shares dim (`night_light`) and turn blue, and textures painted lit glow (`scene::is_night_lit`).
motor_tune::tunable! {
    /// Night versions: the sun's elevation (Dynamic sky, placed by hand) below which night begins.
    /// range: -20..20
    /// unit: degrees
    /// area: Graphics/Night
    NIGHT_SUN_START: f32 = 3.0;
    /// Night versions: the sun's elevation (Dynamic sky, placed by hand) at and below which it is full night.
    /// range: -30..10
    /// unit: degrees
    /// area: Graphics/Night
    NIGHT_SUN_FULL: f32 = -9.0;
    /// Night versions, time of day (night tracks): the least the sun travels below the track's own hour between its own
    /// night and full night (a track whose own night is almost full, NeoCity, would have it within 2 degrees, about 10
    /// minutes of game time). As `NIGHT_MOON_RAMP`, so the moon's light and the rest of the night end together.
    /// range: 0..20
    /// unit: degrees
    /// area: Graphics/Night
    NIGHT_SIDE_MIN: f32 = 6.0;
    /// Night versions: what is left at full night of the world's baked ambient light (sky and bounce).
    /// range: 0..1
    /// area: Graphics/Night
    NIGHT_WORLD_SKY: f32 = 0.15;
    /// Night versions: what is left at full night of the world's baked directional light (the moon's light, from where
    /// the 1998 light came).
    /// range: 0..1
    /// area: Graphics/Night
    NIGHT_WORLD_MOON: f32 = 0.08;
    /// Night versions: the world's baked street-lamp light at full night (1 = as baked).
    /// range: 0..2
    /// area: Graphics/Night
    NIGHT_WORLD_LAMP: f32 = 1.0;
    /// Night versions: the colour of the world's light that is not lamp light at full night, red.
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_TINT_R: f32 = 0.6;
    /// Night versions: the colour of the world's light that is not lamp light at full night, green.
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_TINT_G: f32 = 0.75;
    /// Night versions: the colour of the world's light that is not lamp light at full night, blue.
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_TINT_B: f32 = 1.0;
    /// Night versions: the moon of a track that has none (Dynamic sky): its size as drawn.
    /// range: 0..20
    /// unit: degrees
    /// area: Graphics/Night
    NIGHT_MOON_SIZE: f32 = 6.0;
    /// Night versions: that moon's brightness at full night (linear radiance as drawn, after the sky's exposure).
    /// range: 0..10
    /// area: Graphics/Night
    NIGHT_MOON_GAIN: f32 = 3.0;
    /// Night versions: the stars of a track that has none, a magnitude 0 star's brightness at full night (as drawn).
    /// range: 0..10
    /// area: Graphics/Night
    NIGHT_STAR_GAIN: f32 = 3.0;
    /// Night versions: the night sky's colour at the zenith, red (linear radiance as drawn, added to the Dynamic sky).
    /// range: 0..0.05
    /// area: Graphics/Night
    NIGHT_SKY_R: f32 = 0.002;
    /// Night versions: the night sky's colour at the zenith, green.
    /// range: 0..0.05
    /// area: Graphics/Night
    NIGHT_SKY_G: f32 = 0.004;
    /// Night versions: the night sky's colour at the zenith, blue.
    /// range: 0..0.05
    /// area: Graphics/Night
    NIGHT_SKY_B: f32 = 0.012;
    /// Night versions: the night sky at the horizon, times its colour at the zenith (the fog takes the horizon's).
    /// range: 1..10
    /// area: Graphics/Night
    NIGHT_SKY_HORIZON: f32 = 3.0;
    /// Night versions: how far under the horizon the sun has sunk when the moon has taken over the light of cars and props
    /// (it begins at the horizon, where the sun's own light is gone).
    /// range: 0.1..20
    /// unit: degrees
    /// area: Graphics/Night
    NIGHT_MOON_RAMP: f32 = 6.0;
    /// Night versions: the moonlight on cars and props, red (gamma-space gain, as the track's sun; times the moon's lit part).
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_MOON_R: f32 = 0.3;
    /// Night versions: the moonlight on cars and props, green.
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_MOON_G: f32 = 0.36;
    /// Night versions: the moonlight on cars and props, blue.
    /// range: 0..1.5
    /// area: Graphics/Night
    NIGHT_MOON_B: f32 = 0.48;
    /// Night versions: the moon's highlight on cars (specular gain, times the moon's lit part).
    /// range: 0..2
    /// area: Graphics/Night
    NIGHT_MOON_SPEC: f32 = 0.5;
    /// Night versions: the least ambient light of cars and props at night (gamma-space gain, times the night tint).
    /// range: 0..1
    /// area: Graphics/Night
    NIGHT_AMBIENT: f32 = 0.3;
}
// REMASTER storm light (#444 phase 3 stage B, 09-remaster 9.48) [design choice]: in a wet race the weather scales the shares
// of a world that has them (`storm_light`, `Globals::storm`): the overcast takes the sun share (under the HDRI and Classic
// skies by `overcast_sun_left`, as on the cars; under the Dynamic sky its clouds do it per place) and some of the sky share; the
// lamps keep theirs. The car shadow fades with the overcast.
motor_tune::tunable! {
    /// Storm light: the share of the baked world's ambient (sky) light an overcast of 1 takes.
    /// range: 0..1
    /// area: Graphics/Weather
    STORM_WORLD_SKY: f32 = 0.15;
    /// Storm light: the share of the car shadow on the world an overcast of 1 takes (1 = none left).
    /// range: 0..1
    /// area: Graphics/Weather
    STORM_WORLD_SHADOW: f32 = 0.8;
    /// Storm light, Dynamic sky: how much the clouds' shadow takes of the world's baked sun share (1 = all they block).
    /// range: 0..1
    /// area: Graphics/Weather
    STORM_WORLD_CLOUD: f32 = 1.0;
}
/// REMASTER lamp shadows [design choice, 11-dynamic-shadows.md phase 2]: layers of the atlas
/// (the first `LAMP_LAYERS` for street lamps, the rest for the headlights of phase 3), map size,
/// the `Globals.env.w` bit of a view that samples it, the fade time of a layer, and how far
/// from the camera a lamp's cone must hold a car to get a map.
const SPOT_LAYERS: usize = 6;
/// edges of the light shadow atlases (`ShadowQuality::atlas`)
const SPOT_SIZES: [u32; 3] = [512, 1024, 2048];
// bound of a car body as a shadow caster, metres [APPROX: one sphere for every car]
motor_tune::tunable! {
    /// Bound of a car body as a light-shadow caster: one sphere for every car [APPROX].
    /// range: 0.5..6
    /// unit: m
    /// area: Graphics/Shadows
    CASTER_RADIUS: f32 = 2.6;
}
const LAMP_LAYERS: usize = 4;
/// layers of the atlas after the lamps': the headlights of the cars (phase 3)
const HEAD_LAYERS: usize = SPOT_LAYERS - LAMP_LAYERS;
const SPOT_FLAG: u32 = 512;
/// `Globals.env.w` bit of a view whose fog is applied by the volume pass (`VolFog`): the surfaces
/// draw no fog of their own (shader `fog_mix`)
const VOLFOG_FLAG: u32 = 2048;
/// CHEAT tribute to tron (#320, `0x48e964`): `Globals.env.w` bit of a Tron view: the MYO triangles are drawn as blue
/// light and outlined (shader `tron_shade`, the codes of `scene::TRON_CODE`)
const TRON_FLAG: u32 = 16384;
/// REMASTER ray tracing (#625 phase 2): `Globals.env.w` bit of the main view whose paint traces its reflections (set
/// per view with `rt_bind`; shader.wgsl `RT_REFL_FLAG`)
const RT_REFL_FLAG: u32 = 32768;
/// REMASTER ray tracing (#625 phase 4): `Globals.env.w` bit of the main view whose sun shadow is traced (set per view with
/// `rt_bind`, only where the car map is drawn in its sun mode; shader.wgsl `RT_SHADOW_FLAG`, `rt_sun_vis`)
const RT_SHADOW_FLAG: u32 = 65536;
/// REMASTER ray tracing (#625 phase 5): `Globals.env.w` bits of the main view whose light shadows are traced, the car lights
/// and the scene objects' lamps (Light shadows: Headlights or All) and the street lamps (All); set with `rt_bind` (shader.wgsl
/// `RT_LIGHT_FLAG`, `RT_LAMP_FLAG`, `rt_light_vis`)
const RT_LIGHT_FLAG: u32 = 131072;
const RT_LAMP_FLAG: u32 = 262144;
// REMASTER Neon grid (#320 phase 3, design choice): the glowing polygon sides are this wide at a 1080-line render,
// in proportion at other heights (so SSAA and 4K keep the same look), half on each triangle of a shared side
motor_tune::tunable! {
    /// Neon grid (Tron cheat) edge width at a 1080-line render, in proportion at other heights.
    /// range: 0.2..8
    /// unit: px
    /// area: Graphics/Post
    NEON_EDGE_PX: f32 = 1.5;
    /// The render height at which `NEON_EDGE_PX` is measured.
    /// range: 360..4320
    /// unit: px
    /// area: Graphics/Post
    NEON_REF_H: f32 = 1080.0;
}
// REMASTER Neon grid: the edge width in the 128 px env probe faces (the reflections of the grid)
motor_tune::tunable! {
    /// Neon grid edge width in the 128 px env probe faces (the grid's reflections).
    /// range: 0.2..8
    /// unit: px
    /// area: Graphics/Post
    NEON_PROBE_EDGE_PX: f32 = 1.5;
}
// REMASTER fog: the fog colour's ceiling in linear light (`fog_colour`)
motor_tune::tunable! {
    /// Ceiling of the Remaster fog colour in linear light.
    /// range: 1..16
    /// area: Graphics/Post
    FOG_COLOUR_MAX: f32 = 4.0;
}
/// the shaders' gamma (shader.wgsl GAMMA)
const GAMMA: f32 = 2.2;
// REMASTER Dynamic sky, a sun placed by hand (#636, `placed_gain`)
motor_tune::tunable! {
    /// Dynamic sky with a placed sun: the direct sun on cars and props fades in from the horizon (0°) to full at this
    /// elevation, instead of cutting off where the sun sets.
    /// range: 0.1..15
    /// unit: °
    /// area: Graphics/Sky
    SUN_HORIZON_FADE: f32 = 3.0;
}
// REMASTER rain (#201): the overcast light of a wet race (`sky_look`, `sky_sh`)
motor_tune::tunable! {
    /// Rain, HDRI and Classic skies: the stops of direct sun any rain takes from cars, props and the world's sun share, light
    /// rain included: the sun is behind the cloud deck (`overcast_sun_left`; the Dynamic sky's clouds take the sun
    /// themselves) [design choice, #639].
    /// range: 0..8
    /// unit: stops
    /// area: Graphics/Weather
    RAIN_SUN_STOPS: f32 = 2.5;
    /// Rain, HDRI and Classic skies: the stops of direct sun an overcast of 1 takes on top of `RAIN_SUN_STOPS` (the thicker
    /// deck of heavy rain) [design choice, #639].
    /// range: 0..8
    /// unit: stops
    /// area: Graphics/Weather
    OVERCAST_SUN_STOPS: f32 = 1.35;
    /// Rain: how grey an overcast of 1 makes the sky ambient (0 = the sky's colour, 1 = grey) [I].
    /// range: 0..1
    /// area: Graphics/Weather
    OVERCAST_GREY: f32 = 1.0;
    /// Rain: how much an overcast of 1 flattens the sky ambient's direction (the light from above against below) [I].
    /// range: 0..1
    /// area: Graphics/Weather
    OVERCAST_FLAT: f32 = 0.8;
    /// Rain, HDRI and Classic skies: the share of the sun shadows (cars, props, the world's shade) a wet race takes, light
    /// and heavy rain alike: the sun is behind the overcast (1 = none left) [design choice]. Not the night tracks' lamp
    /// shadows (the overhead mode); the Dynamic sky's clouds take the sun themselves.
    /// range: 0..1
    /// area: Graphics/Weather
    RAIN_SUN_SHADOW: f32 = 1.0;
}
motor_tune::tunable! {
    /// Seconds a light shadow layer takes to fade in or out.
    /// range: 0..3
    /// unit: s
    /// area: Graphics/Shadows
    SPOT_FADE: f32 = 0.3;
}
/// REMASTER bloom: mip levels of the chain below the half-size first level (fewer on small
/// targets) and the soft threshold, in linear light (knee: the width of the soft part)
/// [design choice]
const BLOOM_LEVELS: u32 = 6;
motor_tune::tunable! {
    /// Remaster bloom: soft threshold in linear light; light below it does not bloom.
    /// range: 0..4
    /// area: Graphics/Post
    BLOOM_THRESHOLD: f32 = 1.0;
    /// Remaster bloom: width of the soft part of the threshold.
    /// range: 0.01..2
    /// area: Graphics/Post
    BLOOM_KNEE: f32 = 0.25;
}
// the brightest light the bloom takes (linear): above the halo cores (shader HALO_CORE_GAIN
// 2.5), below sun glints on the cars, which bloomed into blobs driving towards the sun
// (Atlantika) [design choice]
motor_tune::tunable! {
    /// The brightest light the bloom takes (linear): above the halo cores, below sun glints on the cars.
    /// range: 1..16
    /// area: Graphics/Post
    BLOOM_MAX: f32 = 3.0;
}
// bloom added at the option's 100 %
motor_tune::tunable! {
    /// Bloom added at the option's 100 %.
    /// range: 0..16
    /// area: Graphics/Post
    BLOOM_STRENGTH: f32 = 4.0;
}
// REMASTER ambient occlusion (ssao.wgsl, 09-remaster 9.28) [design choice]: the horizon search
// radius and the distance where it fades out (metres), the darkening at the option's 100 %, and
// the format of the half-size (visibility, linear depth) targets
motor_tune::tunable! {
    /// Remaster ambient occlusion: horizon search radius.
    /// range: 0.1..6
    /// unit: m
    /// area: Graphics/Post
    SSAO_RADIUS: f32 = 1.5;
    /// Remaster ambient occlusion: distance where it starts to fade out.
    /// range: 5..400
    /// unit: m
    /// area: Graphics/Post
    SSAO_FADE_NEAR: f32 = 60.0;
    /// Remaster ambient occlusion: distance where it has faded out.
    /// range: 10..600
    /// unit: m
    /// area: Graphics/Post
    SSAO_FADE_FAR: f32 = 140.0;
    /// Remaster ambient occlusion: darkening at the option's 100 %.
    /// range: 0..1
    /// area: Graphics/Post
    SSAO_MAX: f32 = 0.7;
}
// REMASTER local light: seconds a volume baked in the background takes to fade in [design choice]
motor_tune::tunable! {
    /// Remaster local light: seconds a volume baked in the background takes to fade in.
    /// range: 0.05..5
    /// unit: s
    /// area: Graphics/Lights
    LOCAL_FADE: f32 = 1.0;
}
// REMASTER local light (#192): the probes' sun term is rebaked when the view's sun turns more
// than this (cosine of 0.5°) and has then stayed put for `LOCAL_SUN_SETTLE` seconds (the F11
// sky turn slider) [design choice].
motor_tune::tunable! {
    /// Remaster local light: the probes' sun term is rebaked when the view's sun turns more than this (cosine of the angle).
    /// range: 0.9..1
    /// area: Graphics/Lights
    LOCAL_SUN_TURN: f32 = 0.999_962;
    /// Remaster local light: seconds the sun must stay put before the probes' sun term is rebaked.
    /// range: 0..5
    /// unit: s
    /// area: Graphics/Lights
    LOCAL_SUN_SETTLE: f32 = 0.5;
}
// REMASTER time of day (#444 phase 7 stage B) [design choice]: what a running day costs, and the picture's exposure from the light.
motor_tune::tunable! {
    /// Time of day, running day: the sky is rebuilt when its sun has moved this far along the day arc (degrees of hour
    /// angle; the sun on screen moves smoothly, only the sky's own sun steps). One build at a time: on a very fast day the
    /// sky steps as fast as its builds come back.
    /// range: 0.01..2
    /// unit: °
    /// area: Graphics/Time of day
    DAY_SKY_STEP: f32 = 0.1;
    /// Time of day, running day: the probe volume's sun term is rebaked when the sun has turned this far since the last
    /// bake (no settle wait; a bake running is let finish).
    /// range: 0.5..20
    /// unit: °
    /// area: Graphics/Time of day
    DAY_PROBE_TURN: f32 = 3.0;
    /// Time of day, running day: worker threads a probe rebake takes (a still sun's bake takes all cores but one).
    /// range: 1..16
    /// area: Graphics/Time of day
    DAY_PROBE_THREADS: usize = 2;
    /// Time of day: how strongly the picture's exposure makes up for a darker world (target = the world's mean light gain
    /// to the minus this; 0 = no change).
    /// range: 0..1
    /// area: Graphics/Time of day
    DAY_EXPOSURE_K: f32 = 0.5;
    /// Time of day: the most the exposure is raised (stops), so the night stays dark (#444 phase 8: 1.5 blew out the
    /// headlight pools at a forced night).
    /// range: 0..4
    /// unit: stops
    /// area: Graphics/Time of day
    DAY_EXPOSURE_STOPS: f32 = 0.75;
    /// Time of day: seconds (wall time) the exposure takes to settle after the light changed (a picked time; headless shots
    /// take the target at once).
    /// range: 0.05..10
    /// unit: s
    /// area: Graphics/Time of day
    DAY_EXPOSURE_TIME: f32 = 1.5;
}
// REMASTER time of day, night tracks by day (#444 phase 7 stage C) [design choice]: how a night track's day looks.
motor_tune::tunable! {
    /// Night tracks by day: the sky blends to the day's in steps of this much of the way (each step rebuilds the sky).
    /// range: 0.01..0.5
    /// area: Graphics/Time of day
    DAY_LIFT_STEP: f32 = 0.05;
    /// Night tracks by day: the most the scenery's ambient light is raised at full day (times the 1998 bake's).
    /// range: 1..10
    /// unit: ×
    /// area: Graphics/Time of day
    DAY_WORLD_REST: f32 = 2.0;
    /// Night tracks by day: how much of the city's light from above (the bake's directional share) goes out at full day.
    /// range: 0..1
    /// area: Graphics/Time of day
    DAY_CITY_SUN: f32 = 1.0;
    /// Night tracks by day: how much of the street lamps' light in the bake goes out at full day.
    /// range: 0..1
    /// area: Graphics/Time of day
    DAY_WORLD_LAMP: f32 = 1.0;
    /// Night tracks by day: the cars' sun at full day, grey (a day track's MYW sun, before the atmosphere's colour).
    /// range: 0..3
    /// area: Graphics/Time of day
    DAY_REF_SUN: f32 = 1.0;
    /// Night tracks by day: the cars' ambient light at full day, grey (a day track's ObjectAmbient).
    /// range: 0..2
    /// area: Graphics/Time of day
    DAY_REF_AMBIENT: f32 = 0.5;
    /// Night tracks by day: the cars' highlight at full day (a day track's SpecularFactor).
    /// range: 0..8
    /// area: Graphics/Time of day
    DAY_REF_SPEC: f32 = 2.0;
    /// Night tracks by day: the sun's elevation at which the clear Earth sky gives the reference light above (the day's
    /// light is measured against an atmosphere build there).
    /// range: 5..90
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_REF_ELEVATION: f32 = 45.0;
}
// REMASTER time of day, night tracks by day (#444 phase 7 stage D) [design choice]: the scenery's own day light.
motor_tune::tunable! {
    /// Night tracks by day: the sun's light on the scenery at full day (linear, on a face turned to it, times the time's sun
    /// over the clear Earth sky's at `DAY_REF_ELEVATION`), with shadows.
    /// range: 0..4
    /// area: Graphics/Time of day
    DAY_WORLD_SUN: f32 = 1.5;
    /// Night tracks by day: the day sky's light on the scenery at full day (times the cars' sky ambient, linear).
    /// range: 0..4
    /// area: Graphics/Time of day
    DAY_WORLD_SKY: f32 = 1.0;
    /// Night tracks by day: the day sky's light (over the clear Earth sky's at `DAY_REF_ELEVATION`) from which the 1998 bake's
    /// street lamps and city light are all out; at dusk they come back on as the sky darkens, all on at 0.
    /// range: 0.01..1
    /// area: Graphics/Time of day
    DAY_LAMP_OFF: f32 = 0.25;
    /// Night tracks by day: what a lit window keeps of its glow at full day (a texture painted lit, a self-lit face).
    /// range: 0..1
    /// area: Graphics/Time of day
    DAY_LIT_GLASS: f32 = 0.35;
    /// Night tracks by day: what a lit street-lamp head keeps of its glow at full day (a lamp texture painted lit; 0 = dark).
    /// range: 0..1
    /// area: Graphics/Time of day
    DAY_LIT_LAMP: f32 = 0.0;
    /// Time of day, night tracks by day (#444 phase 8): the scale on each track's `TimeTune::day_neutral` (how much of the
    /// baked light's hue goes by day; 0 = none on any track).
    /// range: 0..2
    /// area: Graphics/Time of day
    DAY_NEUTRAL_K: f32 = 1.0;
    /// Time of day (#444 phase 8): the cars' head and tail spots on the road at a night darker than the track's own (at full
    /// excess; 1 = as on the night tracks' own night). The exposure from the light lifts a forced night, so the spots tuned on
    /// the night tracks blew out the road.
    /// range: 0..1
    /// area: Graphics/Time of day
    NIGHT_HEAD_SPOT: f32 = 0.5;
}
const SSAO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// the SSAO uniform: ssao.wgsl's `U` (64 bytes), then (#742, rtao.wgsl `AoU`) clip -> eye-relative world and the eye
const SSAO_UNIFORM: u64 = 144;
/// Car meshes drawn per frame (one uniform buffer each): 8 cars x (body + 4 wheels), plus a weekly run's two best-lap
/// ghosts (#578), plus headroom.
pub const MAX_CARS: usize = 64;
/// #718 phase 2 [design choice]: a car dithered away by more than this (`Frame::car_fade`) casts no shadow, writes no
/// velocity and is not in the env cube (half of it is gone: a solid shadow or a blur outline would give it away).
pub const FADE_NO_CAST: f32 = 0.5;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    /// env-probe faces: inverse view-projection for the sky directions
    sky_inv: [[f32; 4]; 4],
    /// w: screen height / width (the env-mapped scene objects' screen term, `vs_main`)
    cam_pos: [f32; 4],
    params: [f32; 4],
    fog: [f32; 4],
    ambient: [f32; 4],
    sun: [f32; 4],
    sun_dir: [f32; 4],
    sky_top: [f32; 4],
    sky_bottom: [f32; 4],
    sky_geom: [f32; 4],
    /// x: car shading (0 none, 1 Reflection, 2 Enhanced), y: env-map layer, z: dynamic lights
    env: [f32; 4],
    /// x: how many `spots` are in use
    spot_n: [f32; 4],
    /// dynamic lights: (position, range), (rgb, 0) per light; `env.z` of them are in use
    lights: [[f32; 4]; 2 * MAX_LIGHTS],
    /// REMASTER car lights: (position, range), (rgb, kind: 0 headlight, 1 tail light), (beam
    /// axis, owner: the car's grid slot + 1, minus 1 + a scene object's index in `Frame::props`; #625 phase 5, the shadow ray
    /// skips it), (car up, atlas layer or -1)
    spots: [[f32; 4]; 4 * MAX_SPOTS],
    /// MYW point lights of the lit object drawn with this uniform: (position, range), (rgb,
    /// LightIntensity * intensity) per light
    myw: [[f32; 4]; 2 * MAX_MYW],
    /// x: lights in use, y: 1 = the light origin is the model's translation (cars, wheels), 0 =
    /// the vertex (scene objects, drawn in world space)
    myw_n: [f32; 4],
    /// REMASTER street lamps: (position, range), (rgb, 0) per lamp; `lamp_n.x` of them in use
    lamps: [[f32; 4]; 2 * MAX_LAMPS],
    /// x: lamps in use, y/z: cosine of the cone's inner and outer half angle
    lamp_n: [f32; 4],
    /// REMASTER (#687): each lamp's cone, (axis x, axis z, cos inner, cos outer); the axis points down (y < 0, shader.wgsl
    /// `lamp_axis` rebuilds it), straight down and `lamp_n`'s cosines for the original's lamps
    lamp_aim: [[f32; 4]; MAX_LAMPS],
    /// REMASTER water (procgen/water.rs `Params::packed`): 4 vec4 per body, `MAX_WATER` bodies
    water: [[f32; 4]; WATER_ROWS * MAX_WATER],
    /// x: animation time in seconds; y: 0 no scene copy, 1 copy, 2 copy + reflections; z/w: near, far
    water_t: [f32; 4],
    /// REMASTER fog (`FogTune`): x density per metre at the ground, y ground height,
    /// z 1 / height scale, w sun glow strength (already times the track's daylight)
    fog2: [f32; 4],
    /// x: sun glow anisotropy (HG g); y/z: the sky dome's turn, exposure; w: the fog volume's far distance in a volumetric view (0 otherwise)
    fog3: [f32; 4],
    /// REMASTER fog: rgb the fog colour in linear light (`FogTune::colour` x brightness x tint), w sky haze
    fog4: [f32; 4],
    /// REMASTER fog: start, full (m), opacity, curve
    fog5: [f32; 4],
    /// REMASTER grass (procgen/grass.rs `Params::packed`): `GRASS_ROWS` vec4 per body, `MAX_GRASS` bodies
    grass: [[f32; 4]; GRASS_ROWS * MAX_GRASS],
    /// REMASTER grass: the cars pressing the blades (`grass_cars`), 3 vec4 per car: (position,
    /// hull half length), (forward xz, hull half width, 0), (velocity xz, 0, 0); `grass_n.x` in use
    grass_cars: [[f32; 4]; 3 * MAX_GRASS_CARS],
    /// x: cars pressing; y: the edge map's metres at 1 (0: no map, the vertex fade is used)
    grass_n: [f32; 4],
    /// REMASTER grass: the edge map's transform (`EdgeMap::transform`)
    grass_map: [f32; 4],
    /// REMASTER sky ambient (09-remaster 9.32, `sky_sh`): the HDRI's irradiance as 9 L2 terms, rgb
    /// in linear light; `[0].w` = 1 when it replaces `ambient` on lit objects
    sky_sh: [[f32; 4]; 9],
    /// REMASTER local light (#83, probes.rs): x the probe volume's weight (0 = not bound, under 1
    /// while it fades in), y bounce gain, z sky occlusion strength (0..1)
    local: [f32; 4],
    /// REMASTER local light: xyz the brick coordinates of the volume's low corner
    local_box: [f32; 4],
    /// REMASTER hologram clip (`HoloClip::rects`): centre xy, half extents zw per rectangle
    holo_rects: [[f32; 4]; HOLO_RECTS],
    /// x: the listed rectangles' corner radius, y: how many are in use
    holo_n: [f32; 4],
    /// REMASTER live paint (`LivePaint`, car bodies only): rows 0..2 = stock colour k as emitted, w = 1 gloss, 2 Metallic
    /// (#136), 3 Pearl (#351) for zone k, 0 = off; rows 3..5 = its new colour, w = brightness gain
    paint: [[f32; 4]; 6],
    /// rgb: the user's Brightness per channel (times the lightning gain in Hell mode, #316)
    gain: [f32; 4],
    /// CHEAT lemmy / ace Hell mode: the cloud-ceiling sky's 8 vertices (`hell_sky`), 2 vec4 each
    hell: [[f32; 4]; 16],
    /// CHEAT tribute to tron, REMASTER Neon grid (#320): x = half the edge width in render pixels (`NEON_EDGE_PX`)
    tron: [f32; 4],
    /// the flashlight (`DebugView::flashlight`, shader `flashlight`): xyz the beam axis, w the cosine of the cone's outer half angle
    flash: [f32; 4],
    /// the flashlight: rgb the light colour, w its range in metres (0 = off)
    flash_col: [f32; 4],
    /// CLASSIC: rgb the track's ObjectBrightness (`Scene::object_scale`): lit textured faces are
    /// 120 (cars) or 200 (scene objects) x this x light, not their face colour (0x43faac: 0x4d370d, 0x4d3715)
    obj_bright: [f32; 4],
    /// REMASTER clouds (#470, `fill::Cloud::packed`): `CLOUD_ROWS` vec4 per cloud, `cloud_n.x` in use
    clouds: [[f32; 4]; CLOUD_ROWS * MAX_CLOUDS],
    /// x: clouds in use
    cloud_n: [f32; 4],
    /// CLASSIC wheel spin blur (0x40ca90, `wheel_tex`): x the alloy's layer, drawn as layer y instead (x < 0: none)
    wheel_tex: [f32; 4],
    /// REMASTER hologram colour of the ghost drawn with this uniform (`Frame::ghost_tint`, #578): rgb, w = its gain
    /// (#718); w = 0 is the hologram's own cyan (`HOLO`) at full gain
    holo_tint: [f32; 4],
    /// CLASSIC Glenz (#549, 3.1 flag `0x749f30`): x the Reflection map's layer, y the Phong map's, z the drawn
    /// object's odometer (`Frame::car_odo`), w 1 = on (Classic with Glenz shading; 0 everywhere else)
    glenz: [f32; 4],
    /// CLASSIC Glenz: xyz the camera in the drawn car's own MYO frame (left-handed, `glenz_eye`)
    glenz_eye: [f32; 4],
    /// REMASTER Dynamic sky (#439, `fs_sky_dynamic`): rgb the sun disc's radiance (linear, exposed), w the cosine of
    /// its angular radius; zero unless the view's dome is the Dynamic sky
    sky_sun: [f32; 4],
    /// REMASTER Dynamic sky clouds (#439 phase 2, `Cumulus::dome_rows`): the cloud map's two shown layers for this
    /// view's camera (lookup offsets, the newer one's weight, the reference height, layer indices); [2].w 1 = on
    sky_cu: [[f32; 4]; 3],
    /// REMASTER Dynamic sky light (#439 phase 3, `Cumulus::shade_rows`): where the cloud shadow map (group 0 binding
    /// 14) lies and how it is looked up (shader `cloud_sun`); [0].z 0 = off (every other view, Classic)
    sky_shade: [[f32; 4]; 2],
    /// REMASTER Dynamic sky moon (#630, `moon_rows`, shader `moon_disc`): [0] xyz its direction, w the sine of its angular
    /// radius (0 = no moon); [1] xyz the disc's up on the tangent plane, w its diameter in pixels in this view; [2] xyz the
    /// light's direction in the disc's frame (x right, y up, z to the viewer), w the brightness (exposed); [3] x the relief's
    /// height scale (phase 2, 0 = the smooth sphere), yzw 0
    sky_moon: [[f32; 4]; 4],
    /// REMASTER Dynamic sky stars (#630 phase 3, `star_rows`, shader `star_field`): [0..2] xyz the world -> equatorial
    /// rotation's rows, [0].w a magnitude 0 star's brightness (exposed; 0 = no stars), [1].w the faintest magnitude, [2].w 0;
    /// [3] twinkle, its speed (Hz), the moon's glare (magnitudes), its reach (rad); [4] x the time (s), y the grid's margin
    /// (rad, `stars::MARGIN_DEG`), zw half the view's size in pixels (the points are measured on the screen)
    sky_star: [[f32; 4]; 5],
    /// REMASTER rain (#201 phase 2, wet.wgsl): x how wet the road looks, y how much stands in puddles, z the rain's
    /// intensity (`WeatherLook::wet`, `puddles`, `intensity`); w 0. All 0 outside a wet Remaster race.
    weather: [f32; 4],
    /// REMASTER rain streaks (#201 phase 3, rain.wgsl): [0] xyz the drops' fall (m/s), w the exposure (s); [1] xyz the
    /// camera's velocity (m/s), w 0. All 0 outside a wet Remaster race.
    rain: [[f32; 4]; 2],
    /// REMASTER rain (#201 phase 4, wet.wgsl `wet_film`): the tyre-film window over the road (`Gpu::film_pass`): origin
    /// xz, 1 / span xz. All 0 outside a wet Remaster race.
    film: [f32; 4],
    /// REMASTER rain (#201 phase 5, paint.wgsl `car_weather`): per car part x how wet its paint is, y its mud, z the part
    /// (1 body, 2 wheel; 0 = none: every other draw), w the wheel radius (m). All 0 in Classic and outside a wet race.
    car_fx: [f32; 4],
    /// REMASTER rain (#201 phase 5): the car's wheel frame in car-local view space (`Scene::wheel_hubs`): x half the track,
    /// y the front axle's z, z the rear axle's z, w the hubs' height. Set with `car_fx`.
    car_frame: [f32; 4],
    /// REMASTER rain (#201 phase 4g, wet.wgsl): the wet road's look: x the film's roughness, y a puddle's, z the film's mirror
    /// strength, w Fresnel at normal incidence (`WET_ROUGH`, `WET_PUDDLE_ROUGH`, `WET_SPEC`, `WET_F0`). All 0 outside a wet
    /// Remaster race.
    wet_look: [f32; 4],
    /// REMASTER rain (#201 phase 5b, shader `car_weather`): the car part's water beads: x the bead cell's size (m,
    /// `grime::CAR_BEAD_SIZE`), y the share of cells holding a bead (`CAR_BEAD_AMOUNT`), z how far the beads have run back, in
    /// cells (`CarGrime::flow`), w their speed (m/s, `CarGrime::run`). Set with `car_fx`; read only where `car_fx.x` > 0.
    car_bead: [f32; 4],
    /// REMASTER light split (#444 phase 2, shader `fs_remaster`): the gains of the baked world light's shares, x the ambient
    /// (rest), y the directional light, z the lamps (`WORLD_GAIN_*`, times the weather's: `storm_light`); all 1 = the bake.
    /// w: REMASTER unshade (#691 phase B) the weight the Ultra grass blades take their lift at (`WORLD_UNSHADE` × the sun's
    /// elevation fade, `cascade_sun_fade`; grass.wgsl `cs_blades` has no cascade uniform), 0 without the world sun shadows.
    split: [f32; 4],
    /// REMASTER storm light (#444 phase 3 stage B, `storm_light`, shader `storm_on`): x 1 = on (Remaster, wet, the world
    /// has shares), y the car shadow's strength left on the world, z the clouds' strength on the sun share (Dynamic sky).
    /// All 0 when off: every fragment keeps the old path. w: the share of the sun shadows the rain takes under the HDRI and
    /// Classic skies (`rain_shadow_take`, shader `shadow_vis`, `car_cascade`, `cascade_vis`), set whether or not x is on.
    storm: [f32; 4],
    /// REMASTER local lights (#444 phase 4, shader `wl_on`, `world_lit`): x 1 = the dynamic lights on a world surface with
    /// shares are summed in linear light (`WORLD_LIGHT_LINEAR`), y the surface colour's strength (`WORLD_TINT`), z the
    /// lamp share a car's lamp shadow takes (`LAMP_SHADOW_SHARE`), w the car lights' gain in linear light
    /// (`WORLD_LIGHT_GAIN`). x 0 = every old expression.
    wlight: [f32; 4],
    /// REMASTER local lights (#444 phase 4, shader `world_tint`, `dynamic_light_lin`): rgb the world's white balance
    /// (`GpuScene::tint_bal`), w the scene objects' lights' gain in linear light (`WORLD_PROP_GAIN`)
    wbal: [f32; 4],
    /// REMASTER street-lamp pools (#444 phase 4 stage C, `world_pools`, shader `pool_light`): (position, reach), (colour,
    /// intensity) per light; `pool_n.x` of them in use
    pools: [[f32; 4]; 2 * MAX_POOLS],
    /// x: pool lights in use (0 = the baked pools), y / z: the hand-over's start and end distance from `pool_c`, w: the
    /// formula (`lightsplit::PL_NAMES` 0..3)
    pool_n: [f32; 4],
    /// xyz: the centre the hand-over is measured from (the view's camera)
    pool_c: [f32; 4],
    /// REMASTER night versions (#444 phase 5, `night_light`, shader `night_on`): rgb what the world's light that is not lamp
    /// light is multiplied by (1 = none), w how much darker than its own night the track is drawn (`Night::excess`, the
    /// glow of textures painted lit); all 0 = off
    night: [f32; 4],
    /// REMASTER night sky (#444 phase 5 stage B, `night_sky`, shader `night_floor`): rgb the floor added to the Dynamic sky at
    /// the zenith (exposed linear radiance), w its multiple at the horizon; all 0 = off
    night_sky: [f32; 4],
    /// REMASTER time of day (#444 phase 7): rgb the colour of a placed sun's light on the world's directional share (per channel
    /// over `split.y`; `day_light`, shader `split_sun_gain`), 0 = off; w how much of the overhead car shadow is still missing
    /// at nightfall (`overhead_fade`, 0 = all of it)
    day: [f32; 4],
    /// REMASTER time of day, night tracks by day (#444 phase 7 stage D, `day_world`, shader `day_world_on`): rgb the time's
    /// sun on the scenery (linear light at N.L 1 on a surface colour of 1, times `Night::lift`), w `lift`; all 0 = off
    day_sun: [f32; 4],
    /// x the day sky's light on the scenery (times the cars' sky ambient, linear, times `lift`), y what a window painted lit
    /// keeps of its glow at full day, z how much of the baked light's hue goes by day (`TimeTune::day_neutral` × `lift`,
    /// #444 phase 8), w what a lit lamp head keeps of its glow at full day (`DAY_LIT_LAMP`, #745)
    day_sky: [f32; 4],
    /// REMASTER glass curtain walls (#626, procgen/glass.rs `Style::packed`): `GLASS_ROWS` vec4 per style
    glass: [[f32; 4]; GLASS_ROWS * MAX_GLASS],
    /// x 1 = glass on, y the pane atlas's colour layer (its normal + roughness the next), zw 0
    glass_n: [f32; 4],
    /// REMASTER glass reach (#626 follow-up, shader `glass_env`): xyz the env cube's probe centre this frame, w 1 = the cube
    /// was drawn there (0: no probe in this view, the glass looks the cube up at infinity)
    glass_probe: [f32; 4],
    /// REMASTER cover boxes (#649, `fill::Cover::packed`): `COVER_ROWS` vec4 per box, nearest first (`pack_covers`)
    covers: [[f32; 4]; COVER_ROWS * MAX_COVERS],
    /// x: boxes in use (0: every old expression), y: the edge fade (`fill::COVER_EDGE`, m), zw 0
    cover_n: [f32; 4],
    /// #718 phase 2 (shader `fade_cut`): x how far the car drawn with this uniform is dithered away (`Frame::car_fade`; 0 =
    /// solid, every other draw); y (#625 phase 4, shader `rt_sun_vis`) the TAA frame of the traced sun shadow's jitter
    /// (1 + the jitter index, 0 = no TAA: no jitter; phase 5: the traced light shadows' too); zw (#625 phase 5, shader
    /// `lamp_block`) with traced street lamps the reach of a lamp's shadow over its light's range and the cosine of its
    /// cone (`LampLightTune::reach`, `shadow_cone`), else 0
    fade: [f32; 4],
    /// REMASTER ray tracing (#625 phase 5, shader `rt_cars_on`): with traced light shadows the car bodies nearest the camera
    /// as (origin, grid slot), `rt_car_n.x` of them: a shadow ray onto the world, which only the cars block, is sent only
    /// when it passes one of them (`RT_CAR_BOUND`)
    rt_cars: [[f32; 4]; RT_CARS],
    rt_car_n: [f32; 4],
    /// REMASTER ray tracing (#760 phase 2, shader `rt_tune`): x the traced shadows' softness (`RemasterView::rt_softness` / 100,
    /// a factor on `RT_SUN_CONE` / `RT_LIGHT_SOFT`), y the reflection distance (`rt_refl_distance` / 400, a factor on
    /// `RT_REFL_FAR`); zw unused
    rt_tune: [f32; 4],
}

// Flashlight cone: cosine of the outer half angle, light colour (gamma-space gain) and range [design choice].
motor_tune::tunable! {
    /// Flashlight cone: cosine of the outer half angle.
    /// range: 0.5..1
    /// area: Graphics/Lights
    FLASH_COS_OUTER: f32 = 0.88;
}
motor_tune::tunable! {
    /// Rain streaks (#201 phase 3): how many drops fall at full intensity in the box round the camera (rain.wgsl).
    /// range: 0..20000
    /// area: Graphics/Rain
    RAIN_COUNT: f32 = 6000.0;
}
motor_tune::tunable! {
    /// Rain streaks: the drops' fall speed.
    /// range: 2..20
    /// unit: m/s
    /// area: Graphics/Rain
    RAIN_FALL: f32 = 9.0;
}
motor_tune::tunable! {
    /// Rain streaks: the share of the clouds' wind that carries the drops sideways.
    /// range: 0..1
    /// area: Graphics/Rain
    RAIN_DRIFT: f32 = 0.25;
}
motor_tune::tunable! {
    /// Rain streaks: the exposure a streak is drawn over (its length is the drop's speed past the camera times this).
    /// range: 0.005..0.2
    /// unit: s
    /// area: Graphics/Rain
    RAIN_SHUTTER: f32 = 0.05;
}
motor_tune::tunable! {
    /// Wheel spray (#201 phase 4b): the exposure a spray drop's streak is drawn over (its length is the drop's speed past
    /// the camera times this, no longer than the drop's age).
    /// range: 0.005..0.2
    /// unit: s
    /// area: Graphics/Rain
    SPRAY_SHUTTER: f32 = 0.0815;
    /// Wheel spray (#201 phase 4b): the least width of a drop's streak on the screen (a thinner one fades instead).
    /// range: 0..4
    /// unit: px
    /// area: Graphics/Rain
    SPRAY_MIN_PX: f32 = 1.0;
    /// Wheel spray: the length a streak keeps its full opacity (a longer one is spread thinner, down to `SPRAY_LONG_MIN` of it).
    /// range: 0.01..2
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_REF_LEN: f32 = 0.3;
    /// Wheel spray: the least share of its opacity a very long streak keeps.
    /// range: 0..1
    /// area: Graphics/Rain
    SPRAY_LONG_MIN: f32 = 0.1;
    /// Wheel spray: a drop closer to the lens than this is not drawn (it fades in up to `SPRAY_NEAR_FULL`).
    /// range: 0..5
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_NEAR_MIN: f32 = 0.3;
    /// Wheel spray: a drop is at full opacity from this distance from the lens (a value near `SPRAY_NEAR_MIN` is a hard edge).
    /// range: 0..10
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_NEAR_FULL: f32 = 1.0;
    /// Wheel spray: no drop is drawn farther from the lens than this.
    /// range: 5..500
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_CULL: f32 = 150.0;
}
// REMASTER rain (#201 phase 4g): the wet road's surface look, live (wet.wgsl reads them from `Globals::wet_look`; they were WGSL
// consts, 0.2 / 0.1 / 0.9 / 0.02 until phase 4f). Defaults [design choice]: the look picked in the 4K comparison of phase 4f.
motor_tune::tunable! {
    /// Wet road (#201 phase 4g): roughness of the thin film on the road. It blurs the reflected sky and scene and widens the
    /// glints: more is a duller, softer road, 0 a mirror.
    /// range: 0.02..1
    /// area: Graphics/Rain
    WET_ROUGH: f32 = 0.4;
    /// Wet road: roughness of a puddle (the sharp mirrors in the road).
    /// range: 0.02..1
    /// area: Graphics/Rain
    WET_PUDDLE_ROUGH: f32 = 0.1;
    /// Wet road: how strongly the thin film reflects, against a puddle's 1. The biggest lever on how much of a mirror the road is.
    /// range: 0..1
    /// area: Graphics/Rain
    WET_SPEC: f32 = 0.6;
    /// Wet road: Fresnel at normal incidence (water is 0.02): the reflection straight down onto the road; the grazing
    /// reflection towards the horizon stays.
    /// range: 0..0.2
    /// area: Graphics/Rain
    WET_F0: f32 = 0.02;
}
const FLASH_COLOUR: [f32; 3] = [1.0, 0.96, 0.88];
motor_tune::tunable! {
    /// Flashlight range.
    /// range: 5..400
    /// unit: m
    /// area: Graphics/Lights
    FLASH_RANGE: f32 = 90.0;
}

/// REMASTER clouds per view (#470): the nearest ones within reach ride in the globals
pub const MAX_CLOUDS: usize = 16;
pub const CLOUD_ROWS: usize = crate::procgen::fill::CLOUD_ROWS;

/// REMASTER clouds (#470): the clouds that can reach a view at `eye` (game-space positions, view-space `eye`) out to
/// `reach` m, nearest first, at most `MAX_CLOUDS`, packed for the shaders with the density times `scale`.
pub fn pack_clouds(clouds: &[crate::procgen::fill::Cloud], eye: Vec3, reach: f32, scale: f32) -> ([[f32; 4]; CLOUD_ROWS * MAX_CLOUDS], usize) {
    let mut near: Vec<(f32, &crate::procgen::fill::Cloud)> = clouds
        .iter()
        .map(|c| (Vec3::new(c.centre[0], c.centre[1], -c.centre[2]).distance(eye) - c.radius(), c))
        .filter(|(d, _)| *d < reach)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = [[0.0; 4]; CLOUD_ROWS * MAX_CLOUDS];
    let n = near.len().min(MAX_CLOUDS);
    for (k, (_, c)) in near.iter().take(n).enumerate() {
        out[k * CLOUD_ROWS..(k + 1) * CLOUD_ROWS].copy_from_slice(&c.packed(scale));
    }
    (out, n)
}

/// REMASTER cover boxes per view (#649): the nearest ones ride in the globals
pub const MAX_COVERS: usize = 16;
pub const COVER_ROWS: usize = crate::procgen::fill::COVER_ROWS;

/// REMASTER cover boxes (#649): the ones within `reach` m of a view at `eye` (view space), nearest first, at most
/// `MAX_COVERS`, packed for the shaders (`fill::Cover::packed`).
pub fn pack_covers(covers: &[crate::procgen::fill::Cover], eye: Vec3, reach: f32) -> ([[f32; 4]; COVER_ROWS * MAX_COVERS], usize) {
    let mut near: Vec<(f32, &crate::procgen::fill::Cover)> = covers
        .iter()
        // a box that only casts a shadow (`caster_buffer`) takes no slot
        .filter(|c| c.forces())
        .map(|c| (Vec3::new(c.at.centre[0], c.at.centre[1], -c.at.centre[2]).distance(eye) - c.radius(), c))
        .filter(|(d, _)| *d < reach)
        .collect();
    // stable: equally near boxes keep the file order, which `cover_at` applies in
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = near.len().min(MAX_COVERS);
    // the kept ones in file order again (a later box wins where they overlap, as `fill::cover_rain`)
    let mut kept: Vec<&crate::procgen::fill::Cover> = near.iter().take(n).map(|(_, c)| *c).collect();
    kept.sort_by_key(|c| covers.iter().position(|o| std::ptr::eq(o, *c)));
    let mut out = [[0.0; 4]; COVER_ROWS * MAX_COVERS];
    for (k, c) in kept.iter().enumerate() {
        out[k * COVER_ROWS..(k + 1) * COVER_ROWS].copy_from_slice(&c.packed());
    }
    (out, n)
}

/// REMASTER cover boxes (#649 phase 2): the invisible shadow casters (`fill::cover_casters`) and their box (view space).
struct Casters {
    buf: wgpu::Buffer,
    n: u32,
    bounds: (Vec3, Vec3),
}

/// The casting cover boxes of `covers`, uploaded; None when none casts.
fn caster_buffer(device: &wgpu::Device, covers: &[crate::procgen::fill::Cover]) -> Option<Casters> {
    let v = crate::procgen::fill::cover_casters(covers);
    if v.is_empty() {
        return None;
    }
    let bounds = v.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), v| (lo.min(Vec3::from(v.pos)), hi.max(Vec3::from(v.pos))));
    let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("cover shadow casters"), contents: bytemuck::cast_slice(&v), usage: wgpu::BufferUsages::VERTEX });
    Some(Casters { buf, n: v.len() as u32, bounds })
}

/// Water bodies per track (the parameters ride in the globals)
const MAX_WATER: usize = crate::procgen::water::MAX_BODIES;
const WATER_ROWS: usize = crate::procgen::water::ROWS;
/// Glass styles per track (the parameters ride in the globals, #626)
const MAX_GLASS: usize = crate::procgen::glass::MAX_STYLES;
const GLASS_ROWS: usize = crate::procgen::glass::ROWS;
/// Grass bodies per track (the parameters ride in the globals)
const MAX_GRASS: usize = crate::procgen::grass::MAX_BODIES;
const GRASS_ROWS: usize = crate::procgen::grass::ROWS;
/// Cars pressing the grass per frame (a race has at most 8)
const MAX_GRASS_CARS: usize = 8;
/// A car's footprint when the frame carries no `CarMotion` (hull half length, half width, m)
const GRASS_CAR_HALF: [f32; 2] = [2.2, 1.0];

/// Street lamps per frame: the ones nearest the camera (the shipped tracks have at most 43 world
/// halos [O: examples/lampaudit.rs], most of them out of range at a time). 32 since #673 phase 2: a planted row puts more
/// than 16 posts within reach (shader.wgsl `Globals.lamps` and volfog.wgsl `U.lamps` hold 2 × this).
pub(crate) const MAX_LAMPS: usize = 32;
/// REMASTER (#673): added to a lamp's shadow layer in its uniform slot when it lights the world too (a planted lamp post);
/// shader.wgsl `lamp_slot` takes it off again. Larger than any layer + 1.
const LAMP_WORLD_MARK: f32 = 16.0;
/// REMASTER ray tracing (#625 phase 5): added to a street lamp's slot (over `LAMP_WORLD_MARK`) when the main view traces
/// the lamps and the lamp's shadow cone holds a car (`lamp_holds_car`): only those trace their shadow on the baked world
/// (shader.wgsl `lamp_cast`, `lamp_block`)
const LAMP_CAST_MARK: f32 = 32.0;
/// REMASTER ray tracing (#625 phase 5): the car bodies `Globals::rt_cars` holds (the nearest to the camera; one past them
/// casts no traced light shadow on the world, APPROX)
const RT_CARS: usize = 16;
// `Globals` is one uniform binding: it must stay inside wgpu's default `max_uniform_buffer_binding_size` (64 KiB)
const _: () = assert!(std::mem::size_of::<Globals>() <= 65536, "Globals outgrew the uniform binding limit");

/// REMASTER fog style (17-fog-rework.md) [design choice]: Classic is the original's linear distance
/// fog; Enhanced keeps that curve as its far envelope and adds a height haze and a sun glow.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FogStyle {
    Classic,
    Enhanced,
    /// the Enhanced haze as a froxel volume applied from the depth buffer (`VolFog`, 17-fog-rework.md appendix)
    Volumetric,
}

impl FogStyle {
    pub const ALL: [FogStyle; 3] = [FogStyle::Classic, FogStyle::Enhanced, FogStyle::Volumetric];
    pub const NAMES: [&'static str; 3] = ["Classic", "Enhanced", "Volumetric"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
}

/// REMASTER sky source (the Remaster values of the Sky image row): the Classic band, the track's HDRI photo
/// (`remaster/sky/trackNN.exr`, 09-remaster 9.32) or the simulated atmosphere (#439, `atmosphere.rs`) [design choice]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SkySource {
    Classic,
    Hdri,
    Dynamic,
}

impl SkySource {
    pub const ALL: [SkySource; 3] = [SkySource::Classic, SkySource::Hdri, SkySource::Dynamic];
    pub const NAMES: [&'static str; 3] = ["Classic", "HDRI", "Dynamic"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
}

/// REMASTER sky dome constants (F11 window, 09-remaster 9.32) [design choice]
/// REMASTER time of day (#444 phase 7) [design choice]: the hour the Dynamic sky's sun stands at (`sky_dyn::DayArc`, fitted
/// through the track's own sun), and how fast the day runs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TimeOfDay {
    /// the hour at `clock` 0 (0..24)
    pub hour: f32,
    /// real minutes a whole day takes (0 = the time stands still)
    pub day_minutes: f32,
    /// seconds the day has run (the race's clock; 0 for a still time)
    pub clock: f32,
    /// #444 phase 8: the day starts at this preset's hour on the track's arc (over `hour`, `start`)
    pub preset: Option<crate::sky_dyn::DayPreset>,
}

impl TimeOfDay {
    /// A time that stands still at `hour`.
    pub fn at(hour: f32) -> TimeOfDay {
        TimeOfDay { hour, day_minutes: 0.0, clock: 0.0, preset: None }
    }

    /// A time that stands still at a preset (#444 phase 8).
    pub fn preset(p: crate::sky_dyn::DayPreset) -> TimeOfDay {
        TimeOfDay { preset: Some(p), ..TimeOfDay::at(f32::NAN) }
    }

    /// The hour at `clock` 0 on `arc`: the preset's, else `hour`, else (NaN, `--time own`) the track's own hour.
    pub fn start(&self, arc: &crate::sky_dyn::DayArc) -> f32 {
        match self.preset {
            Some(p) => p.hour(arc),
            None if self.hour.is_nan() => arc.own_hour,
            None => self.hour,
        }
    }

    /// The same time with its start written as an hour on `arc` (the F11 slider then moves it).
    pub fn resolved(self, arc: &crate::sky_dyn::DayArc) -> TimeOfDay {
        TimeOfDay { hour: self.start(arc), preset: None, ..self }
    }

    /// The hour now (0..24; NaN for `--time own`: the track's own hour, `sun_place_of`).
    pub fn hour_now(&self) -> f32 {
        (self.hour + self.run()).rem_euclid(24.0)
    }

    /// The hour now on the track's day `arc` (`start`): `--time own` with a running day starts at the own hour, a preset
    /// at its hour.
    pub fn hour_on(&self, arc: &crate::sky_dyn::DayArc) -> f32 {
        (self.start(arc) + self.run()).rem_euclid(24.0)
    }

    /// Hours the day has run since `clock` 0.
    fn run(&self) -> f32 {
        if self.cycles() { self.clock * 24.0 / (self.day_minutes * 60.0) } else { 0.0 }
    }

    /// The day runs (#444 phase 7 stage B): the sun moves with the race's clock.
    pub fn cycles(&self) -> bool {
        self.day_minutes > 0.0
    }

    /// Put the hour now at `h` (the F11 slider while a day runs): the start hour moves, the clock stays.
    pub fn set_now(&mut self, h: f32) {
        self.hour = (h - self.run()).rem_euclid(24.0);
        self.preset = None;
    }

    /// Another day length `m` (minutes, 0 = still) without a jump of the hour now on the day `arc`.
    pub fn set_day_minutes(&mut self, m: f32, arc: &crate::sky_dyn::DayArc) {
        let now = self.hour_on(arc);
        self.day_minutes = m.max(0.0);
        self.set_now(now);
    }

    /// `--time` (motorview and the game's shots): `H`, `H:MM` (0..24), `own` (the track's own hour) or a preset
    /// (`dawn`, `noon`, `dusk`, `night`, #444 phase 8), standing still.
    pub fn parse(s: &str) -> Option<TimeOfDay> {
        match crate::sky_dyn::DayPreset::parse(s.trim()) {
            Some(p) => Some(TimeOfDay::preset(p)),
            None => TimeOfDay::parse_hour(s).map(TimeOfDay::at),
        }
    }

    /// `H`, `H:MM` (0..24), or `own` (the track's own hour, NaN).
    pub fn parse_hour(s: &str) -> Option<f32> {
        if s.eq_ignore_ascii_case("own") {
            return Some(f32::NAN);
        }
        let (h, m) = s.split_once(':').unwrap_or((s, "0"));
        let (h, m): (f32, f32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
        let hour = h + m / 60.0;
        ((0.0..=24.0).contains(&hour) && (0.0..60.0).contains(&m)).then_some(hour)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SkyTune {
    /// exposure of the HDRI in stops (the file is scene-referred radiance, the world is not)
    pub exposure: f32,
    /// turn of the dome in degrees on top of the automatic sun alignment
    pub yaw: f32,
    /// the sun of cars and props (light and shadow direction) follows the HDRI's sun: its azimuth
    /// is the track's turned by `yaw`, its elevation the image's; off: the track's own sun
    pub sun: bool,
    /// the ambient light of cars and props is the HDRI's irradiance (SH), scaled to the track's
    /// ObjectAmbient in luminance; off: the flat ObjectAmbient
    pub ambient: bool,
    /// how much of the HDRI's colour the sky ambient keeps (0 = grey with the image's up/down
    /// contrast, 1 = the full tint); a saturated sky (track 1's red) would otherwise repaint the cars
    pub ambient_tint: f32,
}

impl Default for SkyTune {
    fn default() -> Self {
        SkyTune { exposure: -1.0, yaw: 0.0, sun: true, ambient: true, ambient_tint: 0.5 }
    }
}

/// REMASTER fog colour source (`FogTune::colour`, 17-fog-rework.md) [design choice]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum FogColour {
    /// the sky's colour at the horizon (`Look::horizon_band`, or the HDRI dome's horizon ring)
    #[default]
    Sky,
    /// the track's CueColour
    Track,
    /// an explicit colour (0..1, gamma)
    Rgb([f32; 3]),
}

/// REMASTER fog constants (17-fog-rework.md, F11 window) [design choice]: a distance ramp from
/// `start` to `full` reaching `opacity` (shape `t^curve`), an exponential height haze
/// `rho(y) = rho0 * exp(-(y - ground) / height)` integrated along the view ray in closed form, and a
/// guard that reaches 100 % at the clip plane; the in-scatter colour is `colour` plus a
/// Henyey-Greenstein sun glow. Distances in metres. Shader: `fog_remaster`, `fog_sky`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FogTune {
    /// distance fog starts (m)
    pub start: f32,
    /// distance where the distance fog reaches `opacity` (m)
    pub full: f32,
    /// the distance fog's maximum (0..1; the clip guard still reaches 1 at the clip plane)
    pub opacity: f32,
    /// ramp shape exponent (1 = linear like the original, higher = soft start)
    pub curve: f32,
    /// optical depth of the haze per 100 m at ground level (0 = no haze)
    pub density: f32,
    /// height scale (m): the haze thins to 1/e this far above the ground
    pub height: f32,
    pub colour: FogColour,
    /// scale of the fog colour (lifts dark night fog)
    pub brightness: f32,
    /// multiplier on the fog colour
    pub tint: [f32; 3],
    /// sun glow strength (times the track's daylight; 0 = none)
    pub glow: f32,
    /// Henyey-Greenstein g of the glow lobe (0 = round, 0.9 = tight around the sun)
    pub anisotropy: f32,
    /// how far above the horizon the fog climbs on the sky (0 = none, 1 = up to 30 degrees)
    pub sky_haze: f32,
    /// Volumetric: how much the street lamps' cones scatter in the haze (0 = none)
    pub lamps: f32,
    /// Volumetric: how much the haze darkens in the sun's shadow (0 = only the sun glow is shadowed, 1 = the whole haze)
    pub shafts: f32,
}

impl FogTune {
    /// the values every track starts from (`fog::TABLE` sets the rest)
    pub const BASE: FogTune = FogTune { start: 36.0, full: 180.0, opacity: 1.0, curve: 1.0, density: 0.3, height: 50.0, colour: FogColour::Sky, brightness: 1.0, tint: [1.0; 3], glow: 0.8, anisotropy: 0.5, sky_haze: 0.6, lamps: 5.0, shafts: 0.5 };
}

impl Default for FogTune {
    fn default() -> Self {
        Self::BASE
    }
}

/// REMASTER street lamp light [design choice, 11-dynamic-shadows.md phase 1]: world halos shine
/// down as cones onto cars and scene objects at night. The pre-lit world is not lit again (the
/// bake already holds its lamp pools). The F11 window edits this.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LampLightTune {
    /// multiplies the halo colour (times the track's darkness)
    pub gain: f32,
    /// multiplies the range taken from the lamp's height
    pub range: f32,
    /// half angle of the cone's full-strength part and of its edge, degrees
    pub inner: f32,
    pub outer: f32,
    /// how much a car's lamp shadow darkens the baked world (0: no lamp shadows at all)
    pub shadow: f32,
    /// depth bias of the lamp shadow maps, metres towards the lamp
    pub bias: f32,
    /// a lamp gets a shadow map only while a car under it is this close to the camera, metres
    pub distance: f32,
    /// how far a lamp's shadow reaches, times the lamp's light range (a shadow is longer than
    /// the pool of light it sits in: the car passes the lamp at speed)
    pub reach: f32,
    /// half angle from straight down within which a lamp casts shadows, degrees
    pub shadow_cone: f32,
    /// how far a car's headlight shadow reaches, metres (a car further ahead does not shadow the road)
    pub head_reach: f32,
    /// half angles of a headlight shadow map (horizontal, vertical), degrees; wider than the beam
    pub head_fov_x: f32,
    pub head_fov_y: f32,
}

impl LampLightTune {
    /// range of a lamp's shadow, metres
    fn shadow_range(&self, l: &LampLight) -> f32 {
        l.range * self.range * self.reach
    }
}

impl Default for LampLightTune {
    fn default() -> Self {
        LampLightTune { gain: 1.5, range: 1.0, inner: 30.0, outer: 65.0, shadow: 1.5, bias: 0.05, distance: 150.0, reach: 3.0, shadow_cone: 80.0, head_reach: 60.0, head_fov_x: 45.0, head_fov_y: 25.0 }
    }
}

/// REMASTER local light (#83, probes.rs) [design choice]: how the irradiance probes light cars
/// and props, `lin(sky) * mix(1, vis, occlusion) + bounce * gain` (shader.wgsl `local_ambient`).
/// The F11 window edits this; the bake does not depend on it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LocalLightTune {
    /// gain of the light bounced off the pre-lit world
    pub bounce: f32,
    /// how much of the sky occlusion is applied, 0..1 (0: the sky ambient everywhere)
    pub occlusion: f32,
}

impl Default for LocalLightTune {
    fn default() -> Self {
        LocalLightTune { bounce: 1.0, occlusion: 1.0 }
    }
}

/// MYW point lights per lit object: a cell holds at most 8 on the shipped tracks [O].
const MAX_MYW: usize = 16;

/// The two rows of a MYW point light in the shader: (position, range), (rgb, LightIntensity * intensity).
fn myw_rows(l: &crate::scene::ViewLight) -> [[f32; 4]; 2] {
    [[l.pos.x, l.pos.y, l.pos.z, l.range], [l.rgb[0], l.rgb[1], l.rgb[2], l.scale]]
}

/// CLASSIC scene objects light themselves from their own cell's point lights (0x439134), one record
/// per object in `Gpu::prop_lights` (shader.wgsl `prop_myw`): `PROP_REC` vec4 = (origin, count) and
/// `PROP_REC_LIGHTS` lights of two rows. A cell holds at most 8 on the shipped tracks [O].
const PROP_REC_LIGHTS: usize = 8;
/// (the last row of a record is the object's centreline tint)
const PROP_REC: usize = 2 + 2 * PROP_REC_LIGHTS;
/// capacity of the records and of the per-vertex record index (`Gpu::prop_of`); a frame beyond it
/// falls back to the merged list
const PROP_RECS: usize = 4096;
const PROP_VERTS: usize = 1 << 20;

/// Fill `g` with the MYW point lights `idx` (indices into `pl.lights`, nearest first when
/// trimmed); `by_model`: the light origin is the model's translation (cars), else the vertex.
/// The original's object axes from ours (scene.rs `to_view`: z negated)
const MYO_AXES: Vec3 = Vec3::new(1.0, 1.0, -1.0);

/// CLASSIC Glenz (#549): the Reflection map UV of an env vertex, 3.1 `0x458a93..0x458d5a` (constants `0x50affe..0x50b052`),
/// all in the object's own MYO frame: `p` the vertex, `n` its normal, `eye` the camera. The eye ray reflected, R = 2(N·E)N - E
/// with E = eye - p, meets the ellipsoid x² + y² + z²/2 = 5.5² at h (the far root); u = 0.1945 (π/2 - acos series of
/// -h.x/5.5 + 1), v = 0.1945 h.z (clamped to ±5) + 0.03 odo. The series' x⁷ term 0.44642857 is 10x the true 15/336, as
/// the binary has it. No hit (or behind): u = v = odo. The shader's `glenz_uv` is the same: change both.
fn glenz_uv(p: Vec3, n: Vec3, eye: Vec3, odo: f32) -> [f32; 2] {
    let e = eye - p;
    let r = 2.0 * n.dot(e) * n - e;
    let a = r.x * r.x + r.y * r.y + 0.5 * r.z * r.z;
    if a <= 0.0 {
        return [odo; 2];
    }
    let b = 2.0 * (r.x * p.x + r.y * p.y + 0.5 * r.z * p.z) / a;
    let c = p.x * p.x + p.y * p.y + 0.5 * p.z * p.z - 30.25;
    let d = 0.25 * b * b - c / a;
    let t = -0.5 * b + d.max(0.0).sqrt();
    if d < 0.0 || t < 0.0 {
        return [odo; 2];
    }
    let h = p + t * r;
    let x = -h.x / 5.5;
    let x2 = x * x;
    let s = x * (1.0 + x2 * (1.0 / 6.0 + x2 * (0.075 + x2 * 0.446_428_57)));
    [0.1945 * (std::f32::consts::FRAC_PI_2 - s + 1.0), (0.1945 * h.z).clamp(-5.0, 5.0) + 0.03 * odo]
}

/// The MYW point lights `idx` of `pl` into the globals, at most `MAX_MYW`. REMASTER hide boxes (#689): the lights `off`
/// (`GpuScene::myw_off`) are left out before the cut, so the next one moves up; empty = all of them (the old bits).
fn set_myw(g: &mut Globals, pl: &PointLights, idx: &[u16], by_model: bool, off: &[bool]) {
    let mut n = 0;
    for &k in idx.iter().filter(|&&k| !off.get(k as usize).copied().unwrap_or(false)).take(MAX_MYW) {
        [g.myw[2 * n], g.myw[2 * n + 1]] = myw_rows(&pl.lights[k as usize]);
        n += 1;
    }
    g.myw_n = [n as f32, by_model as u32 as f32, 0.0, 0.0];
}

/// Dynamic lights per frame: the ones nearest the camera.
const MAX_LIGHTS: usize = 32;
// REMASTER dynamic lights [design choice, not in the original]: each scene-object halo (blinkers,
// flashing cones) lights the road, walls and cars within this range (metres), in its colour
// times its texture's tint (`HaloInst::tint`) times the object's animated scale, so the
// light blinks with the halo.
motor_tune::tunable! {
    /// Remaster dynamic lights: each scene-object halo (blinkers, flashing cones) lights the road, walls and cars within this range.
    /// range: 1..40
    /// unit: m
    /// area: Graphics/Lights
    pub PROP_LIGHT_RANGE: f32 = 7.0;
    /// Remaster dynamic lights: gain of the scene-object halos' light.
    /// range: 0..8
    /// area: Graphics/Lights
    PROP_LIGHT_GAIN: f32 = 2.0;
}
/// Car light spots per frame: two headlights and two tail lights per car for 8 cars.
pub(crate) const MAX_SPOTS: usize = 32;
// REMASTER car lights [design choice, not in the original: its car halos light nothing]. The
// front halos of a car (all 10 cars: two warm-white headlights at game z > 0, two red tail
// lights at z < 0 [O: MYO halo records]) become spot lights with a procedural low-beam
// cookie (`headlight` in shader.wgsl), the rear ones short red spots facing backwards with a
// wide cone, so they light the road and the car behind but not their own body (a point
// light there turned the whole rear red). Both are scaled by the track's darkness (`Look::darkness`), so they show
// at night and fade out on daylight tracks. Braking raises the tail lights (light and halo)
// by `BRAKE_GAIN`.
motor_tune::tunable! {
    /// Remaster car headlight spot range.
    /// range: 5..150
    /// unit: m
    /// area: Graphics/Lights
    pub HEADLIGHT_RANGE: f32 = 35.0;
    /// Remaster car tail light spot range.
    /// range: 0.5..20
    /// unit: m
    /// area: Graphics/Lights
    pub TAIL_LIGHT_RANGE: f32 = 4.0;
}

/// REMASTER look of one kind of car lamp, headlights and tail lights tuned apart and apart from
/// the world and scene-object halos [design choice]. A lamp's halo gain is
/// (lerp(`halo`, `night`, night) + facing × lerp(`glare_day`, `glare`, night)) × (1 + (`brake_halo` - 1) × brake),
/// with night = the track's darkness and facing = (beam axis · direction to the eye)^4 (looking
/// into the beam: oncoming cars, the mirror). By day the lamp is only a bright glow: the spot
/// light on the road is scaled by the darkness and stays off. Size, burst and spot go from the resting value to the
/// `brake_*` one with the car's brake input. Everything is multiplied into the shared pipeline
/// values, so 1.0 is "as a world halo".
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LampTune {
    /// halo gain (× `CAR_HALO_BRIGHTNESS`), by day
    pub halo: f32,
    /// halo gain at full darkness (blended with `halo` by the track's darkness), and the extra gain / quad growth looking into the beam
    pub night: f32,
    pub glare: f32,
    pub glare_size: f32,
    /// extra halo gain looking into the beam by day (× (1 - night)); the lamp shines without lighting the road
    pub glare_day: f32,
    /// halo quad size, and the starburst's size and strength (× the halo's colour), at rest
    pub size: f32,
    pub burst_size: f32,
    pub burst_gain: f32,
    /// colour scale of the lamp's halos and bursts (the car's `REMASTER_HALO_SCALE`)
    pub scale: f32,
    /// spot light gain on the road and the cars behind
    pub spot: f32,
    /// lens flare strength × (`flare_day` + `flare_night` × night + `brake_flare` × brake)
    pub flare: f32,
    pub flare_day: f32,
    pub flare_night: f32,
    /// at full brake: halo gain multiplier, quad size, burst size and strength, spot gain
    /// (adds `brake_spot` × brake to 1) and flare strength
    pub brake_halo: f32,
    pub brake_size: f32,
    pub brake_burst_size: f32,
    pub brake_burst_gain: f32,
    pub brake_spot: f32,
    pub brake_flare: f32,
    /// generated cars: gain and width of the halo strips along the lamp's lit pattern
    /// (`HaloStrip`; the anchor record keeps the burst, spot and flare)
    pub strip: f32,
    pub strip_width: f32,
}

impl CarLightTune {
    /// the brake input of car `mesh` (a car mesh index) for its lights
    fn brake(&self, f: &Frame, mesh: usize) -> f32 {
        f.car_brake.get(mesh / CAR_MESHES).copied().unwrap_or(0.0).max(self.brake_preview)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl LampTune {
    pub fn halo_gain(&self, night: f32, facing: f32, brake: f32) -> f32 {
        (lerp(self.halo, self.night, night) + facing * lerp(self.glare_day, self.glare, night)) * (1.0 + (self.brake_halo - 1.0) * brake)
    }
    pub fn halo_size(&self, night: f32, facing: f32, brake: f32) -> f32 {
        lerp(self.size, self.brake_size, brake) * (1.0 + night * self.glare_size * facing)
    }
    pub fn burst_size(&self, brake: f32) -> f32 {
        lerp(self.burst_size, self.brake_burst_size, brake)
    }
    pub fn burst_gain(&self, brake: f32) -> f32 {
        lerp(self.burst_gain, self.brake_burst_gain, brake)
    }
    pub fn spot_gain(&self, brake: f32) -> f32 {
        self.spot * (1.0 + self.brake_spot * brake)
    }
    pub fn flare_strength(&self, night: f32, brake: f32) -> f32 {
        self.flare * (self.flare_day + self.flare_night * night + self.brake_flare * brake)
    }
}

/// REMASTER car lights [design choice, not in the original: its car halos light nothing]: the
/// front halos of a car (all 10 cars: two warm-white headlights at game z > 0, two red tail
/// lights at z < 0 [O: MYO halo records]) become spot lights with a procedural low-beam
/// cookie (`headlight` in shader.wgsl), the rear ones short red spots facing backwards with a
/// wide cone, so they light the road and the car behind but not their own body (a point
/// light there turned the whole rear red). Both are scaled by the track's darkness
/// (`Look::darkness`), so they show at night and fade out on daylight tracks. Braking raises
/// the tail lights (light, halo and burst, `LampTune`). The F11 window edits this.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CarLightTune {
    pub head: LampTune,
    pub tail: LampTune,
    /// DEBUG: every car brakes at least this much (0 = off), to tune the brake look standing
    pub brake_preview: f32,
}

impl Default for CarLightTune {
    fn default() -> Self {
        CarLightTune {
            brake_preview: 0.0,
            head: LampTune {
                halo: 5.0,
                night: 3.0,
                glare: 8.0,
                glare_size: 0.3,
                glare_day: 8.0,
                size: 1.0,
                burst_size: 1.0,
                burst_gain: 1.0,
                scale: 0.5,
                spot: 4.0,
                flare: 0.8,
                flare_day: 0.25,
                flare_night: 1.0,
                brake_halo: 1.0,
                brake_size: 1.0,
                brake_burst_size: 1.0,
                brake_burst_gain: 1.0,
                brake_spot: 0.0,
                brake_flare: 0.0,
                strip: 1.0,
                strip_width: 1.0,
            },
            tail: LampTune {
                halo: 0.5,
                night: 1.0,
                glare: 0.0,
                glare_size: 0.0,
                glare_day: 0.0,
                size: 1.0,
                burst_size: 0.5,
                burst_gain: 0.4,
                scale: 0.5,
                spot: 0.6,
                flare: 0.2,
                flare_day: 0.125,
                flare_night: 0.5,
                brake_halo: 5.0,
                brake_size: 1.15,
                brake_burst_size: 1.2,
                brake_burst_gain: 0.8,
                brake_spot: 1.5,
                brake_flare: 1.0,
                strip: 1.2,
                strip_width: 1.0,
            },
        }
    }
}

// Horizontal field of view: camera zoom 1.0 set at race init (0x458988) gives
// atan(1/zoom) * 360/pi = 90 degrees (0x40b380) [I: horizontal].
motor_tune::tunable! {
    /// Horizontal field of view: camera zoom 1.0 gives 90 degrees (0x458988, 0x40b380) [I: horizontal].
    /// range: 30..140
    /// unit: deg
    /// area: Graphics/View
    pub FOV_X: f32 = 90.0;
}
/// Widescreen, Vert+ (#446 Classic, #479 Remaster; design choice): the original draws a 4:3 field (`FOV_X` across, 0.75 of
/// that up) and stretches it to any window, so at 16:9 its picture is squashed to 75 % in height [O, #275 pixel-match, 15
/// pairs]. We keep square pixels and the original's height of view: the aspect that sets the vertical field is capped at
/// 4:3, so a window wider than 4:3 sees more to the sides (106 degrees across at 16:9) and the same above and below as the
/// original. At 4:3 and narrower the field is the original's (a narrower window sees less, not a taller picture).
/// `vert_plus` is false for the mirror, the other viewports and the cameras with `Camera::lens_across` (Cine): `FOV_X`
/// across at every aspect.
pub fn field_aspect(vert_plus: bool, aspect: f32) -> f32 {
    if vert_plus {
        aspect.min(4.0 / 3.0)
    } else {
        aspect
    }
}
// CLASSIC design choice (#448): the sky image band is sized for a 480-line screen, so it looks the same at every resolution. The original
// (0x443a68) draws it 196 screen pixels tall at any resolution, one image across the screen: `DebugView::sky_lines` / `sky_stretch` show that.
motor_tune::tunable! {
    /// Classic: the sky image band is sized for a 480-line screen (0x443a68).
    /// range: 120..2160
    /// unit: px
    /// area: Graphics/View
    SKY_REF_LINES: f32 = 480.0;
}
/// CLASSIC sky band: U advances by (heading step in degrees) / 100 per frame (0x443caf = 100.0,
/// 0x4d3865 = 180.0, 0x443e10..0x443e43): one image per 100 degrees of turn [O].
const SKY_U_PER_RAD: f32 = 180.0 / (std::f32::consts::PI * 100.0);

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// bank about the view axis, radians (the TV camera's car-mounted shots)
    pub roll: f32,
    /// 1.0 = the normal horizontal field of view (`FOV_X`); the TV camera zooms (0x40b498)
    pub zoom: f32,
    /// multiplier of the far plane (the TV camera, 0x40b564)
    pub far_k: f32,
    /// lens shift (#441, design choice): where the view axis lands, in NDC (0 = the window's centre). Only motorview's Cine
    /// preview sets it (`cine::preview_cam`), so its frame can sit beside the dock; every other camera keeps it zero
    pub shift: glam::Vec2,
    /// Cine cameras (#479, design choice): the zoom sets the field across the window at any aspect, as a .cine file's FOV
    /// does. False = the main view's Vert+ (`field_aspect`).
    pub lens_across: bool,
    /// motorview `--ortho-views` (#513, design choice): a parallel projection, metres from the view's centre to its top
    /// edge; 0 = the perspective lens (every other camera). The car body levels count the car as near (`car_levels`).
    pub ortho: f32,
}

impl Camera {
    pub fn new(pos: Vec3, yaw: f32, pitch: f32) -> Self {
        Camera { pos, yaw, pitch, roll: 0.0, zoom: 1.0, far_k: 1.0, shift: glam::Vec2::ZERO, lens_across: false, ortho: 0.0 }
    }
    /// From a game-space orientation (columns right, up, forward; the view space negates z).
    pub fn from_rot(eye_game: Vec3, rot: glam::Mat3, zoom: f32, far_k: f32) -> Self {
        let flip = Vec3::new(1.0, 1.0, -1.0);
        let (f, u) = (rot.z_axis * flip, rot.y_axis * flip);
        let mut c = Camera::new(eye_game * flip, f.x.atan2(-f.z), f.y.clamp(-1.0, 1.0).asin());
        let (r0, u0) = (c.right(), c.right().cross(f));
        c.roll = u.dot(r0).atan2(u.dot(u0));
        (c.zoom, c.far_k) = (zoom, far_k);
        c
    }
    /// The up vector with the roll applied.
    pub fn up(&self) -> Vec3 {
        let (r, f) = (self.right(), self.forward());
        r.cross(f) * self.roll.cos() + r * self.roll.sin()
    }
    pub fn looking(pos: Vec3, dir: Vec3) -> Self {
        Camera::new(pos, dir.x.atan2(-dir.z), 0.0)
    }
    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), -self.yaw.cos() * self.pitch.cos())
    }
    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }
}

/// CLASSIC car shading (the original's 0 Flat, 1 Gouraud, 2 Reflection, in this order as in its
/// config; globals 0x4ebfd8 / 0x4b014c, 05-formats "Flat car shading"), and patch 2.1+'s 3 Glenz (3.1 exe:
/// config `+0xaf4`, race start `0x4750e3` sets Reflection plus the flag `0x749f30`; 05-formats "Glenz car
/// shading", #549). Flat is Classic only: Remaster draws it as Gouraud, and Glenz as Reflection. Remaster's
/// Enhanced paint is `RemasterView::enhanced_paint`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CarShading {
    Flat,
    Gouraud,
    Reflection,
    Glenz,
}

impl CarShading {
    pub const ALL: [CarShading; 4] = [CarShading::Flat, CarShading::Gouraud, CarShading::Reflection, CarShading::Glenz];
    pub const NAMES: [&'static str; 4] = ["Flat", "Gouraud", "Reflection", "Glenz"];
    /// the env-mapped paint is on (Reflection, and Glenz, which draws Reflection's env polygons in two passes)
    pub fn reflects(self) -> bool {
        matches!(self, CarShading::Reflection | CarShading::Glenz)
    }
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
    /// the next (or previous) mode, wrapping
    pub fn cycle(self, fwd: bool) -> Self {
        let n = Self::ALL.len();
        Self::ALL[if fwd { (self as usize + 1) % n } else { (self as usize + n - 1) % n }]
    }
}

/// CLASSIC car detail (the original's `CarDetail`, 0 Low, 1 Medium, 2 High; config `+0x9cc`). It
/// sets the first body mesh level (`0x45effe` passes 2 - CarDetail to `0x40b888`, which loads
/// `OBJ[max(i, 2 - CarDetail)]` for level i): High OBJ0 then OBJ1, Medium OBJ1, Low OBJ2, whose
/// wheels are built in (Low attaches no wheel objects, `0x45f436`). The D3D and Glide renderers draw
/// only levels 0 and 1 (`0x4ebedc` stays 1 in the software renderer alone), 05-formats "MYO". Classic
/// only; Remaster always draws the full model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CarDetail {
    Low,
    Medium,
    High,
}

// CLASSIC the near/far switch of the body levels, metres at zoom 1 on a 512 px wide screen
// (`0x4cf243` = 20.0 times level + 1, `0x4d2fd5` = 1/512, `0x4395a8..0x4395d4`).
motor_tune::tunable! {
    /// Classic: near/far switch of the body levels, metres at zoom 1 on a 512 px wide screen (0x4cf243).
    /// range: 1..200
    /// unit: m
    /// area: Graphics/View
    LOD_SWITCH: f32 = 20.0;
    /// Classic: the screen width `LOD_SWITCH` is measured at (0x4d2fd5).
    /// range: 64..4096
    /// unit: px
    /// area: Graphics/View
    LOD_WIDTH: f32 = 512.0;
}

// REMASTER (design choice): a generated car is drawn with its original model (OBJ0 and the original
// wheels) once it is this many pixels long on screen at "Car detail distance" 100 %; the percent
// scales the switch distance (`RemasterView::CAR_LOD_DISTANCE`). The length is the cars' about 4.5 m.
motor_tune::tunable! {
    /// Remaster: a generated car is drawn with its original model once it is this many pixels long at "Car detail distance" 100 %.
    /// range: 4..300
    /// unit: px
    /// area: Graphics/View
    GEN_SWITCH_PX: f32 = 30.0;
    /// Remaster: the car length the generated-car switch distance assumes.
    /// range: 2..10
    /// unit: m
    /// area: Graphics/View
    GEN_CAR_LENGTH: f32 = 4.5;
}
// the switch distance holds a band of this fraction either side, so a car on the line does not flicker
motor_tune::tunable! {
    /// Remaster: the switch distance holds a band of this fraction either side, so a car on the line does not flicker.
    /// range: 0..0.8
    /// area: Graphics/View
    GEN_SWITCH_BAND: f32 = 0.15;
}

/// REMASTER: the distance in metres past which a generated car is drawn with the original model, at
/// `percent` of the default, for a screen `width` pixels wide and camera `zoom`.
fn gen_switch_distance(percent: u32, zoom: f32, width: f32) -> f32 {
    let px_per_m = zoom * width * 0.5 / (FOV_X.get().to_radians() * 0.5).tan();
    GEN_CAR_LENGTH.get() * px_per_m / GEN_SWITCH_PX.get().max(0.1) * percent as f32 / 100.0
}

/// REMASTER: whether a car at `dist` metres takes the original model: past the switch distance, with the
/// band either side keeping the `was_far` choice of the last frame (None: the plain threshold).
fn gen_far(dist: f32, switch: f32, was_far: Option<bool>) -> bool {
    match was_far {
        Some(was) if dist > switch * (1.0 - GEN_SWITCH_BAND.get()) && dist < switch * (1.0 + GEN_SWITCH_BAND.get()) => was,
        _ => dist > switch,
    }
}

impl CarDetail {
    pub const ALL: [CarDetail; 3] = [CarDetail::Low, CarDetail::Medium, CarDetail::High];
    pub const NAMES: [&'static str; 3] = ["Low", "Medium", "High"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
    /// The body mesh (0 = OBJ0, 1 = OBJ1, 2 = OBJ2) at `dist` metres from the camera: level 0 while
    /// `20 * zoom * width / 512 >= dist`, else level 1, both raised to the detail's first level.
    pub fn body_level(self, dist: f32, zoom: f32, width: f32) -> usize {
        let far = LOD_SWITCH.get() * zoom * width / LOD_WIDTH.get().max(1.0) < dist;
        (far as usize).max(2 - self as usize)
    }
}

/// Graphics mode (09-remaster): Classic draws like the original; Remaster adds our modern
/// features on top of the same scene. One key (F9) flips it at any time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RenderMode {
    Classic,
    Remaster,
}

impl RenderMode {
    pub const NAMES: [&'static str; 2] = ["Classic", "Remaster"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| [RenderMode::Classic, RenderMode::Remaster][i])
    }
    pub fn toggle(self) -> Self {
        match self {
            RenderMode::Classic => RenderMode::Remaster,
            RenderMode::Remaster => RenderMode::Classic,
        }
    }
}

/// REMASTER options, used only in Remaster mode (none are in the original). Every per-mode
/// choice goes here (09-remaster 9.4 "cheap wins" and 9.9).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RemasterView {
    /// Enhanced car paint: per-pixel clear coat over a cube map of the real surroundings
    /// captured around the followed car each frame [design choice]
    pub enhanced_paint: bool,
    /// Dynamic lights: blinkers and flashing cones light their surroundings [design choice]
    pub dynamic_lights: bool,
    /// anti-aliasing of the render stage (MSAA / SSAA, `msaa()`); MSAA also gives alpha to
    /// coverage on colour-keyed textures [design choice]
    pub render_aa: RenderAa,
    /// anti-aliasing of the post-processing stage (FXAA / SMAA / TAA); combines with `render_aa`
    pub post_aa: PostAa,
    /// texture anisotropy (one of `ANISOTROPY_LEVELS`; 1 = trilinear only)
    pub anisotropy: u16,
    /// cars and scene objects lit per pixel (off: per vertex like Classic)
    pub pixel_light: bool,
    /// fog per pixel (off: per vertex)
    pub pixel_fog: bool,
    /// fog curve (Enhanced needs `pixel_fog`) and its constants
    pub fog_style: FogStyle,
    /// None = the track's own values (`Look::fog`); Some = an override (F11, `--fog-tune`)
    pub fog_tune: Option<FogTune>,
    /// REMASTER rain (#201): None = the wet scene's own rain look (`Look::weather`); Some = the F11 override. A dry scene
    /// takes none either way (the weather is the race's, not the view's)
    pub weather_tune: Option<crate::weather::WeatherLook>,
    /// REMASTER rain (#638 phase 4): the water drops on the camera's lens in a wet race (`Frame::lens`, 09-remaster
    /// 9.47.6); off: no lens pass, the rest of the rain look stays [design choice]
    pub camera_drops: bool,
    /// clear coat (Fresnel) on Reflection paint
    pub clear_coat: bool,
    /// post pass strengths in percent (post.wgsl): colour grade, vignette, film grain;
    /// the pass runs when any is above 0
    pub grade: u32,
    pub vignette: u32,
    pub grain: u32,
    /// HDR: the full-screen view is composited in linear light into a float target, then
    /// tonemapped (09-remaster 9.10); off: gamma space like Classic
    pub hdr: bool,
    pub tonemap: Tonemap,
    /// HDR exposure in percent (`EXPOSURE_RANGE`)
    pub exposure: u32,
    /// HDR bloom strength in percent (0 = off)
    pub bloom: u32,
    /// ambient occlusion in percent (0 = off): contact darkening from the depth buffer
    /// (ssao.wgsl, 09-remaster 9.28)
    pub ssao: u32,
    /// halos drawn with the analytic shape (`fs_halo_remaster`, 09-remaster 9.11); off: the
    /// original halo sprites
    pub smooth_halos: bool,
    /// lens flares computed in the shader (`fs_halo_remaster`, 09-remaster 9.11 step 4), from
    /// lamps, car lights and blinkers; off: the hex.iff flares of the software drawer (`flare_quads`)
    pub smooth_flares: bool,
    /// retro-reflective road signs: the headlights flare off them at night, a faint sheen by day
    /// (`retro_light`, 09-remaster 9.14)
    pub retro_signs: bool,
    /// the modern race HUD (09-remaster 9.21): TrueType fonts and distance fields at the
    /// window's resolution; off: the bitmaps scaled up like Classic
    pub modern_hud: bool,
    /// the modern front end (09-remaster 9.24): vector dial, glass plate and Motorhead title
    /// font at the window's aspect; off: the original menu art. Screens migrate one by one.
    pub modern_menu: bool,
    /// cars cast real sun shadows from a shadow map onto the world and each other (09-remaster
    /// 9.15); off: the original's projected shadow
    pub car_shadows: bool,
    /// with the MotionBlur option on: per-pixel velocity blur (camera from depth, cars from
    /// their own motion; 09-remaster 9.17) in place of the original's frame blend
    pub velocity_blur: bool,
    /// with the SkidMarks option on: tread-textured marks that fade in and out, darker where the
    /// slide is harder (`fs_skid`), in place of the original's flat strips
    pub skids_detailed: bool,
    /// car models generated with more polygons and smooth normals in place of the MYO meshes
    /// (09-remaster 9.20; the wheels so far); off: the original meshes
    pub generated_cars: bool,
    /// generated world fill pieces (12-world-fill) drawn after the world
    pub world_fill: bool,
    /// DEBUG the tree pack's 3D models in place of the original's tree and bush cards (procgen/trees.rs,
    /// #389); off: the cards. Off, in no menu and not saved until the models are good enough to ship
    /// (design choice): `--trees on` only
    pub tree_models: bool,
    /// the procedural water surfaces (16-water) in place of the original's flat water textures;
    /// off: the textures. The water bodies are read from the fill file whatever World fill says
    pub water: bool,
    /// the water mirrors the scene around it (screen-space reflections from the water pass's
    /// scene copy, 16-water "SSR"); off: the sky reflection only
    pub water_ssr: bool,
    /// REMASTER glass curtain walls (#626, procgen/glass.rs): the faces a track's `Glass` lines name are drawn as
    /// reflective glass over the Facade005 pane atlas; Off: their original texture; Ssr (#626 phase 3) adds the
    /// screen-space reflections of the scene (glass_ssr.wgsl)
    pub glass: GlassLevel,
    /// REMASTER ray tracing master switch (#760, 09-remaster 9.53.9): the effects below trace only while it is on. It
    /// never writes them, so they keep their state while it is off; read them through `traced_reflections` /
    /// `traced_sun_shadows` / `traced_lamp_shadows` / `traced_fog_beams` / `traced_ao`. Not `Display::ray_tracing`,
    /// which only asks the device for ray tracing
    pub rt: bool,
    /// REMASTER ray tracing (#625 phase 2, 09-remaster 9.53): gloss, metallic and pearl paint mirrors the traced scene
    /// (rt.wgsl), the env cube where the ray misses; needs `Gpu::rt_available` (else no effect, the row is hidden)
    pub rt_reflections: bool,
    /// REMASTER ray tracing (#625 phase 4, 09-remaster 9.53.3): with Shadows Real, the sun's shadow is one traced ray per
    /// pixel of the main view (shader.wgsl `rt_sun_vis`) in place of the car map's, the cascades' and the probes' lookups;
    /// needs `Gpu::rt_available` (else no effect, the row is hidden). Settings key `RemasterRtShadows` (#760 phase 2: the
    /// sun's alone; the lamps and the fog beams have their own switches)
    pub rt_sun_shadows: bool,
    /// REMASTER ray tracing (#625 phase 5, #760 phase 2): with Dynamic lights and Light shadows on, the car lights' and
    /// lamps' shadows traced (shader.wgsl `rt_light_vis`, render.rs `RT_LIGHT_FLAG` / `RT_LAMP_FLAG`)
    pub rt_lamp_shadows: bool,
    /// REMASTER ray tracing (#743, #760 phase 2): the headlight beams and lamp cones of the volumetric fog stop at what is in
    /// the way (volfog_rt.wgsl); only where the lamp shadows trace
    pub rt_fog_beams: bool,
    /// REMASTER ray tracing (#760 phase 2): the traced shadows' softness in percent of shader.wgsl `RT_SUN_CONE` /
    /// `RT_LIGHT_SOFT` (0 = hard edges, one ray; the jitter is TAA's, so no effect without it), `RT_SOFTNESS`
    pub rt_softness: u32,
    /// REMASTER ray tracing (#760 phase 2): how far a reflected ray looks (m; shader.wgsl `RT_REFL_FAR` is the 400 m of
    /// it), `RT_REFL_DISTANCE`
    pub rt_refl_distance: u32,
    /// REMASTER ray tracing (#760 phase 2): the traced ambient occlusion's radius (cm; the screen-space pass keeps
    /// `SSAO_RADIUS`), `RT_AO_REACH`
    pub rt_ao_reach: u32,
    /// REMASTER ray tracing (#742, 09-remaster 9.53.6): with Ambient occlusion on, its first pass traces short rays
    /// against the scene (rtao.wgsl) in place of the depth buffer's horizons; the blur, strength and multiply stay. Needs
    /// `Gpu::rt_available` (else the screen-space pass, the row is hidden)
    pub rt_ao: bool,
    /// lit objects (cars, props) take their ambient light from the irradiance probes along the
    /// road (#83, probes.rs): darker in tunnels, tinted by the lit walls around them
    pub local_light: bool,
    /// the user's texture pack (#211, texpack.rs): upscaled colour, normal and roughness maps over
    /// the original textures; off: the originals. No effect when the install has no pack
    pub texture_pack: bool,
    pub local_tune: LocalLightTune,
    /// the modern HUD's glass rev meter (09-remaster 9.21 phase 4): glow, glass, halo and
    /// cross-section
    pub rev_meter: crate::revmeter::RevMeterTune,
    /// the sky in place of the band: the track's HDRI (`remaster/sky/trackNN.exr`, 09-remaster 9.32; tracks without
    /// a file keep the band) or the simulated atmosphere (#439, `atmosphere.rs`)
    pub sky: SkySource,
    /// the HDRI dome's F11 values (exposure, turn, sun); the sky ambient and its tint apply to both domes
    pub sky_tune: SkyTune,
    /// the Dynamic sky's recipe: the F11 override (None: the track's own, `sky_dyn::load`)
    pub sky_recipe: Option<crate::sky_dyn::Recipe>,
    /// DEBUG the Dynamic sky's cloud clock held at this many seconds (`--sky-time`; None: the animation clock): the
    /// clouds stand still where the wind has carried them by then, so a shot repeats whatever frames came before it
    pub sky_time: Option<f32>,
    /// DEBUG the Dynamic sky's time of day (#444 phase 7, `--time`, F11; None: the track's own sun or `sun_place`): the sun
    /// on the track's day arc (`sky_dyn::DayArc`); not saved yet (phase 8)
    pub time_of_day: Option<TimeOfDay>,
    /// the Dynamic sky's cloud march: steps and how fast the cloud map is refreshed (#439 phase 4)
    pub cloud_quality: CloudQuality,
    /// head and tail light halos, bursts, spots and flares (F11 window)
    pub car_lights: CarLightTune,
    /// street lamps as downward lights on cars (F11 window)
    pub lamp_lights: LampLightTune,
    /// which street lamp and headlight shadow maps are drawn (11-dynamic-shadows phase 4)
    pub light_shadows: LightShadows,
    /// map size and filtering of the lamp and headlight shadows
    pub shadow_quality: ShadowQuality,
    /// shell grass over the world's grass textures (procgen/grass.rs, 18-grass.md): off, or the
    /// shell count and reach of the bodies scaled by the level
    pub grass: GrassLevel,
    /// how far out the grass reaches, percent (`GRASS_RANGE`): scales the shells' reach and, at
    /// Ultra, the blades' (18-grass.md "Option")
    pub grass_range: u32,
    /// REMASTER: how far away a generated car switches to its original model, percent of the default
    /// (`CAR_LOD_DISTANCE`, `gen_switch_distance`); 400 % is about 7 px, in practice never
    pub car_lod_distance: u32,
    /// how thick the Enhanced / Volumetric fog is, percent (`FOG_STRENGTH`): scales the height haze's
    /// density and pulls the distance fog's start and full distance in or out (17-fog-rework.md "Fog strength")
    pub fog_strength: u32,
}

impl Default for RemasterView {
    fn default() -> Self {
        RemasterView {
            enhanced_paint: true,
            dynamic_lights: true,
            render_aa: RenderAa { kind: RenderAaKind::Msaa, strength: AA_STOP_STRENGTH[2] },
            post_aa: PostAa { kind: PostAaKind::Off, strength: AA_STOP_STRENGTH[2] },
            anisotropy: 16,
            pixel_light: true,
            pixel_fog: true,
            fog_style: FogStyle::Enhanced,
            fog_tune: None,
            weather_tune: None,
            camera_drops: true,
            clear_coat: true,
            grade: 0,
            vignette: 0,
            grain: 0,
            hdr: true,
            tonemap: Tonemap::Neutral,
            exposure: 100,
            bloom: 50,
            ssao: 50,
            smooth_halos: true,
            smooth_flares: true,
            retro_signs: true,
            modern_hud: true,
            modern_menu: true,
            car_shadows: true,
            velocity_blur: true,
            skids_detailed: true,
            generated_cars: true,
            world_fill: true,
            tree_models: false,
            water: true,
            water_ssr: true,
            glass: GlassLevel::Ssr,
            // [design choice, #625]: off while wgpu's ray queries are experimental (phase 5 decides)
            rt: false,
            rt_reflections: false,
            rt_sun_shadows: false,
            rt_lamp_shadows: false,
            rt_fog_beams: false,
            rt_ao: false,
            // (#760 phase 2: the values the shaders had before the sliders)
            rt_softness: 100,
            rt_refl_distance: 400,
            rt_ao_reach: 150,
            // [design choice, #83 phase 4]: on; costs about 0.1 ms a frame at 1080p and 0.1 s at
            // load from the cache (the first run of a track bakes in the background)
            local_light: true,
            texture_pack: true,
            local_tune: Default::default(),
            // [design choice, #439 phase 4]: the Dynamic sky (clouds, track moods, moon and stars); HDRI stays selectable
            sky: SkySource::Dynamic,
            sky_tune: Default::default(),
            sky_recipe: None,
            sky_time: None,
            time_of_day: None,
            cloud_quality: CloudQuality::Medium,
            rev_meter: Default::default(),
            car_lights: Default::default(),
            lamp_lights: Default::default(),
            light_shadows: LightShadows::All,
            shadow_quality: ShadowQuality::High,
            grass: GrassLevel::Full,
            grass_range: 100,
            car_lod_distance: 100,
            fog_strength: 100,
        }
    }
}

/// REMASTER grass level (18-grass.md) [design choice]: Short halves the bodies' shells and
/// reach (8 shells, 40 m at the defaults), Full keeps them (16, 80 m), Ultra adds the blade
/// geometry near the camera (Gitea #31; `Gpu::blade_pass`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GrassLevel {
    Off,
    Short,
    Full,
    Ultra,
}

impl GrassLevel {
    pub const ALL: [GrassLevel; 4] = [GrassLevel::Off, GrassLevel::Short, GrassLevel::Full, GrassLevel::Ultra];
    pub const NAMES: [&'static str; 4] = ["Off", "Short", "Full", "Ultra"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
    /// the scale of the bodies' shell counts and reach
    pub fn factor(self) -> f32 {
        match self {
            GrassLevel::Off => 0.0,
            GrassLevel::Short => 0.5,
            GrassLevel::Full | GrassLevel::Ultra => 1.0,
        }
    }
    /// the Ultra blades are placed and drawn
    pub fn blades(self) -> bool {
        self == GrassLevel::Ultra
    }
}

/// REMASTER glass curtain walls (#626): Off = the original texture, Reflective = the pane atlas under the sky / env cube
/// reflection (phase 1), Ssr = that plus screen-space reflections of the scene (phase 3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GlassLevel {
    Off,
    Reflective,
    Ssr,
}

impl GlassLevel {
    pub const ALL: [GlassLevel; 3] = [GlassLevel::Off, GlassLevel::Reflective, GlassLevel::Ssr];
    /// the menu's values
    pub const NAMES: [&'static str; 3] = ["Off", "Reflective", "Reflective + SSR"];
    /// settings.cfg / command-line words
    pub const KEYS: [&'static str; 3] = ["off", "reflective", "ssr"];
    pub fn key(self) -> &'static str {
        Self::KEYS[self as usize]
    }
    /// a key or a menu name; `on` (the switch of phases 1 and 2) is Ssr
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("on") {
            return Some(GlassLevel::Ssr);
        }
        Self::KEYS.iter().chain(Self::NAMES.iter()).position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i % 3])
    }
}

/// REMASTER which light shadows are drawn at night (11-dynamic-shadows phase 4): none, only
/// the headlights of cars, or the street lamps too [design choice].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LightShadows {
    Off,
    Headlights,
    All,
}

impl LightShadows {
    pub const ALL: [LightShadows; 3] = [LightShadows::Off, LightShadows::Headlights, LightShadows::All];
    pub const NAMES: [&'static str; 3] = ["Off", "Headlights", "All"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    /// a name (`head` for the CLI) or the setting's text
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("head") {
            return Some(LightShadows::Headlights);
        }
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
}

/// REMASTER quality of the light shadows (11-dynamic-shadows.md 11.9): the edge of the maps
/// and the width of the PCF filter [design choice]. Each atlas size is built on first use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShadowQuality {
    Low,
    Medium,
    High,
    Ultra,
}

impl ShadowQuality {
    pub const ALL: [ShadowQuality; 4] = [ShadowQuality::Low, ShadowQuality::Medium, ShadowQuality::High, ShadowQuality::Ultra];
    pub const NAMES: [&'static str; 4] = ["Low", "Medium", "High", "Ultra"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
    /// the old `RemasterLightShadowSize` setting: the nearest quality with a map of that edge
    pub fn from_size(n: u32) -> Self {
        if n <= 512 { ShadowQuality::Low } else if n <= 1024 { ShadowQuality::Medium } else { ShadowQuality::High }
    }
    /// index in `SPOT_SIZES` of this quality's atlas
    fn atlas(self) -> usize {
        [0, 1, 2, 2][self as usize]
    }
    /// PCF radius in texels (1: 3x3, 2: 5x5)
    fn pcf(self) -> u32 {
        if self == ShadowQuality::Ultra { 2 } else { 1 }
    }
}

/// REMASTER quality of the Dynamic sky's clouds (#439 phase 4, `cumulus.rs`) [design choice]: Medium marches with the
/// `cumulus` tunables as they are; Low halves the march, light and shadow steps; High takes 1.5 times the steps and
/// marches two slices of the cloud map a frame (a layer every 8 frames instead of 16). The map's size stays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CloudQuality {
    Low,
    Medium,
    High,
}

impl CloudQuality {
    pub const ALL: [CloudQuality; 3] = [CloudQuality::Low, CloudQuality::Medium, CloudQuality::High];
    pub const NAMES: [&'static str; 3] = ["Low", "Medium", "High"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
    /// the cloud march's steps (coarse, towards the sun, and the shadow map's) times this
    pub fn steps(self) -> f32 {
        [0.5, 1.0, 1.5][self as usize]
    }
    /// slices of the cloud map marched a frame
    pub fn slices(self) -> u32 {
        [1, 1, 2][self as usize]
    }
}

/// REMASTER tonemapper of the HDR view (post.wgsl). Neutral (Khronos PBR Neutral) leaves
/// colours below about 0.8 as they are, so the tracks keep their look; ACES and AgX are
/// filmic and change contrast and saturation [design choice].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tonemap {
    Neutral,
    Aces,
    Agx,
}

impl Tonemap {
    pub const ALL: [Tonemap; 3] = [Tonemap::Neutral, Tonemap::Aces, Tonemap::Agx];
    pub const NAMES: [&'static str; 3] = ["Neutral", "ACES", "AgX"];
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }
}

/// REMASTER render-stage anti-aliasing: what is done while the scene is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RenderAaKind {
    Off,
    /// multisampling, 2 / 4 / 8 samples
    Msaa,
    /// supersampling: the scene is drawn at 1.25-2x the resolution and filtered down
    /// (DSR is the same thing, so it has no entry of its own)
    Ssaa,
}

impl RenderAaKind {
    /// the kinds the options offer (grows as the methods are implemented)
    pub const AVAILABLE: [RenderAaKind; 3] = [RenderAaKind::Off, RenderAaKind::Msaa, RenderAaKind::Ssaa];
    pub const NAMES: [&'static str; 3] = ["Off", "MSAA", "SSAA"];
    pub fn name(self) -> &'static str {
        Self::NAMES[Self::AVAILABLE.iter().position(|&k| k == self).unwrap_or(0)]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::AVAILABLE[i])
    }
}

/// REMASTER the strength scale both AA groups share: four stops, 2x / 4x / 8x / 16x (Off is the
/// type dropdown's value and hides the slider). The strength stays a percent in the settings
/// file; a quarter of it is one stop, the slider writes `AA_STOP_STRENGTH` [design choice].
pub const AA_STOPS: [&str; 4] = ["2x", "4x", "8x", "16x"];
/// the strength a slider stop stores
pub const AA_STOP_STRENGTH: [u32; 4] = [12, 37, 62, 87];
/// the stop (0..=3) a strength percent falls in
pub fn aa_stop(strength: u32) -> usize {
    (strength.min(100) / 25).min(3) as usize
}
/// a strength from the settings file or the command line: a stop ("8x") or a percent ("62")
pub fn parse_aa_strength(s: &str) -> Option<u32> {
    match AA_STOPS.iter().position(|n| n.eq_ignore_ascii_case(s)) {
        Some(i) => Some(AA_STOP_STRENGTH[i]),
        None => s.parse::<u32>().ok().map(|p| p.min(100)),
    }
}

/// A render-stage method with its strength slider (a stop of `AA_STOPS`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RenderAa {
    pub kind: RenderAaKind,
    pub strength: u32,
}

impl RenderAa {
    /// the sample count the stop stands for: 2 / 4 / 8 / 16 (`Gpu::msaa_samples` clamps it to what
    /// the GPU supports); SSAA shades that many samples per pixel too, see `scale`
    pub fn stop_samples(self) -> u32 {
        2 << aa_stop(self.strength)
    }
    /// MSAA sample count (1 for the other kinds)
    pub fn samples(self) -> u32 {
        match self.kind {
            RenderAaKind::Msaa => self.stop_samples(),
            _ => 1,
        }
    }
    /// SSAA render scale per axis: the stop's sample count is the pixel count, so 2x is 1.41 per
    /// side, 4x is 2 (the usual 2x2 grid), 16x is 4 [design choice]; 1 for the other kinds. The
    /// scale is one of four so the target sizes stay put while the slider moves; the cost is
    /// `scale²` in pixels, see `SSAA_MAX_PIXELS`.
    pub fn scale(self) -> f32 {
        match self.kind {
            RenderAaKind::Ssaa => (self.stop_samples() as f32).sqrt(),
            _ => 1.0,
        }
    }
    /// the strength that gives `n` MSAA samples (a settings file from before the two-stage options)
    pub fn msaa(n: u32) -> Self {
        match n {
            0 | 1 => RenderAa { kind: RenderAaKind::Off, strength: AA_STOP_STRENGTH[2] },
            2 | 3 => RenderAa { kind: RenderAaKind::Msaa, strength: AA_STOP_STRENGTH[0] },
            4..=7 => RenderAa { kind: RenderAaKind::Msaa, strength: AA_STOP_STRENGTH[1] },
            8..=15 => RenderAa { kind: RenderAaKind::Msaa, strength: AA_STOP_STRENGTH[2] },
            _ => RenderAa { kind: RenderAaKind::Msaa, strength: AA_STOP_STRENGTH[3] },
        }
    }
    /// the strength slider's text
    pub fn strength_text(self) -> String {
        match self.kind {
            RenderAaKind::Off => "n/a".into(),
            _ => AA_STOPS[aa_stop(self.strength)].into(),
        }
    }
}

/// REMASTER post-processing anti-aliasing: what is done to the finished image.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PostAaKind {
    Off,
    Fxaa,
    Smaa,
    Taa,
}

impl PostAaKind {
    /// the kinds the options offer (grows as the methods are implemented)
    pub const AVAILABLE: [PostAaKind; 4] = [PostAaKind::Off, PostAaKind::Fxaa, PostAaKind::Smaa, PostAaKind::Taa];
    pub const NAMES: [&'static str; 4] = ["Off", "FXAA", "SMAA", "TAA"];
    pub fn name(self) -> &'static str {
        Self::NAMES[Self::AVAILABLE.iter().position(|&k| k == self).unwrap_or(0)]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::AVAILABLE[i])
    }
}

// REMASTER TAA: strength of the unsharp mask after the resolve [design choice].
motor_tune::tunable! {
    /// Remaster TAA: strength of the unsharp mask after the resolve.
    /// range: 0..1
    /// area: Graphics/Post
    TAA_SHARPEN: f32 = 0.2;
}
/// REMASTER TAA: the sub-pixel offsets of the eight-frame Halton (2, 3) sequence, in pixels
/// from the pixel centre (-0.5..0.5).
const TAA_JITTER: [[f32; 2]; 8] = [[0.0, -0.1667], [-0.25, 0.1667], [0.25, -0.3889], [-0.375, -0.0556], [0.125, 0.2778], [-0.125, -0.2778], [0.375, 0.0556], [-0.4375, 0.3889]];

/// A post-processing method with its strength slider (a stop of `AA_STOPS`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PostAa {
    pub kind: PostAaKind,
    pub strength: u32,
}

impl PostAa {
    /// a post method is on
    pub fn on(self) -> bool {
        self.kind != PostAaKind::Off
    }
    /// the strength's stop, 0..=3 (2x .. 16x)
    pub fn stop(self) -> usize {
        aa_stop(self.strength)
    }
    /// FXAA subpixel quality over the stop: 0.25 / 0.5 / 0.75 / 1.0; the edge thresholds stay at
    /// the quality preset [design choice]
    pub fn params(self) -> f32 {
        0.25 * (self.stop() + 1) as f32
    }
    /// SMAA preset over the stop: Low, Medium, High, Ultra
    /// (edge threshold, longest line searched in pixels, corner rounding cut); the reference
    /// presets' thresholds and search lengths (2 px per step) [design choice]. Corner rounding is
    /// on for High and Ultra like the reference (SMAA_CORNER_ROUNDING 25: a corner keeps 25 % of
    /// its blend, so the cut is 0.75)
    pub fn smaa_preset(self) -> (&'static str, [f32; 3]) {
        match self.stop() {
            0 => ("Low", [0.15, 8.0, 0.0]),
            1 => ("Medium", [0.10, 16.0, 0.0]),
            2 => ("High", [0.10, 32.0, 0.75]),
            _ => ("Ultra", [0.05, 64.0, 0.75]),
        }
    }
    /// TAA over the stop: the history's share of the blend, 0.85 to 0.95, and the sharpen that
    /// undoes the resolve's softening [design choice]
    pub fn taa_params(self) -> [f32; 2] {
        [0.85 + 0.10 * self.stop() as f32 / 3.0, TAA_SHARPEN.get()]
    }
    pub fn strength_text(self) -> String {
        match self.kind {
            PostAaKind::Off => "n/a".into(),
            _ => AA_STOPS[self.stop()].into(),
        }
    }
}

impl RemasterView {
    /// REMASTER ray tracing (#760): the effect switches as the renderer sees them (the master and the effect)
    pub fn traced_reflections(&self) -> bool {
        self.rt && self.rt_reflections
    }
    pub fn traced_sun_shadows(&self) -> bool {
        self.rt && self.rt_sun_shadows
    }
    pub fn traced_lamp_shadows(&self) -> bool {
        self.rt && self.rt_lamp_shadows
    }
    pub fn traced_fog_beams(&self) -> bool {
        self.rt && self.rt_fog_beams
    }
    pub fn traced_ao(&self) -> bool {
        self.rt && self.rt_ao
    }
    /// MSAA sample count of the full-screen views (1 = off). Drawn with the largest count the
    /// GPU supports (`msaa_samples`).
    pub fn msaa(&self) -> u32 {
        self.render_aa.samples()
    }
    /// SSAA render scale per axis (1 = off), clamped to the device by `Gpu::render_size`
    pub fn render_scale(&self) -> f32 {
        self.render_aa.scale()
    }
}

impl RemasterView {
    pub const MSAA_LEVELS: [u32; 5] = [1, 2, 4, 8, 16];
    pub const ANISOTROPY_LEVELS: [u16; 5] = [1, 2, 4, 8, 16];
    /// exposure option range and step, percent
    pub const EXPOSURE_RANGE: (u32, u32) = (50, 200);
    /// grass range option range, percent (10 % steps)
    pub const GRASS_RANGE: (u32, u32) = (50, 250);
    /// car detail distance option range, percent (10 % steps)
    pub const CAR_LOD_DISTANCE: (u32, u32) = (25, 400);
    /// REMASTER ray tracing (#760 phase 2): the traced shadows' softness, percent (10 % steps)
    pub const RT_SOFTNESS: (u32, u32) = (0, 200);
    /// REMASTER ray tracing (#760 phase 2): the reflection distance, m (50 m steps)
    pub const RT_REFL_DISTANCE: (u32, u32) = (100, 800);
    /// REMASTER ray tracing (#760 phase 2): the traced occlusion's reach, cm (10 cm steps)
    pub const RT_AO_REACH: (u32, u32) = (50, 300);
    /// fog strength option range, percent (10 % steps)
    pub const FOG_STRENGTH: (u32, u32) = (20, 200);
    /// the grade / vignette / grain part of the post pass is in use
    pub fn post(&self) -> bool {
        self.grade + self.vignette + self.grain > 0
    }
    /// the main view goes through the post pass (HDR tonemap or the grade)
    fn post_pass(&self) -> bool {
        self.hdr || self.post() || self.post_aa.on()
    }
    /// `env.w` of the shader globals: 1 per-pixel light, 2 per-pixel fog, 4 clear coat,
    /// 16 smooth halos, 64 smooth flares, 256 reflective signs, 1024 Enhanced fog, 4096 texture pack (8, 32, 128, 512, 2048,
    /// 8192, 16384, 32768 and 65536 are set per view: `LINEAR_FLAG`, `HALO_BLOOM_FLAG`, `SHADOW_FLAG`, `SPOT_FLAG`, `VOLFOG_FLAG`,
    /// `CASCADE_FLAG`, `TRON_FLAG`, `RT_REFL_FLAG`, `RT_SHADOW_FLAG`)
    fn shader_flags(&self) -> f32 {
        (self.pixel_light as u32 | (self.pixel_fog as u32) << 1 | (self.clear_coat as u32) << 2 | (self.smooth_halos as u32) << 4 | (self.smooth_flares as u32) << 6 | (self.retro_signs as u32) << 8 | (self.enhanced_fog() as u32) << 10 | (self.texture_pack as u32) << 12) as f32
    }
    /// the Enhanced fog curve is in use (it is per pixel; Volumetric keeps it for the particles after the volume)
    pub fn enhanced_fog(&self) -> bool {
        self.fog_style != FogStyle::Classic && self.pixel_fog
    }
    /// smooth halos in an HDR view with bloom: a small hot core, the glow comes from the bloom
    fn halo_bloom(&self) -> bool {
        self.smooth_halos && self.bloom > 0
    }
}

// The view-distance option's top in Classic (0x428cfc / 0x428e88 clamp at 150 %); Remaster
// goes up to `View::MAX_DISTANCE` [design choice].
motor_tune::tunable! {
    /// The view-distance option's top in Classic (0x428cfc clamps at 150 %).
    /// range: 0.2..4
    /// area: Graphics/View
    pub CLASSIC_MAX_DISTANCE: f32 = 1.5;
}

#[derive(Clone, Copy)]
pub struct View {
    pub brightness: f32,
    pub fog: bool,
    pub show_line: bool,
    pub shadows: bool,
    pub halos: bool,
    pub car_shading: CarShading,
    /// CLASSIC body mesh levels of the cars
    pub car_detail: CarDetail,
    /// view distance factor (the in-race GFX option, 30..150 %, Remaster to 200 %; read it
    /// through `distance()`)
    pub distance: f32,
    /// DEBUG: horizontal field of view in degrees at camera zoom 1 (`FOV_X` = the original 90)
    pub fov_x: f32,
    /// SkyImage: draw the BackgroundName band (off: the Top/BottomColour gradient only)
    pub sky_image: bool,
    /// MotionBlur: the sky is blended over the previous frame instead of replacing it
    pub motion_blur: bool,
    /// LensFlares: flare chains from the world halos near the screen centre
    pub lens_flares: bool,
    /// Smoke / Sparks: tyre smoke and wall sparks (spawned by `fx::Effects`)
    pub smoke: bool,
    pub sparks: bool,
    pub mode: RenderMode,
    pub remaster: RemasterView,
    /// DEBUG: motorview's render debug views (the game keeps the default: no change)
    pub debug: DebugView,
}

/// DEBUG: what a mesh pixel shows instead of its colour (shader.wgsl `debug_view`, `spot_n.y`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugShade {
    #[default]
    Off,
    /// shading normal in game axes (x red, y green, z blue)
    Normals,
    /// 8x8 checker per texture, tinted by u (red) and v (green)
    UvChecker,
    /// the texture alone: no vertex colour, light or fog
    Texture,
    /// the vertex colour and light alone: no texture or fog
    Lighting,
    /// distance from the eye, log scale (white near, black at 2 km)
    Depth,
    /// REMASTER: each lamp shadow layer's visibility as a colour (white = lit by all)
    LampShadow,
    /// REMASTER light split (#444): the baked world light's shares, red the directional light, green 0.35 x the ambient
    /// (rest), blue the lamps; grey where a corner has none (self-lit, or the track has no split)
    Shares,
    /// REMASTER light split: the directional share alone, per channel
    SunShare,
    /// REMASTER light split: the lamp share alone, per channel
    LampShare,
    /// REMASTER local lights (#444 phase 4): the world's smoothed normal (`Scene::world_normals`) in game axes; grey without
    LocalNormal,
    /// REMASTER local lights: the surface colour a dynamic light takes on the world (`world_tint`); grey without shares
    Tint,
    /// REMASTER street-lamp pools (#444 phase 4 stage C): the lamp share per channel as the world takes it, per pixel near
    /// the camera (`world_pools`) and the baked one beyond (compare `LampShare`); grey without shares
    Pools,
    /// REMASTER night versions (#444 phase 5): orange a texture painted lit (`scene::is_night_lit`, it glows at night), white a
    /// self-lit corner (no shares: keeps its light), grey the rest; dark grey without shares or smoothed normals
    Night,
    /// REMASTER world sun shadows (#444 phase 6): the cascade a pixel reads (red near, green, blue far) times the world's
    /// shade there (the world with its facing term); grey past the cascades or without them
    Cascades,
    /// REMASTER world sun shadows (#693): the covered gate (#665 `cascade_open`, cover boxes included), red where the world
    /// keeps its baked light without the sun's shade, green where it takes it; grey without the cascades
    Gate,
    /// REMASTER unshade (#691): what the world loses of the 1998 authored shade: the colour a pixel gains (per channel, at
    /// the weight it gets, before the texel); blue where the step opened the cover gate; grey without the cascades
    Lift,
    /// REMASTER unshade (#691 round 3): the world after the unshade step, its corner colour times the texel, without the
    /// gains and the sun's shade: what is still dark is 1998 shade left in the bake; lit objects grey
    Unshaded,
    /// REMASTER ray tracing (#625, rt.wgsl `rt_debug`): the eye's ray through the pixel against the traced scene: green
    /// where it hits at the drawn distance, red where something traced is in front, yellow where the drawn surface is
    /// not in the traced scene, blue on a miss; the flat stub colour without ray tracing (and in the mirror, viewports)
    RtMatch,
    /// REMASTER ray tracing: the traced hit distance, white at the eye to black at 2 km
    RtDist,
    /// REMASTER ray tracing: a colour per traced instance (world, fill, cars, scene objects), shaded by the hit normal
    RtInst,
}

impl DebugShade {
    pub const ALL: [DebugShade; 21] = [
        DebugShade::Off,
        DebugShade::Normals,
        DebugShade::UvChecker,
        DebugShade::Texture,
        DebugShade::Lighting,
        DebugShade::Depth,
        DebugShade::LampShadow,
        DebugShade::Shares,
        DebugShade::SunShare,
        DebugShade::LampShare,
        DebugShade::LocalNormal,
        DebugShade::Tint,
        DebugShade::Pools,
        DebugShade::Night,
        DebugShade::Cascades,
        DebugShade::Gate,
        DebugShade::Lift,
        DebugShade::Unshaded,
        DebugShade::RtMatch,
        DebugShade::RtDist,
        DebugShade::RtInst,
    ];
    pub fn name(self) -> &'static str {
        ["off", "normals", "uv", "texture", "lighting", "depth", "lampshadow", "shares", "sunshare", "lampshare", "smooth", "tint", "pools", "night", "cascades", "gate", "lift", "unshaded", "rt-match", "rt-dist", "rt-inst"][self as usize]
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == s)
    }
    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
    /// REMASTER ray tracing (#625): a view that traces (the main pass then draws its meshes with the RT pipelines)
    pub fn is_rt(self) -> bool {
        matches!(self, DebugShade::RtMatch | DebugShade::RtDist | DebugShade::RtInst)
    }
}

/// DEBUG: motorview's render options. The default draws exactly what the game draws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugView {
    pub shade: DebugShade,
    /// far plane at `UNLIMITED_FAR` (the fog keeps the track's distances)
    pub unlimited: bool,
    pub hide_sky: bool,
    pub hide_world: bool,
    /// REMASTER: the Ultra grass blades left out (the shells stay)
    pub hide_blades: bool,
    /// REMASTER: no sun shafts in the volumetric fog (the fog shadow map is not drawn)
    pub hide_shafts: bool,
    /// REMASTER rain (#201 phase 2): the wet road left out (the race still drives wet)
    pub hide_wet: bool,
    /// REMASTER rain (#201 phase 3): the rain streaks left out (the road's ripples are part of `hide_wet`)
    pub hide_rain: bool,
    /// the flashlight: a torch cone at the camera (Classic and Remaster; `Globals::flash`)
    pub flashlight: bool,
    /// DEBUG: the sky replaced by this solid colour (gamma-space 0..255; the env probe keeps the real sky)
    pub backdrop: Option<[u8; 3]>,
    /// DEBUG, CLASSIC (#448 previews): the sky band sized for a screen of this many lines instead of `SKY_REF_LINES`
    /// (the original: the screen's own height, so the band is the picture's 196 px). 0 = off.
    pub sky_lines: f32,
    /// DEBUG, CLASSIC (#448 previews): one sky image across the screen width at any aspect (the original, 0x443a68)
    pub sky_stretch: bool,
}

/// The main view's far distance in metres: the track's ViewDistance times the user's view-distance option (0x4589a1)
/// [1.0 assumed]. CLASSIC (0x40b564): the TV camera scales it within 60..300 m; REMASTER keeps a longer view-distance
/// option. Fog, halos and lights use it as is; the debug overlay's gizmo labels hide beyond it (overlay.rs `paint`).
pub fn far_distance(view_distance: f32, v: &View, cam: &Camera) -> f32 {
    let far = view_distance * v.distance();
    if cam.far_k == 1.0 {
        far
    } else {
        // `.max(lo)`: a typed FAR_MAX under FAR_MIN must not make clamp panic
        let lo = motor_sim::tvcam::FAR_MIN.get();
        (far * cam.far_k).clamp(lo, motor_sim::tvcam::FAR_MAX.get().max(far).max(lo))
    }
}

/// DEBUG: the far plane of `DebugView::unlimited` (metres). The depth precision at a distance
/// depends on the near plane, not on this.
pub const UNLIMITED_FAR: f32 = 100_000.0;

impl View {
    /// REMASTER: the view-distance option reaches 400 % (the fog moves out with it; the world
    /// fill, 12-world-fill, covers what lies past the original map)
    pub const MAX_DISTANCE: f32 = 4.0;
    /// the view distance factor in use: Classic caps it at 150 %
    pub fn distance(&self) -> f32 {
        match self.mode {
            RenderMode::Classic => self.distance.min(CLASSIC_MAX_DISTANCE.get()),
            RenderMode::Remaster => self.distance,
        }
    }
    /// motorview `--ortho-views` (#513, design choice): this view for an orthographic camera (`Camera::ortho`). The passes
    /// that read depth as a perspective lens (SSAO, depth of field, velocity blur, lens flares, volumetric fog and its
    /// shafts) are off, and so are the fog, shadows, halos, smoke, sparks, bloom, vignette and grain: a blueprint of the car alone.
    pub fn for_ortho(&self) -> View {
        let mut v = *self;
        (v.fog, v.shadows, v.halos, v.lens_flares, v.motion_blur, v.smoke, v.sparks, v.show_line) = (false, false, false, false, false, false, false, false);
        (v.remaster.ssao, v.remaster.bloom, v.remaster.vignette, v.remaster.grain) = (0, 0, 0, 0);
        v.debug.hide_shafts = true;
        v
    }
    /// REMASTER: Enhanced car paint is in use
    pub fn enhanced(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.enhanced_paint
    }
    /// REMASTER: cars cast real sun shadows (shadow map) in place of the projected ones
    pub fn car_shadows(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.car_shadows && self.shadows
    }
    /// REMASTER: MotionBlur is the velocity blur (`VelBlur`) instead of the frame blend
    pub fn velocity_blur(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.velocity_blur && self.motion_blur
    }
    /// #571 REMASTER: the scene pipelines the main view of a race draws with, as `(MSAA samples asked for, HDR target)`; `None` in
    /// Classic. `Gpu::draw` picks the HDR target when the post pass runs and `hdr` is on, and `hdr` puts the post pass on.
    pub fn main_pipes(&self) -> Option<(u32, bool)> {
        (self.mode == RenderMode::Remaster).then(|| (self.remaster.msaa(), self.remaster.hdr))
    }
    /// REMASTER: skid marks are the detailed ones (`Pass::Skid`)
    pub fn skids_detailed(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.skids_detailed
    }
    /// REMASTER volumetric fog (`VolFog`) wanted on the main view; it also needs the HDR target
    pub fn fog_volume(&self) -> bool {
        self.mode == RenderMode::Remaster && self.fog && self.remaster.fog_style == FogStyle::Volumetric
    }
    /// REMASTER ambient occlusion on the main view (`Ssao`)
    pub fn ssao(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.ssao > 0
    }
    /// REMASTER generated car models (`Scene::remaster_cars`) in place of the original meshes
    pub fn generated_cars(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.generated_cars
    }
    /// REMASTER: the world fill pieces are drawn
    pub fn world_fill(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.world_fill
    }
    /// REMASTER: the tree models replace the tree cards (`--trees on` only, #389)
    pub fn trees(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.tree_models
    }
    /// REMASTER: the procedural water surfaces replace the water textures (Detail > Water,
    /// `--water`; the bodies are in the world fill file, which is loaded either way)
    pub fn water(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.water
    }
    /// REMASTER: lit objects take their ambient from the probe volume (#83, Detail > Local light)
    pub fn local_light(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.local_light
    }
    /// REMASTER: glass curtain walls (#626, shader `glass_on`)
    pub fn glass(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.glass != GlassLevel::Off
    }
    /// REMASTER: the glass's screen-space reflections (#626 phase 3, glass_ssr.wgsl `fs_glass_ssr`)
    pub fn glass_ssr(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.glass == GlassLevel::Ssr
    }
    /// REMASTER: the water's screen-space reflections (water.wgsl `water_ssr`)
    pub fn water_ssr(&self) -> bool {
        self.water() && self.remaster.water_ssr
    }
    /// REMASTER: the grass shells (`Pass::Grass`), Off in Classic
    pub fn grass(&self) -> GrassLevel {
        match self.mode {
            RenderMode::Remaster => self.remaster.grass,
            RenderMode::Classic => GrassLevel::Off,
        }
    }
    /// REMASTER: the Ultra grass blades are placed and drawn (`Gpu::blade_pass`)
    pub fn grass_blades(&self) -> bool {
        self.grass().blades() && !self.debug.hide_blades
    }
    /// REMASTER: dynamic lights are in use
    pub fn dynamic_lights(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.dynamic_lights
    }
    /// REMASTER: the modern race HUD (drawn in a `Batch::sharp`)
    pub fn modern_hud(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.modern_hud
    }

    /// REMASTER front end (`RemasterView::modern_menu`)
    pub fn modern_menu(&self) -> bool {
        self.mode == RenderMode::Remaster && self.remaster.modern_menu
    }
}

// MotionBlur (driver +0x284, set from config +0x9dc at 0x458503): the frame is not cleared and
// the sky is drawn with constant alpha 0x80 over the old picture (Glide 0x48c8d3:
// grConstantColorValue(0x80000000), blend ONE_MINUS_SRC_ALPHA / SRC_ALPHA; D3D 0x482b94 skips
// the viewport clear and blends SRCALPHA / INVSRCALPHA). The world is drawn opaque on top, so
// the old frame shows through only where the sky is visible now.
motor_tune::tunable! {
    /// Classic motion blur: opacity the old frame is blended in with, where the sky shows.
    /// range: 0..1
    /// area: Graphics/Post
    MOTION_BLUR_ALPHA: f64 = 0.5;
}

/// Near plane of the views (the env probe has its own).
const NEAR: f32 = 0.2;
/// CLASSIC 0x43fc4a (#460): an object polygon with no corner nearer than this x far is drawn as a far silhouette (shader.wgsl
/// `D3D_FAR_TEST`)
const D3D_FAR_TEST: f32 = 0.7;
/// CLASSIC far silhouettes: how far a car's polygons can reach in front of its origin, metres (it skips the cars that
/// have none past `D3D_FAR_TEST`) [design choice: bodies are under 6 m long]
const FAR_CAR_REACH: f32 = 6.0;

// REMASTER velocity blur [design choice]: the blur length in frames of motion (1.5: stylised,
// three times a 180 degree film shutter, which was too subtle to notice; per frame, so the
// blur gets shorter at higher frame rates), the longest blur as a share of the target width, and the camera or car jump
// (metres, cos of the turn) that counts as a cut: no blur that frame.
motor_tune::tunable! {
    /// Remaster velocity blur length in frames of motion (per frame, so shorter at higher frame rates).
    /// range: 0..4
    /// unit: frames
    /// area: Graphics/Post
    VBLUR_SHUTTER: f32 = 1.5;
    /// Remaster velocity blur: the longest blur as a share of the target width.
    /// range: 0.005..0.5
    /// area: Graphics/Post
    VBLUR_MAX: f32 = 0.1;
    /// Remaster velocity blur: a camera or car jump of this many metres counts as a cut (no blur that frame). The Camera & drive page has its own value of this name.
    /// range: 1..200
    /// unit: m
    /// area: Graphics/Post
    pub(crate) CUT_DISTANCE: f32 = 15.0;
    /// Remaster velocity blur: a turn with a smaller cosine than this counts as a cut.
    /// range: -1..1
    /// area: Graphics/Post
    pub(crate) CUT_COS: f32 = 0.8;
}

/// The previous frame's scene for MotionBlur (the original reuses its back buffer).
struct History {
    tex: wgpu::Texture,
    bind: wgpu::BindGroup,
    /// holds a frame of the current scene
    valid: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Opaque,
    /// world, scene objects and cars: back faces culled (0x405b28), wound for a mirrored view
    /// when `true`
    Mesh(bool),
    /// CLASSIC far silhouettes of scene objects and cars (#460, `fs_far`): culled and wound as `Mesh`, CueColour blended
    /// SRCBLEND INVSRCALPHA / DESTBLEND SRCALPHA, z test and write on, no fog (0x442148..0x442183)
    Far(bool),
    /// CLASSIC Glenz's second pass (#549, `fs_glenz`): the env polygons again with the Phong map, culled and wound as
    /// `Mesh`, ONE / ONE, no fog, z test LessEqual, no z write (3.1 `0x45ad4a`; its ZBIAS 16 is left out: the same
    /// vertex shader gives the same depth)
    Glenz(bool),
    Sky,
    /// the sky in an env-probe face (by direction)
    SkyCube,
    /// REMASTER sky dome: the HDRI by direction (`fs_sky_dome`)
    SkyDome,
    /// REMASTER sky dome in an env-probe face (`fs_sky_cube_dome`)
    SkyCubeDome,
    /// REMASTER Dynamic sky (#439): the atmosphere's capture and the sun disc (`fs_sky_dynamic`)
    SkyDynamic,
    /// CHEAT the cloud-ceiling sky of lemmy / ace (#316) and ramlosa / h2o (#317) (`vs_hell_sky` / `fs_hell_sky`), 12 vertices
    HellSky,
    Shadow,
    /// REMASTER spoke blur disc (#77 phase 2, `procgen::rimblur`): `vs_remaster` / `fs_remaster` with `WHEEL_DISC`,
    /// alpha-blended like the shadows without their z bias, no z write, both faces
    WheelDisc,
    /// REMASTER detailed skid marks (`fs_skid`): blended like the shadows, tread-textured
    Skid,
    /// CLASSIC skid marks (`fs_skid_flat`, also Remaster "On"): flat quads that multiply the frame
    /// (0x442911: SRCBLEND ZERO, DESTBLEND SRCCOLOR, no fog, no z write, z bias)
    SkidFlat,
    Halo,
    /// REMASTER: lit, alpha-blended smoke and dust (09-remaster 9.16)
    Smoke,
    /// REMASTER: procedural additive spark streaks (09-remaster 9.16)
    Spark,
    /// CHEAT tribute to tron, REMASTER Neon grid (#320): the cars' light walls (`vs_skid` / `fs_light_wall`), additive,
    /// depth tested, not written, both faces
    LightWall,
    /// DEBUG: lines drawn over everything (no depth test or write; motorview gizmos)
    Xray,
    /// REMASTER procedural water surface: alpha-blended, depth tested, not written
    Water,
    /// REMASTER rain (#201 phase 2): the wet road (`vs_remaster` / wet.wgsl `fs_wet`, the water's module and group 3), over
    /// the paved world triangles with the skid marks' z bias, not written; adds its reflection and keeps `src_alpha` of
    /// the pixel under it, keeping the target's alpha
    Wet,
    /// REMASTER glass reflections (#626 phase 3, glass_ssr.wgsl `fs_glass_ssr`, the water's module and group 3): the glass
    /// triangles again with `vs_remaster`, culled as `Mesh(false)`, depth LessEqual, not written, no blending (the
    /// fragment writes the scene copy plus its reflection's change)
    GlassSsr,
    /// REMASTER see-through glass (#694 phase 2, glass_ssr.wgsl `fs_glass_see`, the water's module and group 3): the
    /// see-through triangles again with the world's vertex stage (`vs_remaster` / `vs_remaster_world`), culled and
    /// tested as `GlassSsr`; the fragment draws the pane texels the opaque pass left out over the scene copy
    GlassSee,
    /// REMASTER see-through glass (#694 phase 2, shader.wgsl `fs_glass_depth`): those texels' depth, no colour target
    GlassDepth,
    /// REMASTER grass shells (grass.wgsl): opaque, depth tested and written, both faces, alpha
    /// to coverage with MSAA
    Grass,
    /// REMASTER hologram edges / shell: additive, no depth (`Frame::hologram`)
    Holo,
    HoloFill,
    /// CLASSIC remote car (Ghost-mode recordings 0x439533 / 0x43fca4 [O, #253]; ours also the Time Attack ghost and
    /// casper): `vs_ghost` / `fs_ghost`, untextured, additive, depth tested, not written, back faces culled
    Ghost,
    /// DEBUG wire styles (`vs_flat` / `fs_flat`, wire.rs): edges, depth tested
    Wire,
    /// DEBUG wire styles: the fill under the edges, pushed back so the edges win the depth test
    WireFill,
    /// DEBUG wire styles: edges seen through the mesh (non-manifold edges)
    WireXray,
}

// Halo size: the object renderer sets record +0x38 = 0.5 and +0x2c = 0.6 (0x439134); the
// base half-size is size * screen width * 0.05 pixels (0x4354fc, 0x4d2e6d).
motor_tune::tunable! {
    /// Classic halo size of scene objects (the object renderer sets record +0x38 = 0.5, 0x439134).
    /// range: 0.05..4
    /// area: Graphics/Halos
    HALO_SIZE: f32 = 0.5;
}
// The object renderer's halo gain for scene objects (blinkers, cones) and the base of the
// Remaster brightness below (0x439134: +0x2c = 0.6).
motor_tune::tunable! {
    /// The object renderer's halo gain for scene objects (blinkers, cones; 0x439134) and the base of the Remaster brightness.
    /// range: 0..4
    /// area: Graphics/Halos
    HALO_GAIN: f32 = 0.6;
}
// REMASTER: extra halo brightness on top of HALO_GAIN for the world and scene objects (lamps,
// blinkers), matched by eye against the original's Goldbridge footage [design choice]. Classic
// uses the original's kinds below instead.
motor_tune::tunable! {
    /// Remaster: extra halo brightness on top of `HALO_GAIN` for the world and scene objects (lamps, blinkers).
    /// range: 0..8
    /// area: Graphics/Halos
    WORLD_HALO_BRIGHTNESS: f32 = 2.0;
}
// REMASTER: the same for car lights (head/tail lights) [design choice].
motor_tune::tunable! {
    /// Remaster: extra halo brightness for car lights (head and tail lights).
    /// range: 0..4
    /// area: Graphics/Halos
    CAR_HALO_BRIGHTNESS: f32 = 0.16;
}
// REMASTER (#651): a car lamp's halo and starburst shine into a cone round the lamp's beam axis,
// like the original's directional halos (Classic drops them from behind, 0x436763) [design choice]:
// seen from behind a headlight's burst stuck out past the body over the roof and rear wing.
motor_tune::tunable! {
    /// Remaster: cosine of the angle between a lamp's beam axis and the direction from the car's middle to the eye, down to which its halo keeps full strength (0 = side-on).
    /// range: -1..1
    /// area: Graphics/Halos
    LAMP_SIDE_COS: f32 = -0.3;
    /// Remaster: the same cosine where the lamp's halo has faded out (well behind the lamp; below this nothing is drawn).
    /// range: -1..1
    /// area: Graphics/Halos
    LAMP_BACK_COS: f32 = -0.7;
}
/// REMASTER (#651): halo strength of a lamp seen at `c` = beam axis · direction to the eye: 1 from
/// `LAMP_SIDE_COS` up (exactly, so front and side views stay byte-identical), smoothstep down to 0 at `LAMP_BACK_COS`.
fn lamp_cone(c: f32) -> f32 {
    let (side, back) = (LAMP_SIDE_COS.get(), LAMP_BACK_COS.get());
    if c >= side {
        return 1.0;
    }
    let t = ((c - back) / (side - back).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// REMASTER (Smooth flares off): lens-flare colour byte (100, 100, 100) of world and headlight
/// halos in the software halo drawer (mode 1: 0x43908c, 0x4396b1); the D3D flares are grey 80
/// (`CLASSIC_FLARE_GREY`).
const MODE1_GREY: f32 = 100.0 / 255.0;
// CLASSIC D3D kinds: the object renderer's mode-2 branch (renderer mode byte 0x4ebedc = 2 on a D3D
// device, 0x43a72c) sets these before `classic_halo_quads` (0x43cb94) draws them [O]. Their colour
// bytes only pick the palette class (`classic_halo_palette`).
// World halos (0x4390c0): the file colour, gain 0.35, size 1.0, flags |= 0x24, flare 0.65.
motor_tune::tunable! {
    /// Classic world halo gain (D3D, 0x4390c0).
    /// range: 0..4
    /// area: Graphics/Halos
    WORLD_HALO_GAIN: f32 = 0.35;
    /// Classic world halo size (D3D, 0x4390c0).
    /// range: 0.05..4
    /// area: Graphics/Halos
    WORLD_HALO_SIZE: f32 = 1.0;
    /// Classic world halo lens-flare intensity (0x439077).
    /// range: 0..4
    /// area: Graphics/Halos
    WORLD_FLARE: f32 = 0.65;
}
// Head lights (car halos of texture 0, 0x4396e9): colour (150, 150, 150), gain 0.7, size 0.6
// (0x439705), flags 0xe (drawn, directional, lens flare, the 0x8 curve), flare 0.5 (0x43970e),
// pointing along (+-sin(pi/16), 0, cos(pi/16)) in game coordinates, outwards by the side of the car (0x4393dd).
motor_tune::tunable! {
    /// Classic head light halo gain (D3D, 0x4396e9).
    /// range: 0..4
    /// area: Graphics/Halos
    HEAD_HALO_GAIN: f32 = 0.7;
    /// Classic head light halo size (D3D, 0x439705).
    /// range: 0.05..4
    /// area: Graphics/Halos
    HEAD_HALO_SIZE: f32 = 0.6;
    /// Classic head light lens-flare intensity (0x43970e).
    /// range: 0..4
    /// area: Graphics/Halos
    HEAD_FLARE: f32 = 0.5;
    /// Classic head lights point outwards by this angle from straight ahead (pi/16, 0x4393dd).
    /// range: 0..1.5
    /// unit: rad
    /// area: Graphics/Halos
    HEAD_HALO_TOE: f32 = std::f32::consts::PI / 16.0;
}
// Tail lights (texture 1): colour (255, 0, 10) (0x439837), braking (255, 0, 0) (0x4397ed); gain 0.5
// and size 0.3, x 1.5 and x 1.75 while braking (0x4d2fdd, 0x4d2fe5), flags 0x1a (drawn,
// directional, the 0x10 curve), pointing backwards.
motor_tune::tunable! {
    /// Classic tail light halo gain (0x439835).
    /// range: 0..4
    /// area: Graphics/Halos
    TAIL_HALO_GAIN: f32 = 0.5;
    /// Classic tail light halo size (0x439835).
    /// range: 0.05..4
    /// area: Graphics/Halos
    TAIL_HALO_SIZE: f32 = 0.3;
    /// Classic tail light gain factor while braking (0x4d2fdd).
    /// range: 0..4
    /// area: Graphics/Halos
    TAIL_BRAKE_GAIN: f32 = 1.5;
    /// Classic tail light size factor while braking (0x4d2fe5).
    /// range: 0..4
    /// area: Graphics/Halos
    TAIL_BRAKE_SIZE: f32 = 1.75;
}
// CLASSIC any other car halo (0x439887): the file colour, gain 1.0, size 0.5.
motor_tune::tunable! {
    /// Classic size of any other car halo (0x439887).
    /// range: 0.05..4
    /// area: Graphics/Halos
    OTHER_HALO_SIZE: f32 = 0.5;
}
// REMASTER: halo and lens-flare colour scale in the main view, the one brightness control of
// Remaster halos (the HDR core gains in shader.wgsl apply on top of it) [design choice]
motor_tune::tunable! {
    /// Remaster: halo and lens-flare colour scale in the main view, the one brightness control of Remaster halos.
    /// range: 0..4
    /// area: Graphics/Halos
    pub REMASTER_HALO_SCALE: f32 = 0.5;
}
// REMASTER: halo quad size with bloom (`View::halo_bloom`), in place of `HALO_SIZE`: the core
// is small and the bloom makes the wide glow [design choice]
motor_tune::tunable! {
    /// Remaster: halo quad size with bloom (the core is small and the bloom makes the wide glow).
    /// range: 0.05..4
    /// area: Graphics/Halos
    REMASTER_HALO_SIZE: f32 = 0.4;
}
// REMASTER: half-size of a smooth halo's starburst quad, relative to the halo quad's short
// half-axis (main view only: a lens effect, not in reflections or the mirror) [design choice]
motor_tune::tunable! {
    /// Remaster: half-size of a smooth halo's starburst quad, relative to the halo quad's short half-axis.
    /// range: 0..8
    /// area: Graphics/Halos
    HALO_BURST_SIZE: f32 = 2.5;
}
// REMASTER: the starburst turns by `HALO_SPIN` rad per unit of the halo's horizontal NDC, the
// same position that places its flare chain, so spikes and ghosts swing together as a lamp
// passes (about 20 degrees at the screen edge) [design choice, stateless]
motor_tune::tunable! {
    /// Remaster: the starburst turns by this many radians per unit of the halo's horizontal screen position.
    /// range: 0..3
    /// unit: rad
    /// area: Graphics/Halos
    HALO_SPIN: f32 = 0.65;
}
// REMASTER: the burst also turns as the lamp nears, by `HALO_SPIN` × `HALO_SPIN_NEAR` at the
// eye, falling to 0 at `HALO_SPIN_RANGE` metres, so it turns all along an approach even for
// lamps near the centre line [design choice]
motor_tune::tunable! {
    /// Remaster: the burst also turns as the lamp nears, by `HALO_SPIN` times this at the eye.
    /// range: 0..6
    /// area: Graphics/Halos
    HALO_SPIN_NEAR: f32 = 1.5;
    /// Remaster: the near-lamp turn of the burst falls to 0 at this distance.
    /// range: 5..400
    /// unit: m
    /// area: Graphics/Halos
    HALO_SPIN_RANGE: f32 = 80.0;
}
// REMASTER: how much of the pixel-sized base (the halo's minimum glow) a lamp strip's width
// takes, so its core stays a thin line [design choice]
motor_tune::tunable! {
    /// Remaster: how much of the pixel-sized base a lamp strip's width takes, so its core stays a thin line.
    /// range: 0..4
    /// area: Graphics/Halos
    STRIP_BASE: f32 = 0.5;
}
// REMASTER: the most (m) a lamp strip's glow reaches past its dots' edge, plus a pixel allowance
// that grows with distance, so it stays on the lens
motor_tune::tunable! {
    /// Remaster: the most a lamp strip's glow reaches past its dots' edge, plus a pixel allowance that grows with distance.
    /// range: 0..0.5
    /// unit: m
    /// area: Graphics/Halos
    STRIP_REACH: f32 = 0.02;
}
// REMASTER: how far (in strip half-widths) two strips of a bend overlap and cross-fade
motor_tune::tunable! {
    /// Remaster: how far (in strip half-widths) two strips of a bend overlap and cross-fade.
    /// range: 0..8
    /// area: Graphics/Halos
    STRIP_JOIN: f32 = 2.0;
}

/// The halo distance curve with u = 1 - z / far: (1-t)^3 x 2.5 + 0.2 by default, (1-t)^4 x 1.4 + 0.2
/// with flag 0x10, (1-t) + 0.75 with flag 0x20 (0x43681b, 0x43684f, 0x4357a8) [O].
fn halo_curve(flags: u32, u: f32) -> f32 {
    if flags & 0x20 != 0 {
        u + 0.75
    } else if flags & 0x10 != 0 {
        u * u * u * u * 1.4 + 0.2
    } else {
        u * u * u * 2.5 + 0.2
    }
}

/// The directional factor of a halo (0x436763): -dot(unit vector eye -> halo, direction rotated by
/// the object matrix), 1 for omnidirectional halos (`HaloInst::dir` ZERO). Zero or below = it
/// shines away from the eye and is not drawn.
fn halo_facing(h: &HaloInst, model: Mat4, mid: Vec3, eye: Vec3) -> f32 {
    if h.dir == Vec3::ZERO {
        return 1.0;
    }
    -(mid - eye).normalize_or_zero().dot(model.transform_vector3(h.dir).normalize_or_zero())
}

/// One halo as the Classic object renderer draws it: the record with its colour, flags and
/// direction set, the gain (+0x2c) and the size (+0x38) [O: the D3D branches 0x4390c0 world,
/// 0x4396e9 head, 0x439835 tail, 0x439887 other car]. The lens flare intensity (+0x3c) is
/// `WORLD_FLARE` / `HEAD_FLARE`.
struct ClassicHalo {
    halo: HaloInst,
    gain: f32,
    size: f32,
}

/// CLASSIC world halo (D3D 0x4390c0): the file colour, flags |= 0x24.
fn classic_world_halo(h: &HaloInst) -> ClassicHalo {
    ClassicHalo { halo: HaloInst { flags: h.flags | 0x24, ..*h }, gain: WORLD_HALO_GAIN.get(), size: WORLD_HALO_SIZE.get() }
}

/// CLASSIC car halo by texture index (0x4393dd..0x4398a0): 0 head light, 1 tail light (`brake`: the
/// brake lights are on), else the file's own. Directions are in view space (z negated).
fn classic_car_halo(h: &HaloInst, brake: bool) -> ClassicHalo {
    match h.texture {
        0 => {
            let side = if h.p0.x >= 0.0 { 1.0 } else { -1.0 };
            let dir = Vec3::new(side * HEAD_HALO_TOE.get().sin(), 0.0, -HEAD_HALO_TOE.get().cos());
            ClassicHalo { halo: HaloInst { rgb: [150.0 / 255.0; 3], flags: 0xe, dir, ..*h }, gain: HEAD_HALO_GAIN.get(), size: HEAD_HALO_SIZE.get() }
        }
        1 => {
            let (gain, size) = if brake { (TAIL_HALO_GAIN.get() * TAIL_BRAKE_GAIN.get(), TAIL_HALO_SIZE.get() * TAIL_BRAKE_SIZE.get()) } else { (TAIL_HALO_GAIN.get(), TAIL_HALO_SIZE.get()) };
            let blue = if brake { 0.0 } else { 10.0 / 255.0 };
            ClassicHalo { halo: HaloInst { rgb: [1.0, 0.0, blue], flags: 0x1a, dir: Vec3::Z, ..*h }, gain, size }
        }
        _ => ClassicHalo { halo: *h, gain: 1.0, size: OTHER_HALO_SIZE.get() },
    }
}

/// REMASTER (Smooth flares off) flare input of a halo: the mode-1 grey colour byte of the
/// software drawer's hex.iff flares (`flare_quads`).
fn mode1_flare_halo(k: ClassicHalo) -> HaloInst {
    HaloInst { rgb: [MODE1_GREY; 3], ..k.halo }
}

/// REMASTER rain lightning (#201 phase 7, `lightning.rs`) [design choice]: the bolt of a strike as ribbons of triangles for the
/// halo batch (colour alpha 5, `fs_halo_remaster`). A flat sheet stands at the strike's bearing `LIGHTNING_BOLT_R` of the view
/// distance away, from a little under the horizon up to `LIGHTNING_BOLT_TOP` degrees over it; the bolt's main channel and
/// branches are drawn on it. Every channel is one mitred ribbon, so the bends leave no gaps and the additive blend no beads.
/// A forced strike (`--lightning`) stands straight ahead of the camera.
fn bolt_quads(out: &mut Vec<Vertex>, fl: &crate::lightning::Flash, cam: &Camera, far: f32) {
    use crate::lightning::{Bolt, LIGHTNING_BOLT_GAIN, LIGHTNING_BOLT_R, LIGHTNING_BOLT_TOP, LIGHTNING_BOLT_WIDTH};
    let bolt = Bolt::new(fl.strike.seed);
    let az = if fl.strike.forced { cam.yaw } else { fl.strike.az };
    let r = (far * LIGHTNING_BOLT_R.get()).clamp(100.0, 6000.0);
    let (dir, across) = (Vec3::new(az.sin(), 0.0, -az.cos()), Vec3::new(az.cos(), 0.0, az.sin()));
    let y0 = cam.pos.y - 0.04 * r;
    let h = cam.pos.y + r * LIGHTNING_BOLT_TOP.get().to_radians().tan() - y0;
    let foot = Vec3::new(cam.pos.x, 0.0, cam.pos.z) + dir * r;
    let world = |p: [f32; 2]| foot + across * (p[0] * h) + Vec3::Y * (y0 + p[1] * h);
    let width = LIGHTNING_BOLT_WIDTH.get() * r / 1000.0;
    let tint = Vec3::new(0.85, 0.9, 1.0) * (LIGHTNING_BOLT_GAIN.get() * fl.bolt);
    for path in &bolt.paths {
        let pts: Vec<Vec3> = path.pts.iter().map(|&p| world(p)).collect();
        if pts.len() < 2 {
            continue;
        }
        // the quad reaches three core widths to each side, the profile (BOLT_CORE) is in the shader
        let hw = 3.0 * width * path.width;
        let col = tint * path.intensity;
        let color = [col.x, col.y, col.z, 5.0];
        // the in-sheet normal of every segment, and per point the mitre of its two (capped at twice the width)
        let seg: Vec<Vec3> = pts.windows(2).map(|w| dir.cross(w[1] - w[0]).normalize_or_zero()).collect();
        let side = |k: usize, sgn: f32| {
            let (a, b) = (seg[k.saturating_sub(1)], seg[k.min(seg.len() - 1)]);
            let m = (a + b).normalize_or(b);
            let scale = 1.0 / m.dot(b).max(0.5);
            let p = pts[k] + m * (hw * scale * sgn);
            Vertex { pos: p.into(), uv: [0.0, (sgn + 1.0) * 0.5], color, layer: 0.0, normal: [0.0; 3], env: 0.0 }
        };
        for k in 0..pts.len() - 1 {
            let (l0, r0, l1, r1) = (side(k, -1.0), side(k, 1.0), side(k + 1, -1.0), side(k + 1, 1.0));
            out.extend([l0, r0, r1, l0, r1, l1]);
        }
    }
}

/// Halo quads (0x4354fc), world/view space: centred on the segment midpoint, stretched
/// along the segment as seen from the camera (half-length 1.5 * L + base, half-width
/// 0.15 * L + base), faded with distance. APPROX: built as camera-facing world quads; the
/// original works in screen space and rotates the texture by 45 degrees. `glow` multiplies
/// the colour per channel (times a scene object's scale, 0x4354fc), `gain` is the record's gain
/// (+0x2c: Classic per kind, Remaster `HALO_GAIN`).
/// `size` is the record's size (CLASSIC: `HALO_SIZE`); the whole quad scales with it. The
/// vertex normal carries the texture's tint for fs_halo_remaster (fs_halo ignores it).
/// REMASTER: `burst` > 0 adds a square screen-aligned quad of half-size `burst` × the short
/// half-axis per halo, colour alpha 2: the lens starburst and ring of fs_halo_remaster, its
/// strength `burst_gain` × the halo's.
/// REMASTER `strips` = Some([gain, width scale]) draws a generated car's `HaloStrip::Strip`
/// halos as bars along their segment, flat-ended so that neighbours add up evenly (half-width
/// `STRIP_BASE` × the pixel base + the dot radius, × width scale; colour alpha 4,
/// `fs_halo_remaster`), × gain, and
/// the `Anchor` they came from as its burst only; None draws strips nowhere and anchors whole.
#[allow(clippy::too_many_arguments)]
fn halo_quads(out: &mut Vec<Vertex>, halos: &[HaloInst], model: Mat4, glow: Vec3, gain: f32, cam: &Camera, fov_x: f32, far: f32, fade_start: f32, fade_end: f32, size: f32, burst: f32, burst_gain: f32, spin: f32, strips: Option<[f32; 2]>) {
    let f = cam.forward();
    let (right, up) = (cam.right(), cam.right().cross(f));
    let tan_x = (fov_x / 2.0).tan();
    // world size of one pixel at depth z is 2 z tan(fov_x/2) / W; base = size * W * 0.05 px
    // CHEAT gulliver: a shrunk car's model matrix scales its halos' pixel base too (1.0 for every plain matrix)
    let model_scale = model.x_axis.truncate().length();
    let model_scale = if (model_scale - 1.0).abs() < 1e-3 { 1.0 } else { model_scale };
    let base_k = size * 0.05 * 2.0 * (fov_x / 2.0).tan() * model_scale;
    let k = size / HALO_SIZE.get();
    for h in halos {
        let (p0, p1) = (model.transform_point3(h.p0), model.transform_point3(h.p1));
        let mid = (p0 + p1) * 0.5;
        let z = (mid - cam.pos).dot(f);
        if z <= 0.3 || z >= far {
            continue;
        }
        let seg = p1 - p0;
        let seg_s = seg - f * seg.dot(f);
        let len = seg_s.length() * z / (mid - cam.pos).length().max(1e-3);
        let a = if len > 1e-4 { seg_s.normalize() } else { cam.right() };
        let b = f.cross(a).normalize_or(Vec3::Y);
        let base = base_k * z;
        // REMASTER a planted lamp's Halo size (#687) scales the glow; 1 everywhere else
        let (mut ha, mut hb) = ((1.5 * k * len + base) * h.size, (0.15 * k * len + base) * h.size);
        let (mut strip_gain, mut bar) = (1.0, None);
        match (h.strip, strips) {
            (HaloStrip::Strip { .. }, None) => continue,
            (HaloStrip::Strip { width: w, join: j }, Some([g, ws])) => {
                // the glow's pixel-sized base grows with distance and would spill over the
                // lens: capped at `STRIP_REACH` + 1.5 px (a 1280 px screen) beyond the dots
                let reach = STRIP_REACH.get() + 1.5 * 2.0 * tan_x * z / 1280.0;
                hb = ws * (w + (STRIP_BASE.get() * base).min(reach));
                ha = (0.5 * len).max(hb);
                (strip_gain, bar) = (g, Some(j));
            }
            _ => {}
        }
        // distance fade from the CueStart-derived start to the view distance, then the
        // default curve (1-u)^3 * 2.5 + 0.2 (flags 0x10 / 0x20 pick other curves)
        let fade = 1.0 - ((z - fade_start) / (fade_end - fade_start)).clamp(0.0, 1.0);
        let u = 1.0 - z / far;
        let curve = halo_curve(h.flags, u);
        // CLASSIC directional halos (0x436763): fade x -dot(eye->halo, direction), none behind
        let facing = halo_facing(h, model, mid, cam.pos);
        if facing <= 0.0 {
            continue;
        }
        let m = Vec3::from(h.rgb) * glow * (fade * curve * gain * strip_gain * facing);
        if m.max_element() <= 0.0 {
            continue;
        }
        // pull towards the camera so the glow isn't buried in the lamp geometry
        let c = mid - (mid - cam.pos).normalize() * (0.3 + h.pull);
        let color = [m.x, m.y, m.z, bar.map_or(1.0, |_| 4.0)];
        let v = |sa: f32, sb: f32, uv: [f32; 2]| Vertex { pos: (c + a * ha * sa + b * hb * sb).into(), uv, color, layer: h.layer, normal: h.tint, env: 0.0 };
        if let Some(join) = bar {
            // a strip meeting the next at a bend reaches `STRIP_JOIN` widths past it and fades
            // out over that stretch while the next fades in: the sum stays even (colour is
            // interpolated along the bar)
            let e = join.map(|j| if j { (STRIP_JOIN.get() * hb).min(0.5 * len) } else { 0.0 });
            let xs = [-ha - e[0], -ha + e[0], ha - e[1], ha + e[1]];
            let wt = [if join[0] { 0.0 } else { 1.0 }, 1.0, 1.0, if join[1] { 0.0 } else { 1.0 }];
            let vtx = |k: usize, sb: f32| Vertex { pos: (c + a * xs[k] + b * hb * sb).into(), uv: [0.0, (sb + 1.0) / 2.0], color: [m.x * wt[k], m.y * wt[k], m.z * wt[k], 4.0], layer: h.layer, normal: h.tint, env: 0.0 };
            for k in 0..3 {
                let (q0, q1, q2, q3) = (vtx(k, -1.0), vtx(k + 1, -1.0), vtx(k + 1, 1.0), vtx(k, 1.0));
                out.extend([q0, q1, q2, q0, q2, q3]);
            }
        } else if h.strip != HaloStrip::Anchor || strips.is_none() {
            let (q0, q1, q2, q3) = (v(-1.0, -1.0, [0.0, 0.0]), v(1.0, -1.0, [1.0, 0.0]), v(1.0, 1.0, [1.0, 1.0]), v(-1.0, 1.0, [0.0, 1.0]));
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
        if burst > 0.0 && bar.is_none() {
            let rb = burst * hb;
            let color = [m.x * burst_gain, m.y * burst_gain, m.z * burst_gain, 2.0];
            // REMASTER: turn the burst with the lamp's horizontal screen position
            let ndc_x = (mid - cam.pos).dot(right) / (z * tan_x) + cam.shift.x;
            let near = (1.0 - z / HALO_SPIN_RANGE.get()).clamp(0.0, 1.0);
            let (sn, cs) = (spin * (ndc_x.clamp(-1.5, 1.5) + HALO_SPIN_NEAR.get() * near)).sin_cos();
            let (bx, by) = (right * cs + up * sn, up * cs - right * sn);
            let v = |sa: f32, sb: f32, uv: [f32; 2]| Vertex { pos: (c + bx * rb * sa + by * rb * sb).into(), uv, color, layer: h.layer, normal: h.tint, env: 0.0 };
            let (q0, q1, q2, q3) = (v(-1.0, -1.0, [0.0, 0.0]), v(1.0, -1.0, [1.0, 0.0]), v(1.0, 1.0, [1.0, 1.0]), v(-1.0, 1.0, [0.0, 1.0]));
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// REMASTER lighthouse beams (#676, 09-remaster 9.49) [design choice]: `Scene::beacons` sweep `Beacon::beams` beams round at
// night. Each beam is a Gaussian shaft whose width grows along it, drawn as a closed hull (`beam_hull`) that beam.wgsl
// `fs_beam` marches through to the scene's depth (the soft pass); the lantern's halo flares when a beam points at the
// camera (`beacon_glow`). Nothing by day, in Classic or without the dynamic lights.
motor_tune::tunable! {
    /// Remaster lighthouse: seconds the lantern takes for one turn.
    /// range: 2..60
    /// unit: s
    /// area: Graphics/Lighthouse
    BEACON_PERIOD: f32 = 12.0;
}
motor_tune::tunable! {
    /// Remaster lighthouse: how far a beam reaches (it fades out over its last 40 %).
    /// range: 50..2000
    /// unit: m
    /// area: Graphics/Lighthouse
    BEACON_LENGTH: f32 = 600.0;
}
motor_tune::tunable! {
    /// Remaster lighthouse: the beam's width at the lantern (the Gaussian's radius, where it falls to 1/e).
    /// range: 0.05..5
    /// unit: m
    /// area: Graphics/Lighthouse
    BEACON_WIDTH: f32 = 0.6;
}
motor_tune::tunable! {
    /// Remaster lighthouse: how fast the beam widens, as a half angle.
    /// range: 0..10
    /// unit: deg
    /// area: Graphics/Lighthouse
    BEACON_SPREAD: f32 = 0.8;
}
motor_tune::tunable! {
    /// Remaster lighthouse: how far the beams point down from level.
    /// range: -10..10
    /// unit: deg
    /// area: Graphics/Lighthouse
    BEACON_TILT: f32 = 0.5;
}
motor_tune::tunable! {
    /// Remaster lighthouse: the shaft's brightness per metre of beam the view crosses.
    /// range: 0..2
    /// area: Graphics/Lighthouse
    BEACON_GAIN: f32 = 0.05;
}
motor_tune::tunable! {
    /// Remaster lighthouse: forward scattering of the haze (Henyey-Greenstein g): the shaft is brighter looking towards the
    /// lantern along it. 0 = the same from every side.
    /// range: 0..0.95
    /// area: Graphics/Lighthouse
    BEACON_FORWARD: f32 = 0.6;
}
motor_tune::tunable! {
    /// Remaster lighthouse: the lantern's glow between the flashes, times `WORLD_HALO_BRIGHTNESS`.
    /// range: 0..4
    /// area: Graphics/Lighthouse
    BEACON_LANTERN: f32 = 0.5;
}
motor_tune::tunable! {
    /// Remaster lighthouse: the lantern's flare when a beam points at the camera, times `WORLD_HALO_BRIGHTNESS`.
    /// range: 0..40
    /// area: Graphics/Lighthouse
    BEACON_FLASH: f32 = 8.0;
}
motor_tune::tunable! {
    /// Remaster lighthouse: how narrow the flare is (the power of the cosine between a beam and the way to the camera;
    /// 150 = half bright about 5.5 degrees off the beam).
    /// range: 4..2000
    /// area: Graphics/Lighthouse
    BEACON_FLASH_POW: f32 = 150.0;
}
/// The hull round a beam reaches this many widths out (beam.wgsl `BEAM_HULL`: exp(-9) of the centre is left outside).
const BEAM_HULL: f32 = 3.0;
/// Sides of a beam's hull (a prism round the analytic cone of beam.wgsl, which it must hold).
const BEAM_SIDES: usize = 12;

/// REMASTER (#676): one corner of a beam hull (beam.wgsl `BeamIn`); the beam's values repeat on every corner.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BeamVertex {
    pos: [f32; 3],
    origin: [f32; 3],
    axis: [f32; 3],
    rgb: [f32; 3],
    /// width at the origin (m), tan of the spread, length (m), forward scattering g
    shape: [f32; 4],
}
const BEAM_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3, 4 => Float32x4];

/// REMASTER (#676): the beams' directions of a beacon at `clock` (s; the pinned clock in shots), view space: evenly spread
/// round, turning clockwise seen from above, `BEACON_TILT` down.
fn beacon_axes(b: &crate::scene::Beacon, clock: f32) -> impl Iterator<Item = Vec3> {
    let turn = std::f32::consts::TAU * (clock / BEACON_PERIOD.get().max(0.1)).fract();
    let (st, ct) = BEACON_TILT.get().to_radians().sin_cos();
    let n = b.beams.max(1);
    (0..n).map(move |k| {
        let (s, c) = (turn + std::f32::consts::TAU * k as f32 / n as f32).sin_cos();
        // game (x right, y up, z forward) to view: z negated
        Vec3::new(s * ct, -st, -c * ct)
    })
}

/// REMASTER (#676): the lantern's halo gain at the camera `eye`: `BEACON_LANTERN` and the flare of the beam nearest the
/// way to the camera.
fn beacon_glow(b: &crate::scene::Beacon, clock: f32, eye: Vec3) -> f32 {
    let to_eye = (eye - b.pos).normalize_or_zero();
    let m = beacon_axes(b, clock).map(|a| a.dot(to_eye).max(0.0).powf(BEACON_FLASH_POW.get())).fold(0.0, f32::max);
    BEACON_LANTERN.get() + BEACON_FLASH.get() * m
}

/// REMASTER (#676): the hull of one beam from `origin` along `axis` (unit): a `BEAM_SIDES` prism frustum with both ends
/// closed, round the cone `BEAM_HULL` widths out (outside the circle: the sides' middles touch it). `rgb` = the light's
/// colour × gain.
fn beam_hull(out: &mut Vec<BeamVertex>, origin: Vec3, axis: Vec3, rgb: [f32; 3]) {
    let (w0, tan, len) = (BEACON_WIDTH.get().max(0.01), BEACON_SPREAD.get().to_radians().tan(), BEACON_LENGTH.get().max(1.0));
    let shape = [w0, tan, len, BEACON_FORWARD.get()];
    let (e1, e2) = axis.any_orthonormal_pair();
    let grow = BEAM_HULL / (std::f32::consts::PI / BEAM_SIDES as f32).cos();
    let ring = |a: f32| -> [Vec3; BEAM_SIDES] {
        let r = grow * (w0 + a * tan);
        std::array::from_fn(|k| {
            let (s, c) = (std::f32::consts::TAU * k as f32 / BEAM_SIDES as f32).sin_cos();
            origin + axis * a + (e1 * c + e2 * s) * r
        })
    };
    let (near, far) = (ring(0.0), ring(len));
    let v = |p: Vec3| BeamVertex { pos: p.into(), origin: origin.into(), axis: axis.into(), rgb, shape };
    for k in 0..BEAM_SIDES {
        let j = (k + 1) % BEAM_SIDES;
        out.extend([v(near[k]), v(far[k]), v(far[j]), v(near[k]), v(far[j]), v(near[j])]);
    }
    for k in 1..BEAM_SIDES - 1 {
        out.extend([v(near[0]), v(near[k]), v(near[k + 1]), v(far[0]), v(far[k + 1]), v(far[k])]);
    }
}

/// CLASSIC D3D halo palette (0x43cb94) [O]. The halo's colour bytes only pick a class, (r > 180) << 2 |
/// (g > 180) << 1 | (b > 180); the class picks a fixed colour × gain (table 0x4b015c..0x4b0258).
/// Non-world halos (jump table 0x43cb78, 0x43e494..0x43e6d9) draw one quad in this colour.
const CLASSIC_HALO_PALETTE: [([f32; 3], f32); 8] = [
    ([60.0, 60.0, 85.0], 3.2),    // 0: none over 180 (head lights), 0x43e6aa
    ([27.0, 68.0, 255.0], 2.15),  // 1: b
    ([60.0, 113.0, 184.0], 2.5),  // 2: g
    ([60.0, 113.0, 184.0], 2.5),  // 3: g b
    ([255.0, 13.0, 0.0], 1.84),   // 4: r (tail lights, red blinkers)
    ([150.0, 55.0, 0.0], 3.2),    // 5: r b
    ([111.0, 77.0, 25.0], 3.2),   // 6: r g
    ([60.0, 60.0, 60.0], 3.2),    // 7: white
];
/// CLASSIC world halos (flag 0x20, jump table 0x43cb58, 0x43ce74 and 0x43e1d8..0x43e3cc) [O]: a colour
/// pair, the first for the quad, the second for a quad of 0.3 × its size on top (the hot core).
/// Class 0 takes class 7's pair (0x43ce62).
const CLASSIC_WORLD_PALETTE: [[([f32; 3], f32); 2]; 8] = [
    [([60.0, 60.0, 60.0], 3.2), ([120.0, 120.0, 120.0], 2.65)],
    [([27.0, 68.0, 255.0], 2.15), ([112.0, 255.0, 10.0], 2.04)],
    [([60.0, 113.0, 184.0], 2.5), ([99.0, 255.0, 10.0], 3.0)],
    [([60.0, 113.0, 184.0], 2.5), ([99.0, 255.0, 10.0], 3.0)],
    [([255.0, 13.0, 0.0], 1.84), ([255.0, 96.0, 69.0], 3.19)],
    [([150.0, 55.0, 0.0], 3.2), ([255.0, 71.0, 18.0], 2.65)],
    [([111.0, 77.0, 25.0], 3.2), ([255.0, 125.0, 50.0], 4.0)],
    [([60.0, 60.0, 60.0], 3.2), ([120.0, 120.0, 120.0], 2.65)],
];

/// CLASSIC palette colours of a halo (0..1 per unit of m, not clamped): the quad's and, for a world
/// halo (flag 0x20), the core's.
fn classic_halo_palette(rgb: [f32; 3], flags: u32) -> (Vec3, Option<Vec3>) {
    let over = |c: f32| (c * 255.0).round() > 180.0;
    let class = (over(rgb[0]) as usize) << 2 | (over(rgb[1]) as usize) << 1 | over(rgb[2]) as usize;
    let col = |(c, g): ([f32; 3], f32)| Vec3::from(c) * (g / 255.0);
    if flags & 0x20 != 0 {
        let [a, b] = CLASSIC_WORLD_PALETTE[class];
        (col(a), Some(col(b)))
    } else {
        (col(CLASSIC_HALO_PALETTE[class]), None)
    }
}

/// The D3D halo distance curve with u = 1 - z / far (0x43cde6, 0x43e16a..0x43e1d3) [O], flags tested
/// in this order: 0x20 2.5u² + 0.2, 0x10 1.4u⁴ + 0.4, 0x8 2.5u³ + 0.35, else 2.5u³ + 0.2.
fn classic_halo_curve(flags: u32, u: f32) -> f32 {
    if flags & 0x20 != 0 {
        2.5 * u * u + 0.2
    } else if flags & 0x10 != 0 {
        1.4 * u * u * u * u + 0.4
    } else if flags & 0x8 != 0 {
        2.5 * u * u * u + 0.35
    } else {
        2.5 * u * u * u + 0.2
    }
}

/// CLASSIC D3D halo quad constants (0x43cb94) [O]: half-length 1.3·L + b, half-width 0.25·L + b
/// (0x4d35e5, 0x4d35ed), b = size × screen width × 0.05 (0x4d35dd), the world core 0.3 × the quad
/// (0x4d360d), and the UV radius 0.17675 of the 256² halo page around halofix's centre (0.25,
/// 0x4d3615 / 0x4d3619), = 0.7071 × halofix's half-size in its own UVs.
const CLASSIC_HALO_LEN: f32 = 1.3;
const CLASSIC_HALO_WIDTH: f32 = 0.25;
const CLASSIC_HALO_BASE: f32 = 0.05;
const CLASSIC_HALO_CORE: f32 = 0.3;
const CLASSIC_HALO_UV: f32 = std::f32::consts::FRAC_1_SQRT_2 * 0.5;

/// CLASSIC halo quads as the D3D game builds them in screen space (0x43cb94, the renderer's mode 2)
/// [O]. Per halo, with s0, s1 the projected endpoints (both inside near..far):
/// - the midpoint is (s0 + s1) / 2 and must lie within half a screen of the screen's edges
///   (0x43e033..0x43e089, the D3D path: 0x4ebf74 stays 0);
/// - m = fade × the directional factor × `classic_halo_curve` × `gain`; the colour is the palette
///   colour (`classic_halo_palette`) × m × `glow` (a scene object's channel scale, 0x43e50e), clamped
///   to 1 (0x42b780);
/// - b = `size` × W × 0.05, × (1 − 0.2t) without flag 0x8, × (1 − t)² with 0x8, × (1 − t) with 0x8|0x10,
///   t = z / far (0x43cf28..0x43cf69, 0x43e6de, 0x43e6f3); L = |(dx, dy) px, dz m| (0x42b5e4);
/// - the quad is centred on the midpoint, its long axis along s1 − s0 (θ), half-length 1.3·L + b,
///   half-width (0.25·L + b) × 0x4ec1a4, both × 1.3 for a world halo (flag 0x20, 0x43d034..0x43d065);
///   it is dropped when all four corners are off screen (0x43d1d0..0x43d21c);
/// - its UVs are halofix's centre ± 0.7071 × half its size, rotated by θ − φ, φ the angle of the
///   midpoint seen from the BOTTOM centre of the screen (0x43cfa8..0x43cfde, 0x43d357..0x43d40a);
/// - its depth is pulled towards the eye by 8 (world, flag 0x20), 2.2 (flag 0x8 or 0x10), else 3.5
///   (0x43d020, 0x43e710..0x43e751), down to the near plane (0x43d06c);
/// - a world halo adds a core quad of 0.3 × the half-axes in the palette's second colour (0x43d22b).
///
/// Every halo samples `layer` (halofix.iff, one texture for the whole halo list, 0x4427e4), or its
/// own texture when the file is missing.
/// [design choice] 0x4ec1a4 = (4/3) / (W/H) squeezes the width at widescreen because the original
/// stretches its 4:3 field over the window; our Classic is Vert+ with square pixels (#446), so it is
/// 1 here, the original's value at 4:3. `px` = pixels per tan unit (W / 2 tan_x), only for the
/// depth term of L.
///
/// `flares` = (sink, the halo's lens-flare intensity +0x3c): a drawn halo with flag 0x4 adds its
/// `ClassicFlare` (0x43d4d8: only after the corner cull; m without the gain and the glow).
#[allow(clippy::too_many_arguments)]
fn classic_halo_quads(out: &mut Vec<Vertex>, halos: &[HaloInst], model: Mat4, glow: Vec3, gain: f32, size: f32, cam: &Camera, tan: (f32, f32), px: f32, layer: Option<f32>, far: f32, fade_start: f32, fade_end: f32, mut flares: Option<(&mut Vec<ClassicFlare>, f32)>) {
    // the view matrix's own axes (`look_to_mat4(forward, up)`: the TV camera's roll included)
    let (f, up) = (cam.forward(), cam.up());
    let right = f.cross(up).normalize();
    let (tan_x, tan_y) = tan;
    // CHEAT gulliver: a shrunk car's model matrix scales its halos' pixel base too (1.0 for every plain matrix)
    let model_scale = model.x_axis.truncate().length();
    let model_scale = if (model_scale - 1.0).abs() < 1e-3 { 1.0 } else { model_scale };
    // b in tan units (screen x = tan_x at the right edge): size × W × 0.05 px
    let b0 = size * CLASSIC_HALO_BASE * 2.0 * tan_x * model_scale;
    // a point in tan units, y down, and its depth
    let screen = |p: Vec3| {
        let d = p - cam.pos;
        let z = d.dot(f);
        (glam::Vec2::new(d.dot(right) / z, -d.dot(up) / z), z)
    };
    // tan units -> NDC (y down), with the projection's shift
    let ndc = |s: glam::Vec2| glam::Vec2::new(s.x / tan_x + cam.shift.x, s.y / tan_y - cam.shift.y);
    for h in halos {
        let ((s0, z0), (s1, z1)) = (screen(model.transform_point3(h.p0)), screen(model.transform_point3(h.p1)));
        if z0 <= NEAR || z1 <= NEAR || z0 >= far || z1 >= far {
            continue;
        }
        let (s, z) = ((s0 + s1) * 0.5, (z0 + z1) * 0.5);
        let mid_ndc = ndc(s);
        if mid_ndc.x.abs() >= 2.0 || mid_ndc.y.abs() >= 2.0 {
            continue;
        }
        let fade = 1.0 - ((z - fade_start) / (fade_end - fade_start)).clamp(0.0, 1.0);
        let mid = cam.pos + (f + right * s.x - up * s.y) * z;
        let facing = halo_facing(h, model, mid, cam.pos);
        let t = z / far;
        let m_flare = fade * facing * classic_halo_curve(h.flags, 1.0 - t);
        let m = m_flare * gain;
        if m <= 0.0 {
            continue;
        }
        let b = b0
            * match (h.flags & 0x8 != 0, h.flags & 0x10 != 0) {
                (false, _) => 1.0 - 0.2 * t,
                (true, false) => (1.0 - t) * (1.0 - t),
                (true, true) => 1.0 - t,
            };
        let seg = s1 - s0;
        let len = (seg.length_squared() + ((z1 - z0) / px).powi(2)).sqrt();
        let theta = if seg.length_squared() > 0.0 { seg.y.atan2(seg.x) } else { 0.0 };
        let phi = ((mid_ndc.y - 1.0) * tan_y).atan2(mid_ndc.x * tan_x);
        // CLASSIC 0x43d020..0x43d065: a world halo (flag 0x20) scales both half-axes by 1.3 (0x4d35e5)
        // with its depth pull, before the corner cull and its core quad (#457)
        let k = if h.flags & 0x20 != 0 { CLASSIC_HALO_LEN } else { 1.0 };
        let (hl, hw) = ((CLASSIC_HALO_LEN * len + b) * k, (CLASSIC_HALO_WIDTH * len + b) * k);
        let (st, ct) = theta.sin_cos();
        let corner = |sa: f32, sb: f32, k: f32| s + glam::Vec2::new(ct, st) * (sa * hl * k) + glam::Vec2::new(-st, ct) * (sb * hw * k);
        let signs = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        if signs.iter().all(|&(sa, sb)| {
            let c = ndc(corner(sa, sb, 1.0));
            c.x.abs() >= 1.0 || c.y.abs() >= 1.0
        }) {
            continue;
        }
        if let Some((sink, intensity)) = flares.as_mut().filter(|_| h.flags & 0x4 != 0) {
            sink.push(ClassicFlare { ndc: glam::Vec2::new(mid_ndc.x, -mid_ndc.y), depth: z, m: m_flare * *intensity });
        }
        let (quad, core) = classic_halo_palette(h.rgb, h.flags);
        let pull = if h.flags & 0x20 != 0 {
            8.0
        } else if h.flags & 0x18 != 0 {
            2.2
        } else {
            3.5
        };
        let zc = (z - pull).max(NEAR + 0.05);
        let (sa_, ca) = (theta - phi).sin_cos();
        let layer = layer.unwrap_or(h.layer);
        for (col, k) in [(Some(quad), 1.0), (core, CLASSIC_HALO_CORE)] {
            let Some(col) = col else { continue };
            let c = (col * m * glow).min(Vec3::ONE);
            let color = [c.x, c.y, c.z, 1.0];
            let v = |(sa, sb): (f32, f32)| {
                let o = corner(sa, sb, k);
                let pos = cam.pos + (f + right * o.x - up * o.y) * zc;
                let uv = [0.5 + CLASSIC_HALO_UV * (sa * ca - sb * sa_), 0.5 + CLASSIC_HALO_UV * (sa * sa_ + sb * ca)];
                Vertex { pos: pos.into(), uv, color, layer, normal: h.tint, env: 0.0 }
            };
            let [q0, q1, q2, q3] = signs.map(v);
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
    }
}

/// Lens flares of the software halo drawer (mode 1, 0x435bd2..0x4368cf). The D3D chain
/// (`classic_flare_quads`, 0x43d641..0x43e00e) has the same 7 elements [O]. Every halo with flag 0x4 flares: the
/// world-halo pass (0x439077) sets flags |= 0x24, grey and intensity 0.65 on every world halo, and
/// the object renderer sets flags 0xe and intensity 0.5 on the car head lights (0x4396aa) [O]. The
/// flare colour is the halo's m (distance fade x curve x directional factor) x intensity x its
/// colour byte, and it shows while the halo's screen point is within r = half the screen width of
/// the centre, scaled by sin(pi/2 * (r - d) / r) [O]. The 7 elements are hex.iff quads on the line
/// from the centre through the light, at centre + k * (light - centre), half-size s * W / 512
/// px, colour = that x the element's factors [O: 0x435d95..0x436750, in draw order].
const FLARES: [(f32, f32, [f32; 3]); 7] = [
    (2.0, 5.0, [0.6, 0.2, 0.6]),
    (1.45, 8.0, [0.6, 0.6, 0.35]),
    (0.75, 9.0, [1.0, 0.75, 0.75]),
    (0.25, 14.0, [0.45, 0.45, 0.85]),
    (-0.5, 8.0, [0.85, 0.25, 0.25]),
    (-0.8, 8.0, [0.5, 0.5, 0.5]),
    (-2.0, 5.0, [0.15, 0.45, 0.15]),
];
// REMASTER: the grey flare colour of the first Remaster flares, (100, 100, 100) x 0.65, times a gain
// so the dim hex texture (peak 64/255) shows [design choice]. Classic flares use the halo's own
// colour and intensity (`FLARES`), without this gain.
motor_tune::tunable! {
    /// Remaster: grey of the first Remaster flares, (100/255) x 0.65.
    /// range: 0..1
    /// area: Graphics/Flares
    FLARE_RGB: f32 = 100.0 / 255.0 * 0.65;
    /// Remaster: gain on the first flares so the dim hex texture shows.
    /// range: 0..8
    /// area: Graphics/Flares
    FLARE_GAIN: f32 = 2.0;
}
// Flares are quads this far in front of the eye (near plane 0.2), so nothing hides them.
motor_tune::tunable! {
    /// Flares are quads this far in front of the eye (near plane 0.2), so nothing hides them.
    /// range: 0.21..2
    /// unit: m
    /// area: Graphics/Flares
    FLARE_DEPTH: f32 = 0.25;
}

/// REMASTER (Smooth flares off): the software drawer's hex.iff flare quads (mode 1, `FLARES`) for
/// halos `halos` drawn with `model`, `intensity` = the halo's +0x3c, and per light its `FlareLight`:
/// `flare_vis_pass` then scales the quads by how much of the light the drawn scene shows [design choice].
#[allow(clippy::too_many_arguments)]
fn flare_quads(out: &mut Vec<Vertex>, lights: &mut Vec<FlareLight>, halos: &[HaloInst], model: Mat4, intensity: f32, layer: f32, cam: &Camera, view_proj: Mat4, vp: [f32; 4], target: (f32, f32), fov: (f32, f32), far: f32, fade_start: f32) {
    let (f, right) = (cam.forward(), cam.right());
    let up = right.cross(f);
    let (tx, ty) = ((fov.0 / 2.0).tan(), (fov.1 / 2.0).tan());
    let w = vp[2];
    // one pixel at FLARE_DEPTH, world units
    let px = 2.0 * FLARE_DEPTH.get() * tx / w;
    for hl in halos {
        let p = model.transform_point3((hl.p0 + hl.p1) * 0.5);
        let Some((ndc, fs)) = flare_screen_with(1.0, p, cam, view_proj, (vp[2], vp[3]), far, fade_start) else { continue };
        // m of the halo (curve and directional factor, 0x435bd2) x the intensity
        let facing = halo_facing(hl, model, p, cam.pos);
        let m = fs * intensity * halo_curve(hl.flags, 1.0 - (p - cam.pos).dot(f) / far) * facing;
        if m <= 0.0 {
            continue;
        }
        let first = out.len();
        for &(k, s, rgb) in &FLARES {
            let (ex, ey) = (ndc.x * k, ndc.y * k);
            let centre = cam.pos + (f + right * ex * tx + up * ey * ty) * FLARE_DEPTH.get();
            let half = s * w / 512.0 * px;
            let t = hl.tint;
            // alpha 0: a flare, not a light (fs_halo); the colour byte is at most 255
            let color = [0, 1, 2].map(|c| (rgb[c] * t[c] * hl.rgb[c] * m).min(1.0));
            let color = [color[0], color[1], color[2], 0.0];
            let v = |a: f32, b: f32, uv: [f32; 2]| Vertex { pos: (centre + right * half * a + up * half * b).into(), uv, color, layer, normal: [0.0; 3], env: 0.0 };
            let (q0, q1, q2, q3) = (v(-1.0, -1.0, [0.0, 1.0]), v(1.0, -1.0, [1.0, 1.0]), v(1.0, 1.0, [1.0, 0.0]), v(-1.0, 1.0, [0.0, 0.0]));
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
        lights.push(FlareLight::new(ndc, (p - cam.pos).dot(f), first..out.len(), vp, target, tx));
    }
}

/// CLASSIC: a halo the D3D drawer flares from (0x43d4d8), collected by `classic_halo_quads`: its
/// midpoint in NDC (y up), view depth, and m = fade × directional factor × curve × the flare
/// intensity +0x3c (`WORLD_FLARE`, `HEAD_FLARE`), without the halo's gain.
pub struct ClassicFlare {
    ndc: glam::Vec2,
    depth: f32,
    m: f32,
}

/// CLASSIC D3D flare colour byte, grey (0x43d52a: 80; the halo's own colour is not used).
const CLASSIC_FLARE_GREY: f32 = 80.0 / 255.0;
/// CLASSIC D3D flare size unit, × W / 512 px (0x43d6f7: W × 1/512 (0x4d3625) × 1.7 (0x4d362d)).
const CLASSIC_FLARE_UNIT: f32 = 1.7;

/// CLASSIC lens flares as the D3D halo drawer builds them (0x43d4d8..0x43e00e, 0x43e803) [O]. Per
/// `ClassicFlare`, d = its distance from the screen centre in pixels: only d ≤ W/2 flares (0x43d67f),
/// s = sin(π/2 · (1 − d / (W/2))). The colour is min(80 × m, 255) (0x42b780) × s × the element's
/// channel factors, the 7 elements of `FLARES` at centre + k × (light − centre), half-size
/// `CLASSIC_FLARE_UNIT` × the element's size × W / 512 px (vertical × 0x4ec1a4, 1 here: Vert+, see
/// `classic_halo_quads`), each the whole hwhex.iff (`layer`, page UVs 0.5..0.75 × 0..0.25,
/// 0x43ab3a..0x43ab8d). The original draws them at rhw 0.99999 (0x3f7fff58), over everything;
/// ours keeps `flare_vis_pass`, which hides the flares of a hidden light [design choice, #449].
/// `tan` = tan of the half fields, `vp` the view (x, y, w, h px) in a `target`-sized image.
#[allow(clippy::too_many_arguments)]
fn classic_flare_quads(out: &mut Vec<Vertex>, lights: &mut Vec<FlareLight>, flares: &[ClassicFlare], layer: f32, cam: &Camera, tan: (f32, f32), vp: [f32; 4], target: (f32, f32)) {
    let (f, up) = (cam.forward(), cam.up());
    let right = f.cross(up).normalize();
    let (tan_x, tan_y) = tan;
    let (w, h) = (vp[2], vp[3]);
    let depth = FLARE_DEPTH.get();
    // one pixel at `depth`, world units
    let px = 2.0 * depth * tan_x / w;
    for fl in flares {
        let (dx, dy) = (fl.ndc.x * w * 0.5, fl.ndc.y * h * 0.5);
        let d = (dx * dx + dy * dy).sqrt();
        if d > w * 0.5 {
            continue;
        }
        let s = (std::f32::consts::FRAC_PI_2 * (1.0 - d / (w * 0.5))).sin();
        if s <= 0.0 {
            continue;
        }
        let grey = (CLASSIC_FLARE_GREY * fl.m).clamp(0.0, 1.0) * s;
        let first = out.len();
        for &(k, size, rgb) in &FLARES {
            // the element's NDC point, back to the view's own tan units (without the projection's shift)
            let e = fl.ndc * k - glam::Vec2::new(cam.shift.x, cam.shift.y);
            let centre = cam.pos + (f + right * e.x * tan_x + up * e.y * tan_y) * depth;
            let half = CLASSIC_FLARE_UNIT * size * w / 512.0 * px;
            // alpha 0: a flare, not a light (fs_halo)
            let color = [rgb[0] * grey, rgb[1] * grey, rgb[2] * grey, 0.0];
            let v = |a: f32, b: f32, uv: [f32; 2]| Vertex { pos: (centre + right * half * a + up * half * b).into(), uv, color, layer, normal: [0.0; 3], env: 0.0 };
            let (q0, q1, q2, q3) = (v(-1.0, 1.0, [0.0, 0.0]), v(1.0, 1.0, [1.0, 0.0]), v(1.0, -1.0, [1.0, 1.0]), v(-1.0, -1.0, [0.0, 1.0]));
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
        lights.push(FlareLight::new(fl.ndc, fl.depth, first..out.len(), vp, target, tan_x));
    }
}

/// A flaring light for `flare_vis_pass` (flarevis.wgsl `Light`): its point in the target (uv,
/// y down), view depth and tap half-size (uv x units), then its quads in the flare vertices.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FlareLight {
    p: [f32; 4],
    v: [u32; 4],
}

impl FlareLight {
    /// `ndc` in the view `vp` (x, y, w, h pixels) of a `target`-sized image; `tx` = tan(fov_x / 2).
    fn new(ndc: glam::Vec2, depth: f32, verts: std::ops::Range<usize>, vp: [f32; 4], target: (f32, f32), tx: f32) -> FlareLight {
        let x = (vp[0] + (ndc.x * 0.5 + 0.5) * vp[2]) / target.0;
        let y = (vp[1] + (0.5 - ndc.y * 0.5) * vp[3]) / target.1;
        // FLARE_TAP_SPREAD metres across, in pixels at this depth, within FLARE_TAP_PX_MIN..MAX
        let r = (FLARE_TAP_SPREAD.get() * vp[2] * 0.5 / (depth.max(0.01) * tx)).max(FLARE_TAP_PX_MIN.get()).min(FLARE_TAP_PX_MAX.get()) / target.0;
        FlareLight { p: [x, y, depth, r], v: [verts.start as u32, verts.len() as u32, 0, 0] }
    }
}

// Flare visibility (`flare_vis_pass`) [design choice]: the half-size of the square of depth
// taps round a light, metres at its depth within (min, max) pixels, and how far in front of
// the light (m) the drawn scene may be and still count as the light's own lamp housing.
motor_tune::tunable! {
    /// Flare visibility: half-size of the square of depth taps round a light, metres at its depth.
    /// range: 0..2
    /// unit: m
    /// area: Graphics/Flares
    FLARE_TAP_SPREAD: f32 = 0.3;
    /// Flare visibility: the smallest the tap square gets, in pixels.
    /// range: 0..32
    /// unit: px
    /// area: Graphics/Flares
    FLARE_TAP_PX_MIN: f32 = 2.0;
    /// Flare visibility: the largest the tap square gets, in pixels.
    /// range: 1..64
    /// unit: px
    /// area: Graphics/Flares
    FLARE_TAP_PX_MAX: f32 = 12.0;
    /// Flare visibility: how far in front of the light the drawn scene may be and still count as the light's own lamp housing.
    /// range: 0..8
    /// unit: m
    /// area: Graphics/Flares
    FLARE_CLEARANCE: f32 = 1.0;
}

/// Where a light's flare chain starts: its NDC point and strength `m` (the sin(pi/2 (r - d)
/// / r) screen-centre falloff times the distance fade), or None when it is behind the eye,
/// beyond `far`, off screen or farther than half the screen width from the centre [O, see
/// `FLARES`]. Shared by the Classic and Remaster flares.
pub fn flare_screen(p: Vec3, cam: &Camera, view_proj: Mat4, size: (f32, f32), far: f32, fade_start: f32) -> Option<(glam::Vec2, f32)> {
    flare_screen_with(FLARE_RGB.get() * FLARE_GAIN.get(), p, cam, view_proj, size, far, fade_start)
}

/// `flare_screen` with the strength `k` in place of the grey flare colour (Classic passes 1: its
/// colour is the halo's).
fn flare_screen_with(k: f32, p: Vec3, cam: &Camera, view_proj: Mat4, size: (f32, f32), far: f32, fade_start: f32) -> Option<(glam::Vec2, f32)> {
    let z = (p - cam.pos).dot(cam.forward());
    if z <= 0.3 || z >= far {
        return None;
    }
    let (w, h) = size;
    let r = w / 2.0;
    let c = view_proj * p.extend(1.0);
    let ndc = c.truncate().truncate() / c.w;
    let (sx, sy) = (ndc.x * w / 2.0, ndc.y * h / 2.0);
    let d = (sx * sx + sy * sy).sqrt();
    if d >= r || ndc.y.abs() > 1.0 {
        return None;
    }
    let fade = 1.0 - ((z - fade_start) / (far - fade_start)).clamp(0.0, 1.0);
    Some((ndc, k * fade * (std::f32::consts::FRAC_PI_2 * (r - d) / r).sin()))
}

/// REMASTER: a light that casts a computed lens flare; `strength` scales the chain.
struct FlareSource {
    p: Vec3,
    tint: [f32; 3],
    strength: f32,
}

/// REMASTER computed flare elements `(k, half-size, aspect, kind, rgb)` [design choice]: `k` as in
/// `FLARES` (position on the line through the screen centre), half-size in `W / 512` pixels,
/// `aspect` = quad height / width. The kinds are drawn by `fs_halo_remaster`: 0 soft disc,
/// 1 hexagonal aperture ghost, 2 ring, 3 veil, 4 anamorphic streak.
const FLARES_PROC: [(f32, f32, f32, f32, [f32; 3]); 9] = [
    (1.0, 30.0, 0.05, 4.0, [0.35, 0.5, 1.0]),
    (1.0, 40.0, 1.0, 3.0, [0.25, 0.25, 0.25]),
    (0.55, 10.0, 1.0, 1.0, [0.5, 0.9, 0.5]),
    (0.3, 18.0, 1.0, 2.0, [0.4, 0.6, 1.0]),
    (-0.35, 7.0, 1.0, 0.0, [1.0, 0.8, 0.4]),
    (-0.7, 13.0, 1.0, 1.0, [0.9, 0.4, 0.8]),
    (-1.1, 22.0, 1.0, 2.0, [0.9, 0.6, 0.3]),
    (1.6, 8.0, 1.0, 0.0, [0.4, 0.9, 0.9]),
    (2.3, 14.0, 1.0, 1.0, [0.6, 0.4, 0.9]),
];
// REMASTER computed flares: gain on the Classic strength, as the shapes peak at 1 where the
// hex.iff ghosts peak at 64/255 [design choice]
motor_tune::tunable! {
    /// Remaster computed flares: gain on the Classic strength.
    /// range: 0..4
    /// area: Graphics/Flares
    pub FLARE_PROC_GAIN: f32 = 0.3;
}
// car-light flares fade in between these distances (m)
motor_tune::tunable! {
    /// Car-light flares start to fade in at this distance.
    /// range: 0..100
    /// unit: m
    /// area: Graphics/Flares
    CAR_FLARE_NEAR_MIN: f32 = 6.0;
    /// Car-light flares are at full strength from this distance.
    /// range: 1..200
    /// unit: m
    /// area: Graphics/Flares
    CAR_FLARE_NEAR_MAX: f32 = 20.0;
}
/// REMASTER flare range, metres from the eye [design choice]: a light's flare fades in from
/// 0 at `.0` to full at `.1`, and out from full at `.2` to 0 at `.3` (lamps, blinkers, car lights)
pub const FLARE_RANGE: (f32, f32, f32, f32) = (16.25, 32.5, 75.0, 150.0);
/// the most flaring lights per frame (nearest first)
pub const MAX_FLARES: usize = 24;

/// REMASTER flare quads of computed shapes, at full strength, and per light its `FlareLight`
/// (see `flare_quads`). Alpha `-(kind + 1)` marks the quad for `fs_halo_remaster`; the tint
/// rides in the normal like the halos'.
#[allow(clippy::too_many_arguments)]
fn flare_quads_proc(out: &mut Vec<Vertex>, lights: &mut Vec<FlareLight>, srcs: &[FlareSource], cam: &Camera, view_proj: Mat4, vp: [f32; 4], target: (f32, f32), fov: (f32, f32), far: f32, fade_start: f32) {
    let (f, right) = (cam.forward(), cam.right());
    let up = right.cross(f);
    let (tx, ty) = ((fov.0 / 2.0).tan(), (fov.1 / 2.0).tan());
    let w = vp[2];
    let px = 2.0 * FLARE_DEPTH.get() * tx / w;
    let mut seen: Vec<(f32, &FlareSource, glam::Vec2, f32)> = srcs
        .iter()
        .filter_map(|s| flare_screen(s.p, cam, view_proj, (vp[2], vp[3]), far, fade_start).map(|(ndc, m)| ((s.p - cam.pos).dot(f), s, ndc, m * s.strength)))
        .filter(|a| a.3 > 0.001)
        .collect();
    seen.sort_by(|a, b| a.0.total_cmp(&b.0));
    seen.truncate(MAX_FLARES);
    for (z, s, ndc, m) in seen {
        let m = m * FLARE_PROC_GAIN.get();
        if m < 0.001 {
            continue;
        }
        let first = out.len();
        for &(k, sz, aspect, kind, rgb) in &FLARES_PROC {
            let (ex, ey) = (ndc.x * k, ndc.y * k);
            let centre = cam.pos + (f + right * ex * tx + up * ey * ty) * FLARE_DEPTH.get();
            let half = sz * w / 512.0 * px;
            let t = s.tint;
            let color = [rgb[0] * m, rgb[1] * m, rgb[2] * m, -(kind + 1.0)];
            let v = |a: f32, b: f32, uv: [f32; 2]| Vertex { pos: (centre + right * half * a + up * half * aspect * b).into(), uv, color, layer: 0.0, normal: t, env: 0.0 };
            let (q0, q1, q2, q3) = (v(-1.0, -1.0, [0.0, 1.0]), v(1.0, -1.0, [1.0, 1.0]), v(1.0, 1.0, [1.0, 0.0]), v(-1.0, 1.0, [0.0, 0.0]));
            out.extend([q0, q1, q2, q0, q2, q3]);
        }
        lights.push(FlareLight::new(ndc, z, first..out.len(), vp, target, tx));
    }
}

/// REMASTER dynamic lights: the scene-object halos (`PROP_LIGHT_RANGE`) as point lights, the
/// `MAX_LIGHTS` nearest `eye` that can reach the view, and the car lights as spots, the
/// `MAX_SPOTS` nearest. Fills `g.lights`,
/// `g.spots` and their counts.
/// REMASTER the spin angle generated calipers turn back by (shader.wgsl `unspin`): the car's
/// wheel spin for its wheel meshes, 0 for bodies.
fn wheel_spin(f: &Frame, mesh: usize) -> f32 {
    if mesh.is_multiple_of(CAR_MESHES) {
        return 0.0;
    }
    // meshes 1, 2 are the front wheels, 3, 4 the rear ones (a pair shares one angle, 0x40ca90)
    f.car_spin.get(mesh / CAR_MESHES).map_or(0.0, |s| s[(mesh % CAR_MESHES - 1) / 2])
}

/// `Globals::wheel_tex` of a mesh that swaps no layer.
const NO_WHEEL_TEX: [f32; 4] = [-1.0, 0.0, 0.0, 0.0];

/// CLASSIC (0x40ca90): the layer swap of car mesh `mesh`, a wheel at a spin-blur level over 0: its alloy for the
/// blurred alloy of that level (`Scene::wheel_blur`; the wheel objects `_OBJ1..3` differ only in that texture [O]).
/// The generated wheels of the cars without a rim file show the same alloy and swap it too (REMASTER, #77); the
/// rim files' spokes and a model file's wheels do not use it. Indexed like `wheel_spin`.
fn wheel_tex(f: &Frame, s: &GpuScene, mesh: usize) -> [f32; 4] {
    if mesh.is_multiple_of(CAR_MESHES) {
        return NO_WHEEL_TEX;
    }
    let (car, wheel) = (mesh / CAR_MESHES, mesh % CAR_MESHES - 1);
    let x = f.car_blur.get(car).map_or(0.0, |b| b[wheel / 2]);
    let level = crate::drive::blur_level(x) as usize;
    // REMASTER (#77 phase 2): z = the spoke blur disc's opacity (`wheel_disc_strength`), read by the disc pass only
    let disc = crate::drive::wheel_disc_strength(x);
    match s.wheel_blur.get(car).and_then(|w| w[wheel]) {
        Some(l) if level > 0 => [l[0], l[level.min(3)], disc, 0.0],
        _ => [-1.0, 0.0, disc, 0.0],
    }
}

/// CLASSIC (0x43957c..0x439665): the body level of each car mesh in `list` at the camera, with the screen
/// `width` in pixels; None for a wheel the level leaves out. Levels 0 and 1 carry the separate wheels,
/// the built-in wheels of OBJ2 (Low detail) leave none to draw (0x45aed2, 0x45f436). A wheel takes the
/// level of its body entry (the list can be reordered), or its own distance when the body is not in it.
/// `floor`: the lowest level any body takes (supercars / grem: 3, 0x4392b4; 0 = none).
fn car_levels(list: &[(usize, Mat4)], cam: &Camera, detail: CarDetail, width: f32, floor: usize) -> Vec<Option<usize>> {
    // an orthographic view (#513) shows every car at its own size: the near level
    let dist = |m: &Mat4| if cam.ortho > 0.0 { 0.0 } else { cam.pos.distance(m.w_axis.truncate()) };
    let level = |m: &Mat4| detail.body_level(dist(m), cam.zoom, width).max(floor);
    list.iter()
        .map(|(mesh, m)| {
            if mesh.is_multiple_of(CAR_MESHES) {
                return Some(level(m));
            }
            let body = list.iter().find(|e| e.0 == mesh / CAR_MESHES * CAR_MESHES).map_or_else(|| level(m), |e| level(&e.1));
            (body < 2).then_some(0)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn dynamic_lights(g: &mut Globals, s: &GpuScene, f: &Frame, eye: Vec3, far: f32, generated: bool, t: &CarLightTune, head: &SpotAlloc) {
    // (distance, position, range, rgb)
    let mut points: Vec<(f32, Vec3, f32, Vec3)> = Vec::new();
    for (i, &(mesh, m)) in f.props.iter().enumerate() {
        let Some(halos) = s.prop_halos.get(mesh).filter(|h| !h.is_empty()) else { continue };
        let glow = f.prop_glow.get(i).copied().unwrap_or(Vec3::ONE);
        for h in halos {
            let rgb = Vec3::from(h.rgb) * Vec3::from(h.tint) * glow * PROP_LIGHT_GAIN.get();
            let pos = m.transform_point3((h.p0 + h.p1) * 0.5);
            points.push((pos.distance(eye), pos, PROP_LIGHT_RANGE.get(), rgb));
        }
    }
    // (distance, position, range, rgb, kind, beam axis, up, shadow layer, owner)
    type Spot = (f32, Vec3, f32, Vec3, f32, Vec3, Vec3, f32, f32);
    let mut spots: Vec<Spot> = Vec::new();
    let night = s.night.amount;
    if night > 0.0 {
        for &(mesh, m) in f.cars.iter().take(MAX_CARS).chain(f.light_cars) {
            let Some(halos) = s.halos(mesh, generated).filter(|h| !h.is_empty()) else { continue };
            let brake = t.brake(f, mesh);
            // REMASTER headlight shadows: the atlas layer of this car's map (-1: none)
            let layer = if mesh.is_multiple_of(CAR_MESHES) { head.layer_of(mesh / CAR_MESHES).map_or(-1.0, |n| (LAMP_LAYERS + n) as f32) } else { -1.0 };
            // view space: forward is -z
            let (fwd, up) = (m.transform_vector3(Vec3::NEG_Z).normalize_or_zero(), m.transform_vector3(Vec3::Y).normalize_or_zero());
            for h in halos.iter().filter(|h| !matches!(h.strip, HaloStrip::Strip { .. })) {
                let mid = (h.p0 + h.p1) * 0.5;
                let pos = m.transform_point3(mid);
                let mut rgb = Vec3::from(h.rgb) * Vec3::from(h.tint) * night;
                // REMASTER time of day (#444 phase 8): a night darker than the track's own dims the cars' spots
                // (`NIGHT_HEAD_SPOT` at full excess), so a day track's forced night is not lit like a night track's
                if s.night.excess > 0.0 {
                    rgb *= 1.0 + (NIGHT_HEAD_SPOT.get().max(0.0) - 1.0) * s.night.excess.clamp(0.0, 1.0);
                }
                let light = if mid.z < 0.0 {
                    (HEADLIGHT_RANGE.get(), rgb * t.head.spot_gain(brake), 0.0, fwd)
                } else {
                    (TAIL_LIGHT_RANGE.get(), rgb * t.tail.spot_gain(brake), 1.0, -fwd)
                };
                let (range, rgb, kind, axis) = light;
                let layer = if kind < 0.5 { layer } else { -1.0 };
                // the beam's far half decides whether it reaches the view; (#625 phase 5) its owner, the car's grid slot + 1
                // (a traced shadow ray skips the light's own car)
                let owner = (mesh / CAR_MESHES + 1) as f32;
                spots.push(((pos + axis * range * 0.5).distance(eye) - range * 0.5, pos, range, rgb, kind, axis, up, layer, owner));
            }
        }
        // REMASTER scene-object headlamps: head spots like a car's, without a shadow map (APPROX)
        for (k, &(mesh, m)) in f.props.iter().enumerate() {
            let Some(pl) = s.prop_lamps.get(mesh).filter(|p| !p.lamps.is_empty()) else { continue };
            let (fwd, up) = (m.transform_vector3(pl.forward).normalize_or_zero(), m.transform_vector3(Vec3::Y).normalize_or_zero());
            for h in &pl.lamps {
                let pos = m.transform_point3((h.p0 + h.p1) * 0.5);
                let rgb = Vec3::from(h.rgb) * Vec3::from(h.tint) * night * t.head.spot_gain(0.0);
                // (owner: minus 1 + the object's index in `f.props`, its id in the traced scene)
                spots.push(((pos + fwd * HEADLIGHT_RANGE.get() * 0.5).distance(eye) - HEADLIGHT_RANGE.get() * 0.5, pos, HEADLIGHT_RANGE.get(), rgb, 0.0, fwd, up, -1.0, -((k + 1) as f32)));
            }
        }
    }
    points.retain(|p| p.3.max_element() > 0.01 && p.0 < far + p.2);
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (k, (_, pos, range, rgb)) in points.iter().take(MAX_LIGHTS).enumerate() {
        g.lights[2 * k] = pos.extend(*range).into();
        g.lights[2 * k + 1] = rgb.extend(0.0).into();
    }
    g.env[2] = points.len().min(MAX_LIGHTS) as f32;
    spots.retain(|p| p.0 < far);
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (k, (_, pos, range, rgb, kind, axis, up, layer, owner)) in spots.iter().take(MAX_SPOTS).enumerate() {
        g.spots[4 * k] = pos.extend(*range).into();
        g.spots[4 * k + 1] = rgb.extend(*kind).into();
        g.spots[4 * k + 2] = axis.extend(*owner).into();
        g.spots[4 * k + 3] = up.extend(*layer).into();
    }
    g.spot_n[0] = spots.len().min(MAX_SPOTS) as f32;
}

/// REMASTER street lamps (`LampLight`) as cone lights: the `MAX_LAMPS` nearest `eye` that can
/// reach the view, scaled by the track's darkness (`fill`: the world fill's lamps too, without the hidden ones, #687). Fills `g.lamps` and `g.lamp_n`.
fn street_lamps(g: &mut Globals, s: &GpuScene, fill: bool, eye: Vec3, far: f32, t: &LampLightTune, alloc: &SpotAlloc) {
    let (lamps, off) = (s.lamps(fill), s.lamp_off(fill));
    let night = s.night.amount;
    if night <= 0.0 {
        return;
    }
    let mut near: Vec<(f32, usize, &LampLight)> = lamps.iter().enumerate().filter(|(i, _)| !off.get(*i).copied().unwrap_or(false)).map(|(i, l)| (l.pos.distance(eye), i, l)).filter(|(d, _, l)| *d < far + l.range * t.range).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (k, (_, i, l)) in near.iter().take(MAX_LAMPS).enumerate() {
        g.lamps[2 * k] = l.pos.extend(l.range * t.range).into();
        // w: the lamp's shadow layer (-1: none), + `LAMP_WORLD_MARK` for a lamp that lights the world (#673, shader.wgsl `lamp_slot`)
        let layer = alloc.layer_of(*i).map_or(-1.0, |n| n as f32) + if l.world { LAMP_WORLD_MARK } else { 0.0 };
        g.lamps[2 * k + 1] = (Vec3::from(l.rgb) * t.gain * night).extend(layer).into();
        let (ci, co) = lamp_cone_cos(l, t);
        g.lamp_aim[k] = [l.dir.x, l.dir.z, ci, co];
    }
    // w: how much a lamp shadow darkens the baked world (no night factor: the lamps are night-only already; a night drawn
    // darker than the track's own fades it in, #444 phase 7)
    g.lamp_n = [near.len().min(MAX_LAMPS) as f32, t.inner.to_radians().cos(), t.outer.to_radians().cos(), t.shadow * lamp_shadow_fade(s.night)];
}

/// REMASTER street-lamp pools (#444 phase 4 stage C, 09-remaster 9.48): the pool lights for the view at `eye` (`t` the
/// animation clock, for `POOL_TEST_HZ`). The lights sorted by where their pool begins (distance − reach); the hand-over ends at
/// `POOL_DISTANCE`, or sooner where the 33rd light's pool begins, so inside it no light is ever missing, and only the lights
/// whose pool begins inside it are sent. Fills `g.pools`, `g.pool_n`, `g.pool_c`; nothing (the baked pools) when `WORLD_POOLS`
/// is off or the world has no shares.
fn world_pools(g: &mut Globals, s: &GpuScene, fill: bool, eye: Vec3, t: f32) {
    let (pools, form) = (&s.pools.0, s.pools.1);
    if pools.is_empty() || WORLD_POOLS.get() < 0.5 {
        return;
    }
    // REMASTER hide boxes (#687 phase 2): a hidden lamp's pool is left out before the nearest are taken, so the hand-over
    // reaches as far as without it
    let off: &[bool] = if fill { &s.hide.pool_off } else { &[] };
    let mut near: Vec<(f32, usize)> = pools.iter().enumerate().filter(|(i, _)| !off.get(*i).copied().unwrap_or(false)).map(|(i, l)| (l.pos.distance(eye) - l.range, i)).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let end = near.get(MAX_POOLS).map_or(POOL_DISTANCE.get(), |n| n.0.min(POOL_DISTANCE.get()));
    if end <= 0.0 {
        return;
    }
    let test = POOL_TEST_LAMP.get().round();
    let hz = POOL_TEST_HZ.get();
    let test_gain = if hz > 0.0 && (t * hz).fract() >= 0.5 { 1.0 } else { POOL_TEST_GAIN.get().max(0.0) };
    let mut n = 0;
    for &(_, i) in near.iter().take(MAX_POOLS).take_while(|p| p.0 < end) {
        let l = &pools[i];
        let gain = POOL_GAIN.get().max(0.0) * if test >= 0.0 && i == test as usize { test_gain } else { 1.0 };
        g.pools[2 * n] = l.pos.extend(l.range).into();
        g.pools[2 * n + 1] = (l.colour * gain).extend(l.intensity).into();
        n += 1;
    }
    g.pool_n = [n as f32, (end - POOL_FADE.get().max(1.0)).max(0.0), end, form as f32];
    g.pool_c = eye.extend(0.0).into();
}

/// One layer of the shadow atlas: the light it serves (a lamp index, or a car's grid slot for the
/// headlight layers) and its fade (0..1, 1 = full shadow).
#[derive(Clone, Copy)]
struct SpotLayer {
    key: usize,
    fade: f32,
    on: bool,
}

/// REMASTER light shadows: which light holds which atlas layer (one allocator for the lamps, one
/// for the headlights). Layers fade in and out over `SPOT_FADE` so a light that gains or loses
/// its map does not pop.
struct SpotAlloc {
    layers: Vec<Option<SpotLayer>>,
    /// a lamp has been served before: new layers fade in instead of starting full
    warm: bool,
    at: Option<std::time::Instant>,
    /// the pinned clock (`Gpu::pin_clock`) at the last step: headless renders fade by it, not by the wall clock
    pinned: Option<f32>,
}

impl Default for SpotAlloc {
    fn default() -> Self {
        Self::with_layers(LAMP_LAYERS)
    }
}

impl SpotAlloc {
    fn with_layers(n: usize) -> Self {
        SpotAlloc { layers: vec![None; n], warm: false, at: None, pinned: None }
    }

    fn layer_of(&self, key: usize) -> Option<usize> {
        self.layers.iter().position(|l| l.is_some_and(|l| l.key == key))
    }

    /// Advance by `dt` seconds towards the keys in `wanted` (best first).
    fn step(&mut self, wanted: &[usize], dt: f32) {
        for slot in self.layers.iter_mut() {
            if let Some(l) = slot {
                l.on = wanted.contains(&l.key);
                l.fade = (l.fade + if l.on { dt } else { -dt } / SPOT_FADE.get()).clamp(0.0, 1.0);
                if !l.on && l.fade <= 0.0 {
                    *slot = None;
                }
            }
        }
        for &key in wanted {
            if self.layer_of(key).is_none() {
                if let Some(slot) = self.layers.iter_mut().find(|l| l.is_none()) {
                    *slot = Some(SpotLayer { key, fade: if self.warm { 0.0 } else { 1.0 }, on: true });
                }
            }
        }
        self.warm |= !wanted.is_empty();
    }
}

/// The cosines of lamp `l`'s inner and outer cone half-angles (#687): a planted lamp's `spread` is the outer one and its inner
/// keeps the tune's share of it; the tune's own otherwise (and for a spread equal to the tune's outer, the very same bits).
fn lamp_cone_cos(l: &LampLight, t: &LampLightTune) -> (f32, f32) {
    match l.spread {
        Some(s) if s != t.outer => ((s * t.inner / t.outer.max(1e-3)).to_radians().cos(), s.to_radians().cos()),
        _ => (t.inner.to_radians().cos(), t.outer.to_radians().cos()),
    }
}

/// The lamps that deserve a shadow map this frame (at most `LAMP_LAYERS`, best first): night
/// lamps whose cone holds a car body, scored by brightness over distance to the camera, a lamp
/// that already has a layer in `held` scoring more (hysteresis).
fn spot_select(lamps: &[LampLight], off: &[bool], held: &SpotAlloc, cars: &[Vec3], cam: Vec3, t: &LampLightTune) -> Vec<usize> {
    let mut best: Vec<(f32, usize)> = Vec::new();
    for (i, l) in lamps.iter().enumerate().filter(|(i, _)| !off.get(*i).copied().unwrap_or(false)) {
        if !lamp_holds_car(l.pos, l.dir, t.shadow_range(l), cars, cam, t) {
            continue;
        }
        let luma = 0.3 * l.rgb[0] + 0.59 * l.rgb[1] + 0.11 * l.rgb[2];
        let hold = if held.layer_of(i).is_some() { 1.5 } else { 1.0 };
        best.push((luma * hold / l.pos.distance(cam).max(1.0), i));
    }
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    best.into_iter().take(LAMP_LAYERS).map(|(_, i)| i).collect()
}

/// REMASTER light shadows: does the shadow cone (`shadow_cone` around the axis `dir`, out to `range`) of a lamp at `pos`
/// hold a car centre that is within `distance` of the camera? (a lamp worth a shadow: `spot_select`, and with ray tracing
/// the cast mark, `lamp_cast_marks`)
fn lamp_holds_car(pos: Vec3, dir: Vec3, range: f32, cars: &[Vec3], cam: Vec3, t: &LampLightTune) -> bool {
    let outer = t.shadow_cone.to_radians().cos();
    cars.iter().any(|&c| {
        let d = c - pos;
        d.length() < range && d.dot(dir) > outer * d.length() && c.distance(cam) < t.distance
    })
}

/// REMASTER ray tracing (#625 phase 5): `LAMP_CAST_MARK` on the street lamps of `g` (filled by `street_lamps`) whose shadow
/// holds a car, and the shadows' reach and cone for the shader in `fade.zw` (the atlas uniform's per-layer values).
/// Planted lamp posts are left alone: their light is not in the bake, it carries its own shadow.
fn lamp_cast_marks(g: &mut Globals, cars: &[Vec3], cam: Vec3, t: &LampLightTune) {
    g.fade[2] = t.reach;
    g.fade[3] = t.shadow_cone.to_radians().cos();
    for k in 0..(g.lamp_n[0] as usize).min(MAX_LAMPS) {
        let [x, y, z, range] = g.lamps[2 * k];
        // (a slot is a layer -1..3, + 16 on a planted one: the shader's `lamp_world` test)
        if g.lamps[2 * k + 1][3] > 7.5 {
            continue;
        }
        let [ax, az, _, _] = g.lamp_aim[k];
        let dir = Vec3::new(ax, -(1.0 - ax * ax - az * az).max(0.0).sqrt(), az);
        if lamp_holds_car(Vec3::new(x, y, z), dir, range * t.reach, cars, cam, t) {
            g.lamps[2 * k + 1][3] += LAMP_CAST_MARK;
        }
    }
}

/// REMASTER headlight shadows: where a car's lights shine from. `key` is its grid slot
/// (car mesh index / `CAR_MESHES`).
#[derive(Clone, Copy, Debug)]
struct HeadSrc {
    key: usize,
    pos: Vec3,
    fwd: Vec3,
    up: Vec3,
}

/// The headlights of car body `mesh` seen as one source: the mean of its front halos, the beam
/// axis and up (forward is -z in `m`'s space). `None` for a mesh without front lights.
fn headlight_source(s: &GpuScene, mesh: usize, m: &Mat4, generated: bool) -> Option<HeadSrc> {
    if !mesh.is_multiple_of(CAR_MESHES) {
        return None;
    }
    let front: Vec<Vec3> = s.halos(mesh, generated)?.iter().filter(|h| !matches!(h.strip, HaloStrip::Strip { .. })).map(|h| (h.p0 + h.p1) * 0.5).filter(|p| p.z < 0.0).collect();
    if front.is_empty() {
        return None;
    }
    let mid = front.iter().sum::<Vec3>() / front.len() as f32;
    let (fwd, up) = (m.transform_vector3(Vec3::NEG_Z).normalize_or_zero(), m.transform_vector3(Vec3::Y).normalize_or_zero());
    Some(HeadSrc { key: mesh / CAR_MESHES, pos: m.transform_point3(mid), fwd, up })
}

/// The cars whose headlights deserve a shadow map this frame (at most `HEAD_LAYERS`, best first,
/// as slots): near the camera and with another car body (`bodies`: slot, centre) in the map's
/// frustum within `head_reach`. A car that already holds a layer in `held` scores more.
fn head_select(sources: &[HeadSrc], bodies: &[(usize, Vec3)], held: &SpotAlloc, cam: Vec3, t: &LampLightTune) -> Vec<usize> {
    let (tx, ty) = (t.head_fov_x.to_radians().tan(), t.head_fov_y.to_radians().tan());
    let mut best: Vec<(f32, usize)> = Vec::new();
    for s in sources {
        let dist = s.pos.distance(cam);
        if dist >= t.distance {
            continue;
        }
        let right = s.fwd.cross(s.up);
        // a body is a point here: widen the frustum by its half size (~2 m)
        let hit = bodies.iter().any(|&(k, c)| {
            let d = c - s.pos;
            let z = d.dot(s.fwd);
            k != s.key && z > 0.5 && z < t.head_reach && (d.dot(right) / z).abs() < tx + 2.0 / z && (d.dot(s.up) / z).abs() < ty + 2.0 / z
        });
        if hit {
            let hold = if held.layer_of(s.key).is_some() { 1.5 } else { 1.0 };
            best.push((hold / dist.max(1.0), s.key));
        }
    }
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    best.into_iter().take(HEAD_LAYERS).map(|(_, k)| k).collect()
}

/// World -> clip space of a shadow map from `view`: a perspective with the given half angles
/// (as tan), depth 0..1 over near 0.3 m to `range`.
#[allow(dead_code)]
fn perspective_shadow(view: Mat4, tan_x: f32, tan_y: f32, range: f32) -> Mat4 {
    perspective_bounds(view, [-tan_x, tan_x, -tan_y, tan_y], range)
}

/// Like `perspective_shadow` for an off-centre window: `[left, right, bottom, top]` as tan.
fn perspective_bounds(view: Mat4, b: [f32; 4], range: f32) -> Mat4 {
    let [l, r, bo, t] = b;
    let (near, far) = (0.3, range.max(1.0));
    let proj = Mat4::from_cols(
        glam::Vec4::new(2.0 / (r - l), 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 2.0 / (t - bo), 0.0, 0.0),
        glam::Vec4::new((r + l) / (r - l), (t + bo) / (t - bo), far / (near - far), -1.0),
        glam::Vec4::new(0.0, 0.0, near * far / (near - far), 0.0),
    );
    proj * view
}

/// A lamp's shadow view: along its cone's axis `dir` (straight down for the original's lamps, a planted lamp's Tilt, #687; never
/// level, so +z is never along it), and the widest window it may use (the shadow cone plus a margin) as `[left, right, bottom,
/// top]` tan.
fn lamp_shadow_view(pos: Vec3, dir: Vec3, outer_deg: f32) -> (Mat4, [f32; 4]) {
    let view = glam::camera::rh::view::look_to_mat4(pos, dir, Vec3::Z);
    let t = (outer_deg + 4.0).min(84.0).to_radians().tan();
    (view, [-t, t, -t, t])
}

/// A car's headlight shadow view: along the beam, `head_fov_x` by `head_fov_y`, and its window.
fn head_shadow_view(s: &HeadSrc, t: &LampLightTune) -> (Mat4, [f32; 4]) {
    let view = glam::camera::rh::view::look_to_mat4(s.pos, s.fwd, s.up);
    let (tx, ty) = (t.head_fov_x.to_radians().tan(), t.head_fov_y.to_radians().tan());
    (view, [-tx, tx, -ty, ty])
}

/// REMASTER: the window of a light's shadow map fitted to the cars that cast into it. Only
/// directions with a car in them can hold a shadow (a shadow lies on its caster's ray from the
/// light), so the map covers just those, plus the PCF margin: 10x the texels per metre of the
/// full cone. Each car is a sphere of `CASTER_RADIUS`. The window's size steps in 2^(1/8) and its
/// centre snaps to texels, so a parked car's shadow does not shimmer. Falls back to `max` (the
/// whole cone) when a car is almost at the light or none is left in the cone.
fn fit_window(view: Mat4, max: [f32; 4], casters: &[Vec3], size: u32, pcf: u32) -> [f32; 4] {
    let mut w = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
    for &c in casters {
        let v = view.transform_point3(c);
        let d = -v.z;
        if d - CASTER_RADIUS.get() < 0.5 {
            return max;
        }
        for (a, (lo, hi)) in [(v.x, (0, 1)), (v.y, (2, 3))] {
            let (near, far) = (d - CASTER_RADIUS.get(), d + CASTER_RADIUS.get());
            w[lo] = w[lo].min(((a - CASTER_RADIUS.get()) / near).min((a - CASTER_RADIUS.get()) / far));
            w[hi] = w[hi].max(((a + CASTER_RADIUS.get()) / near).max((a + CASTER_RADIUS.get()) / far));
        }
    }
    let mut out = [0.0; 4];
    for (lo, hi) in [(0, 1), (2, 3)] {
        let half = (w[hi] - w[lo]) * 0.5 * (1.0 + 2.0 * (pcf + 2) as f32 / size as f32);
        let half = 2f32.powf((half.max(0.03).log2() * 8.0).ceil() / 8.0);
        let step = 2.0 * half / size as f32;
        let mid = ((w[lo] + w[hi]) * 0.5 / step).round() * step;
        out[lo] = (mid - half).max(max[lo]);
        out[hi] = (mid + half).min(max[hi]);
        if out[hi] - out[lo] < 0.01 {
            return max;
        }
    }
    out
}

/// A light's shadow matrix and tan per texel for the casters inside its range.
fn fit_shadow(view: Mat4, max: [f32; 4], casters: &[Vec3], range: f32, size: u32, pcf: u32) -> (Mat4, f32) {
    let b = if casters.is_empty() { max } else { fit_window(view, max, casters, size, pcf) };
    (perspective_bounds(view, b, range), ((b[1] - b[0]).max(b[3] - b[2])) / size as f32)
}

/// Camera-facing quads for particles: (colour-keyed, additive, REMASTER lit smoke back to
/// front, REMASTER spark streaks). Without `remaster` the lit smoke is drawn like the
/// original's (a particle can outlive a switch back to Classic) and sparks like its frames.
/// The particle quads as (additive, REMASTER smoke, REMASTER sparks). `tan_x` = tan(fov_x / 2).
fn sprite_quads(sprites: &[Sprite], cam: &Camera, remaster: bool, tan_x: f32) -> (Vec<Vertex>, Vec<Vertex>, Vec<Vertex>) {
    let right = cam.right();
    let up = right.cross(cam.forward());
    let (mut add, mut smoke, mut sparks) = (Vec::new(), Vec::new(), Vec::new());
    // (REMASTER rain: the spray drops are streaks of their own, `drop_quads`)
    let mut order: Vec<&Sprite> = sprites.iter().filter(|s| s.drop.is_none()).collect();
    order.sort_by(|a, b| b.pos.distance_squared(cam.pos).total_cmp(&a.pos.distance_squared(cam.pos)));
    for s in order {
        if let Some(jet) = s.jet {
            // REMASTER (#757 phase 3) a VTOL jet (none in Classic): with the sparks, normal = (kind + thrust / 2: kind 1
            // plume, 2 glow; flicker phase; the plume's length in m); shader.wgsl / vblur.wgsl `jet_shape`
            if remaster {
                sparks.extend(jet_quad(s, &jet, cam));
            }
            continue;
        }
        let (u0, u1) = if s.mirror { (1.0, 0.0) } else { (0.0, 1.0) };
        // axes of the quad: the camera's, turned by `rot`; a streak lies along its velocity
        // projected on the screen
        let (ax, ay) = match s.streak.filter(|_| remaster) {
            Some(vel) => {
                let flat = vel - cam.forward() * vel.dot(cam.forward());
                let a = flat.try_normalize().unwrap_or(right);
                (a, cam.forward().cross(a))
            }
            None if s.rot != 0.0 && remaster => {
                let (sn, cs) = s.rot.sin_cos();
                (right * cs + up * sn, up * cs - right * sn)
            }
            None => (right, up),
        };
        let lit = s.lit && remaster;
        // (REMASTER rain: y marks the wheels' spray, soft.wgsl lights it with the lamps and car lights)
        let normal = if lit { [s.ground, if s.spray { 1.0 } else { 0.0 }, 0.0] } else { [0.0; 3] };
        // CLASSIC particles (0x43b398): the half size is capped at half the screen's half width, a
        // spark's quad runs from the point to one side, and every vertex moves `pull` metres nearer
        // along its eye ray (screen position kept, so the puff doesn't sink into the road)
        let fwd = cam.forward();
        let mut half = s.half;
        if s.pull > 0.0 {
            let cap = 0.5 * (s.pos - cam.pos).dot(fwd).max(NEAR) * tan_x;
            half = half.map(|h| h.min(cap));
        }
        let pull = |p: Vec3| {
            let z = (p - cam.pos).dot(fwd);
            if s.pull > 0.0 && z > NEAR {
                cam.pos + (p - cam.pos) * ((z - s.pull).max(NEAR) / z)
            } else {
                p
            }
        };
        let centre = s.pos + ax * half[0] * s.side;
        let v = |a: f32, b: f32, uv: [f32; 2]| Vertex { pos: pull(centre + ax * half[0] * a + ay * half[1] * b).into(), uv, color: s.color, layer: s.layer, normal, env: 0.0 };
        let (q0, q1, q2, q3) = (v(-1.0, -1.0, [u0, 1.0]), v(1.0, -1.0, [u1, 1.0]), v(1.0, 1.0, [u1, 0.0]), v(-1.0, 1.0, [u0, 0.0]));
        let spark = s.streak.is_some() && remaster;
        let dst = if lit { &mut smoke } else if spark { &mut sparks } else { &mut add };
        dst.extend([q0, q1, q2, q0, q2, q3]);
    }
    (add, smoke, sparks)
}

/// REMASTER (#757 phase 3) a VTOL jet sprite's two triangles. A plume runs from the nozzle (`pos`, uv.x 0) along its
/// axis (uv.x 1 at the tail), `half[1]` either side across the axis and the eye ray, so it faces the camera around its
/// axis; a glow is a camera-facing square `JET_GLOW` times the plume's half width. uv.y 0..1 across.
fn jet_quad(s: &Sprite, jet: &crate::fx::JetSprite, cam: &Camera) -> [Vertex; 6] {
    let (kind, len, a, b, centre) = match jet.axis {
        Some(axis) => {
            let mid = s.pos + axis * 0.5;
            let side = axis.cross(mid - cam.pos).try_normalize().unwrap_or(cam.right()) * s.half[1];
            (1.0, axis.length(), axis * 0.5, side, mid)
        }
        None => {
            let r = s.half[1] * JET_GLOW;
            (2.0, 0.0, cam.right() * r, cam.right().cross(cam.forward()) * r, s.pos)
        }
    };
    let normal = [kind + jet.thrust.clamp(0.0, 1.0) * 0.5, jet.phase, len];
    let v = |x: f32, y: f32| Vertex { pos: (centre + a * (x * 2.0 - 1.0) + b * (y * 2.0 - 1.0)).into(), uv: [x, y], color: s.color, layer: 0.0, normal, env: 0.0 };
    let (q0, q1, q2, q3) = (v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0));
    [q0, q1, q2, q0, q2, q3]
}

/// REMASTER (#757 phase 3) a nozzle glow's half size, in plume half widths [design choice].
const JET_GLOW: f32 = 1.6;

/// REMASTER rain (#201 phase 4b): the spray drops (`Sprite::drop`) as the streaks they cross in one exposure
/// (`SPRAY_SHUTTER`, no longer than the drop's age, so no streak reaches in front of the tyre), relative to the camera
/// moving at `cam_vel` (view space), as rain.wgsl `vs_rain` draws the rain: at least SPRAY_MIN_PX wide (`px_m` = pixels
/// per metre at 1 m; a thinner streak fades instead), a long one spread thinner, faded near the lens, none past
/// SPRAY_CULL. Two triangles each, uv = (across -1..1, head 0 .. tail 1), alpha = the streak's opacity (spray.wgsl
/// `fs_spray`). #735: the track's rain look scales the opacity by `alpha` (never above 1) and the colour factor
/// (`DROP_R/G/B`, #734) by `bright` (`WeatherLook::spray_alpha`, `spray_bright`; 1 = as thrown), here so the F11 override acts
/// on the drops already in the air; the factor is the vertex normal.
fn drop_quads(sprites: &[Sprite], cam: &Camera, cam_vel: Vec3, px_m: f32, alpha: f32, bright: f32) -> Vec<Vertex> {
    let shutter = SPRAY_SHUTTER.get().max(0.0);
    let (min_px, ref_len, long_min, cull) = (SPRAY_MIN_PX.get(), SPRAY_REF_LEN.get().max(0.01), SPRAY_LONG_MIN.get().clamp(0.0, 1.0), SPRAY_CULL.get());
    let (near_min, near_full) = (SPRAY_NEAR_MIN.get(), SPRAY_NEAR_FULL.get().max(SPRAY_NEAR_MIN.get() + 1e-3));
    let up = cam.right().cross(cam.forward());
    let mut out = Vec::new();
    for s in sprites {
        let (Some(age), Some(vel)) = (s.drop, s.streak) else { continue };
        let to_cam = cam.pos - s.pos;
        let dist = to_cam.length();
        if !(1e-3..cull).contains(&dist) {
            continue;
        }
        let width = s.half[0].max(if px_m > 0.0 { min_px * dist / px_m } else { 0.0 });
        let mut seg = (vel - cam_vel) * shutter.min(age.max(0.0));
        let len = seg.length();
        // a streak shorter than its width is a round dot
        if len < width {
            seg = seg.try_normalize().unwrap_or(up) * width;
        }
        let side = seg.cross(to_cam).try_normalize().unwrap_or(cam.right()) * (width * 0.5);
        let thin = (s.half[0] / width).clamp(0.0, 1.0);
        let longer = (ref_len / len.max(width)).clamp(long_min, 1.0);
        let t = ((dist - near_min) / (near_full - near_min)).clamp(0.0, 1.0);
        let a = (s.color[3] * thin * longer * t * t * (3.0 - 2.0 * t) * alpha).min(1.0);
        if a < 1e-4 {
            continue;
        }
        let tail = s.pos - seg;
        // the colour factor rides in `normal` (as `sprite_quads` carries the lit smoke's flags): the vertex stage limits the vertex
        // colour to 1 and multiplies it by the user's Brightness, neither of which a factor above 1 can pass (spray.wgsl `fs_spray`)
        let factor = [s.color[0] * bright, s.color[1] * bright, s.color[2] * bright];
        let v = |p: Vec3, uv: [f32; 2]| Vertex { pos: p.into(), uv, color: [1.0, 1.0, 1.0, a], layer: 0.0, normal: factor, env: 0.0 };
        let (h0, h1, t0, t1) = (v(s.pos - side, [-1.0, 0.0]), v(s.pos + side, [1.0, 0.0]), v(tail - side, [-1.0, 1.0]), v(tail + side, [1.0, 1.0]));
        out.extend([h0, h1, t1, h0, t1, t0]);
    }
    out
}

/// REMASTER hologram clip (front end): keep the hologram inside or outside the main dial's
/// face (window pixels), scaled by `gain`; lets the face show a blurred copy (several jittered
/// draws) while the rest stays sharp.
#[derive(Clone, Copy, Debug)]
pub struct HoloClip {
    pub centre: [f32; 2],
    pub radius: f32,
    /// the face's flat bottom: window y
    pub chord_y: f32,
    pub inside: bool,
    pub gain: f32,
    /// a rounded rectangle round `centre` instead of the circle: half extents, corner radius (px)
    pub rect: Option<([f32; 2], f32)>,
    /// REMASTER glass cards (#294): more rounded rectangles (centre, half extents, window px),
    /// `rects_n` of them in use, all with the corner radius `rects_r`; the clip region is the union
    pub rects: [([f32; 2], [f32; 2]); HOLO_RECTS],
    pub rects_n: usize,
    pub rects_r: f32,
    /// REMASTER frosted glass (#296): > 0 = one unclipped pass, blurred with this gaussian sigma
    /// (window px) and composited sharp outside / blurred inside (`Gpu::draw_hologram_frosted`);
    /// 0 = the hologram clipped per fragment (`inside`)
    pub blur: f32,
}

impl HoloClip {
    /// `myw_n.z` for shader.wgsl `holo_gain`: 1 keep inside, 2 keep outside, 3 unclipped (frosted)
    fn mode(&self) -> f32 {
        if self.blur > 0.0 {
            3.0
        } else if self.inside {
            1.0
        } else {
            2.0
        }
    }
}

/// REMASTER live paint: the `Globals::paint` rows of a car body with the stock colours `own`, in
/// the space `scene::emit` wrote them (gamma, times ObjectBrightness), so the shader can find them
fn paint_rows(p: &LivePaint, own: [[u8; 3]; 3], scale: [f32; 3]) -> [[f32; 4]; 6] {
    let emitted = |c: [u8; 3], w: f32| {
        let v = crate::scene::rgba_obj([c[0], c[1], c[2], 255], scale);
        [v[0], v[1], v[2], w]
    };
    let mut rows = [[0.0; 4]; 6];
    for k in 0..3 {
        rows[k] = emitted(own[k], match p.finish[k] {
            crate::scene::Finish::Gloss => 1.0,
            crate::scene::Finish::Metallic => 2.0,
            crate::scene::Finish::Pearl => 3.0,
        });
        rows[k + 3] = emitted(p.to[k].unwrap_or(own[k]), p.pulse.filter(|z| z.0 == k).map_or(0.0, |z| z.1));
    }
    rows
}

/// REMASTER hologram clip: rounded rectangles a `HoloClip` can list (`Globals::holo_rects`)
pub const HOLO_RECTS: usize = 16;

/// REMASTER frosted scene (#300): the race drawn blurred inside the Glass pause menu's cards, and the podium emblem's
/// callout panels (#719) (`Frame::frost`, `Gpu::draw_scene_frosted`).
#[derive(Clone, Copy, Debug)]
pub struct SceneFrost {
    /// the cards: centre and half extents, window px; `n` of them in use
    pub rects: [([f32; 2], [f32; 2]); SCENE_FROST_RECTS],
    pub n: usize,
    /// the cards' corner radius, window px
    pub radius: f32,
    /// the gaussian's sigma, window px
    pub blur: f32,
    /// how far each card's frost shows, 0..1 (1 = the pause menu's cards; the podium emblem's panels fade in, #719)
    pub fade: [f32; SCENE_FROST_RECTS],
}

/// the most cards a `SceneFrost` lists (scenefrost.wgsl)
pub const SCENE_FROST_RECTS: usize = 12;

/// REMASTER menu car preview (#91, 09-remaster 9.39): the body's paint zones recoloured in the
/// vertex shader, as CustomCarColours repaints the faces at race load (`scene::repaint`), with
/// no scene reload.
#[derive(Clone, Copy, Debug, Default)]
pub struct LivePaint {
    /// the new colour per zone; None = the stock one
    pub to: [Option<[u8; 3]>; 3],
    /// a zone that shows brighter: its index and the gain (colour x (1 + gain))
    pub pulse: Option<(usize, f32)>,
    /// REMASTER (#136, #351): each zone's finish
    pub finish: [crate::scene::Finish; 3],
}

/// Per-frame dynamic geometry.
/// REMASTER grass: how a racer presses the blades (`Frame::car_motion`): its velocity in view
/// space (m/s) and the hull's half length and half width (m, `CarParams::corners`).
#[derive(Clone, Copy, Debug, Default)]
pub struct CarMotion {
    pub vel: Vec3,
    pub half: [f32; 2],
}

/// REMASTER grass trail (18-grass.md, Gitea #158): one footprint of a car on the grass,
/// recorded by `Session::step` (view space). `time` is the sim clock at the stamp, `tail` the
/// seconds since that car's previous stamp (the stamp pass fills the gap back along `vel`).
/// REMASTER rain camera droplets (#201 phase 6c): one water drop on the lens, the per-instance vertex of lens.wgsl `vs_drop`
/// (locations 0, 1; `grime::Lens::instances`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LensDrop {
    /// its middle (screen heights from the screen's middle, y down), its radius (screen heights), its opacity 0..1
    pub a: [f32; 4],
    /// its shape: a seed 0..1, how much longer than wide (1..), turned by (radians), unused
    pub b: [f32; 4],
}

/// Per-instance vertex of trail.wgsl `vs_stamp` (locations 0..4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TrailStamp {
    pub pos: [f32; 2],
    pub fwd: [f32; 2],
    pub half: [f32; 2],
    pub vel: [f32; 2],
    pub time: f32,
    pub tail: f32,
    pub _pad: [f32; 2],
}

// REMASTER grass trail: seconds a flattened trail takes to spring back up (sim time)
motor_tune::tunable! {
    /// Remaster grass trail: seconds a flattened trail takes to spring back up (sim time).
    /// range: 0.1..60
    /// unit: s
    /// area: Graphics/View
    pub TRAIL_RELAX: f32 = 5.0;
}
// REMASTER rain (#201 phase 4): the tyre tracks in the wet road's water film [design choice]
motor_tune::tunable! {
    /// Remaster rain: seconds a tyre's track in the wet road's water film takes to fill back in (sim time).
    /// range: 0.5..60
    /// unit: s
    /// area: Graphics/Rain
    pub FILM_REFILL: f32 = 5.0;
    /// Remaster rain: the tyre-film window is centred this far ahead of the camera (along its view, flat).
    /// range: 0..80
    /// unit: m
    /// area: Graphics/Rain
    FILM_AHEAD: f32 = 28.0;
    /// Remaster rain: the tyre-film window follows the camera once its centre is this far from where it should be
    /// (cleared and every stamp of the last FILM_REFILL seconds drawn again).
    /// range: 1..80
    /// unit: m
    /// area: Graphics/Rain
    FILM_SHIFT: f32 = 12.0;
}
/// REMASTER rain: the tyre-film window's texels a side (R8, 4 MB) and their size (m): 102 m round the camera (#201 phase 4c:
/// 5 cm texels, a track of 0.4 m is 8 texels wide)
const FILM_SIZE: u32 = 2048;
const FILM_TEXEL: f32 = 0.05;

/// REMASTER grass trail: texels per edge-map texel per axis (0.25 m at the map's 0.5 m), and the
/// most texels a side (16 MB of R8)
const TRAIL_TEXEL_DIV: u32 = 2;
const TRAIL_MAX: u32 = 4096;

/// REMASTER cine depth of field (#421, `Frame::dof`, dof.wgsl): the lens of a cine camera this frame
/// (`cine::Director::dof`) [design choice, motorview's cine captures only; the game never sets it].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dof {
    /// focus distance, metres along the view axis
    pub focus: f32,
    /// aperture f-number
    pub f_number: f32,
}

motor_tune::tunable! {
    /// Cine depth of field: width of the virtual camera's sensor; the focal length follows from it and the field of view.
    /// range: 5..70
    /// unit: mm
    /// area: Cine
    DOF_SENSOR_MM: f32 = 36.0;
    /// Cine depth of field: the largest blur radius, a share of the image width.
    /// range: 0.002..0.04
    /// area: Cine
    DOF_MAX: f32 = 0.012;
    /// Cine depth of field: radius step of the gather spiral in pixels (smaller = more taps, smoother bokeh, slower).
    /// range: 0.2..2
    /// unit: px
    /// area: Cine
    DOF_STEP: f32 = 0.5;
}

/// REMASTER cine depth of field (#421): `k` of the circle of confusion of a point at depth z, `k (z - s) / z` pixels across
/// (signed, near < 0) in an image `width` pixels wide. Thin lens [design choice, physical]: focal length
/// f = sensor / 2 / tan(fov_x / 2) on a `DOF_SENSOR_MM` sensor, CoC = f² / (N (s - f)) · |z - s| / z, so a long lens
/// (zoom, Fov keys) has a shallow focus by itself.
pub fn dof_coc_scale(tan_half_x: f32, f_number: f32, focus: f32, width: f32) -> f32 {
    let sensor = DOF_SENSOR_MM.get() * 1e-3;
    let f = 0.5 * sensor / tan_half_x.max(1e-4);
    let s = focus.max(f * 1.01);
    f * f / (f_number.max(0.1) * (s - f)) * width / sensor
}

/// The podium emblem of a frame (#719): `classic` poses the `.myo` (mesh `prop`, also in `Frame::props`), `rig` the
/// REMASTER hologram (`holo_emblem::frame`): at the `finish.mot` rest point, level with the world, facing the camera,
/// scaled to the digit's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishEmblem {
    /// 0 = 1st, 1 = 2nd, 2 = 3rd
    pub place: usize,
    /// seconds since the finish (not clamped to the motion)
    pub secs: f32,
    pub prop: usize,
    pub classic: Mat4,
    pub rig: Mat4,
}

#[derive(Clone)]
pub struct Frame<'a> {
    /// REMASTER cine depth of field (#421): blur by this lens (main view, Remaster only)
    pub dof: Option<Dof>,
    /// REMASTER hologram: where it shows (`HoloClip`)
    pub holo_clip: Option<HoloClip>,
    /// REMASTER: the scene blurred behind these cards (the Glass pause menu)
    pub frost: Option<SceneFrost>,
    /// CLASSIC, CHEAT supercars / grem (#319), ignition / uds (#318), `cheats::car_level`: every car at least this body
    /// level (OBJ3 / OBJ2) on a black background instead of the sky (0x4392b4, 0x43957c, 0x443a99); Remaster ignores it
    pub cheat_level: Option<usize>,
    /// CHEAT lemmy / ace "Hell mode" (#316, `0x439e84`): `Some(lightning)`. Red brightness is baked into the scene; the frame
    /// has the black (white in a flash) fog, the cloud-ceiling sky (`0x443570`) and the flash gain, in both render modes.
    pub hell: Option<bool>,
    /// CHEAT ramlosa / h2o "Underwater" (#317, `0x43a54b`): `Some(wobble phase)`. The teal brightness is baked into the
    /// scene; the frame has the teal fog and the same cloud-ceiling sky as Hell mode (blue to teal, slower scroll), and the
    /// main view is warped by the wobble pass (`Gpu::draw_underwater`, `0x4419b4`), in both render modes.
    pub underwater: Option<f32>,
    /// CHEAT tribute to tron (#320, `0x48e964`): the Glide Tron look. The scene carries the triangles' outline codes
    /// (`scene::SceneCheat::tron`); CLASSIC draws blue light and outlines, REMASTER the Neon grid (`neon_shade`,
    /// 09-remaster 9.42); both with black sky and fog and none of the lists the original clears unseen (shadows, skid
    /// marks, halos, flares, smoke and sparks).
    pub tron: bool,
    /// CHEAT tribute to tron, REMASTER Neon grid (#320): the cars' light walls, view space (`Session::light_walls`);
    /// drawn in Remaster only
    pub light_walls: &'a [Vertex],
    /// REMASTER grass trail: the footprints of the last `TRAIL_RELAX` seconds, oldest first
    /// (`Session::trail`); the renderer stamps the ones newer than its last frame
    pub trail: &'a [TrailStamp],
    /// REMASTER rain (#201 phase 4): the tyre tracks in the wet road's water film (`Session::film`; capsules: `vel` x
    /// `tail` back from `pos`, `half.x` wide), oldest first
    pub film: &'a [TrailStamp],
    /// REMASTER rain (#201 phases 5, 5b): per racer (indexed like `car_brake`) its paint's wetness and its mud (0..1), how far
    /// its water beads have run back (cells) and how fast (m/s) (`Session::grime`); empty = clean, dry cars
    pub car_grime: &'a [[f32; 4]],
    /// #718 phase 2: per racer (indexed like `car_brake`) how far it is dithered away, 0 solid .. 1 gone (`drive::net_fade`,
    /// `Globals::fade`, shader `fade_cut`); over `FADE_NO_CAST` it casts no shadow and is left out of the velocity pass and the
    /// env cube. Empty = every car solid.
    pub car_fade: &'a [f32],
    /// the sim clock the trail decays by (seconds; a step back clears and replays the trail)
    pub sim_time: f32,
    /// (car mesh index, model matrix)
    pub cars: &'a [(usize, Mat4)],
    /// car shadow triangles, view space
    pub shadows: &'a [Vertex],
    /// skid mark triangles, view space (`Session::skid_marks`: the detailed ones when
    /// `View::skids_detailed`), drawn right after the shadows
    pub skids: &'a [Vertex],
    /// (scene object mesh index, model matrix)
    pub props: &'a [(usize, Mat4)],
    /// the podium emblem (`Session::finish_emblem_state`); CLASSIC draws its `.myo` entry in `props`, REMASTER the
    /// hologram numeral instead (#719, `emblem_pass`)
    pub emblem: Option<FinishEmblem>,
    /// per `props` entry: halo colour multiplier (the object's animated scale; 1 if missing)
    pub prop_glow: &'a [Vec3],
    /// draw into this window-pixel rectangle (x, y, w, h) instead of the whole target
    pub viewport: Option<[f32; 4]>,
    /// draw over what is already in the target: no clear, no sky (menu car preview)
    pub overlay: bool,
    /// REMASTER menu car preview: the cars only, no world, fill, grass or water (with `overlay`)
    pub cars_only: bool,
    /// REMASTER menu car preview: the car bodies' paint, recoloured live
    pub paint: Option<LivePaint>,
    /// REMASTER menu car preview: lit by the studio's key light and neutral cube (`STUDIO_*`) instead of the
    /// scene's own light (with `overlay`)
    pub studio: bool,
    /// mirror image (rear-view mirror): x flipped, drawn over the target inside `viewport`
    pub mirror: bool,
    /// DEBUG triangle edges instead of filled triangles, in this style (needs `Gpu::load_wireframe`)
    pub wire: WireStyle,
    /// REMASTER front end (09-remaster 9.24): the cars as a glowing hologram (additive edges and
    /// a fresnel shell) over the target, nothing else; with `overlay`
    pub hologram: bool,
    /// REMASTER hologram: draw the loaded road lines too, fading out by this distance (m);
    /// 0 = none (uniform `spot_n.w`, shader `fs_holo`)
    pub holo_road: f32,
    /// smoke and sparks
    pub sprites: &'a [Sprite],
    /// per car in grid-slot order (car mesh index / `CAR_MESHES`): brake input 0..1 (REMASTER
    /// brake lights; 0 if missing)
    pub car_brake: &'a [f32],
    /// CLASSIC centreline tint (`sx sy sz`) of each car in grid-slot order and of each scene object in
    /// `props` order: multiplies the ambient and sun light of a lit object (0x439134, object +0xb8).
    /// Missing = 1.0 (menu car, studio, overlays, ghosts [APPROX: a remote car keeps its +0xb8 tint in the original, 0x4391f5]).
    pub car_tint: &'a [[f32; 3]],
    pub prop_tint: &'a [[f32; 3]],
    /// per car in grid-slot order: wheel spin angle (radians), REMASTER generated calipers turn
    /// back by it (`spot_n.z` of the wheels' uniforms; 0 if missing)
    pub car_spin: &'a [[f32; 2]],
    /// per car in grid-slot order: CLASSIC Glenz's odometer (`Session::odometers`, `Globals::glenz` z; 0 if missing)
    pub car_odo: &'a [f32],
    /// per car in grid-slot order: the front and rear wheels' turn per `WHEEL_BLUR_DT` (`Session::wheel_blurs`): the
    /// wheel draws the blurred alloy of its level (CLASSIC 0x40ca90 `drive::blur_level`, `Scene::wheel_blur`) and the
    /// REMASTER spoke blur disc at `drive::wheel_disc_strength` (#77 phase 2); 0 if missing
    pub car_blur: &'a [[f32; 2]],
    /// REMASTER grass (18-grass.md): per racer (indexed like `car_brake`) the motion the blades
    /// bend to; empty = still cars with a default footprint
    pub car_motion: &'a [CarMotion],
    /// REMASTER car lights: car bodies that are not drawn but still light the scene (the
    /// player's car in the in-car views and the mirror)
    pub light_cars: &'a [(usize, Mat4)],
    /// Ghost cars: Ghost mode's recorded cars, the Time Attack ghost and casper (meshes at a pose), drawn as the
    /// original's remote car (CLASSIC, `Pass::Ghost`, #253) or as a hologram (REMASTER); no shadow, halos or reflections
    pub ghost_cars: &'a [(usize, Mat4)],
    /// REMASTER (#578): the hologram colour of `ghost_cars[k]` (rgb, w = its gain, #718), by index; missing or w = 0 = the cyan
    pub ghost_tint: &'a [[f32; 4]],
    /// REMASTER, Enhanced car paint: capture the env cube here (view space), leaving out the car
    /// meshes in the range (the followed car)
    pub env_probe: Option<(Vec3, std::ops::Range<usize>)>,
    /// DEBUG: line list (view space) drawn after the scene, depth tested (motorview gizmos)
    pub debug_lines: &'a [Vertex],
    /// DEBUG: line list (view space) drawn over everything
    pub debug_xray: &'a [Vertex],
    /// DEBUG: solid triangles without depth test (the world editor's gizmos)
    pub debug_xray_tris: &'a [Vertex],
    /// REMASTER rain (#201 phase 4b): the camera's velocity (view space, m/s) for a frame drawn with the clock pinned (a
    /// headless shot has no frame before it to measure it from): the followed car's for a camera that tracks it, None
    /// for a standing one. The rain and spray streaks are drawn relative to it.
    pub cam_vel: Option<Vec3>,
    /// REMASTER rain (#201 phases 6, 6c): the water drops on the camera's lens (`Session::lens_drops`), drawn over the main
    /// view's scene before its post pass (lens.wgsl). Empty = a dry lens (none of it runs).
    pub lens: &'a [LensDrop],
    /// REMASTER rain (#201 phase 7): the race's storm clock while it is wet (`Session::storm_clock`): the lightning flash
    /// and bolt of this moment are worked out from it (`lightning::Storm::flash_at`, at the weather look's rate). None =
    /// no storm (dry races, every view that is not the race's).
    pub storm: Option<crate::lightning::Clock>,
}

impl<'a> Frame<'a> {
    pub fn new(cars: &'a [(usize, Mat4)], shadows: &'a [Vertex]) -> Frame<'a> {
        Frame { dof: None, holo_clip: None, frost: None, cheat_level: None, hell: None, underwater: None, tron: false, light_walls: &[], trail: &[], film: &[], car_grime: &[], car_fade: &[], sim_time: 0.0, cars, shadows, skids: &[], props: &[], emblem: None, prop_glow: &[], car_brake: &[], car_tint: &[], prop_tint: &[], car_spin: &[], car_odo: &[], car_blur: &[], car_motion: &[], light_cars: &[], ghost_cars: &[], ghost_tint: &[], viewport: None, overlay: false, cars_only: false, paint: None, studio: false, mirror: false, wire: WireStyle::Off, hologram: false, holo_road: 0.0, sprites: &[], env_probe: None, debug_lines: &[], debug_xray: &[], debug_xray_tris: &[], cam_vel: None, lens: &[], storm: None }
    }
}

/// REMASTER #571 phase 4: one UI layer slot's vertex buffer and the bytes it holds.
struct UiSlot {
    buf: wgpu::Buffer,
    verts: Vec<UiVertex>,
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub color_format: wgpu::TextureFormat,
    src: PipeSrc,
    /// CLASSIC: the original's pipeline
    classic: Pipes,
    /// REMASTER: built on first use and kept, per target format (the swapchain's, `HDR`) and
    /// `RemasterView::MSAA_LEVELS` entry (single-sampled: overlays, mirror, env probe)
    remaster: [[OnceCell<Pipes>; 5]; 2],
    /// REMASTER velocity blur (#690): the same with the car shadows' factor target (`remaster_shade_pipes`)
    remaster_shade: [[OnceCell<Pipes>; 5]; 2],
    /// REMASTER #596: the worker building a race's first-frame sets (`warm_race`), adopted into `remaster`, `water`, `grass`
    race_warm: RefCell<Option<std::thread::JoinHandle<RaceWarmed>>>,
    /// REMASTER: the MSAA sample counts this GPU can draw (colour and depth)
    msaa_counts: Vec<u32>,
    /// REMASTER ray tracing (#625, rt.rs): Some on a device made with ray queries (`crate::device`)
    rt: Option<crate::rt::Rt>,
    /// REMASTER: the device's largest 2D texture side (the SSAA render size is clamped to it)
    max_dim: u32,
    /// REMASTER: bind group 1, the texture sampler per `RemasterView::ANISOTROPY_LEVELS` entry (and the fill material's
    /// maps, #725: `aniso_groups`)
    aniso: Vec<wgpu::BindGroup>,
    /// per level `samp_hq` and its clamped twin, and the group's layout: kept to rebuild `aniso` when the fill material's
    /// maps come in (`ensure_fill_material`)
    aniso_samplers: Vec<(wgpu::Sampler, wgpu::Sampler)>,
    aniso_layout: wgpu::BindGroupLayout,
    /// REMASTER cliff material (#725): the embedded maps are in `tex_mat` (or failed to decode: no second try)
    fill_mat_ready: bool,
    /// REMASTER car shadows: the sun's depth map, built on first use
    shadow: OnceCell<ShadowMap>,
    /// REMASTER volumetric fog sun shafts: the world's depth map seen from the sun, built on first use
    shaft: OnceCell<ShaftMap>,
    /// REMASTER world sun shadows (#444 phase 6): the cascades, built with the car map (group 2 reads both)
    cascades: OnceCell<Cascades>,
    /// the cascades hold this frame's view (the rear mirror reuses them)
    cascade_ready: Cell<bool>,
    shadow_layouts: (wgpu::BindGroupLayout, wgpu::BindGroupLayout),
    /// REMASTER lamp shadows: the atlas (built when a lamp first gets a map), which lamp holds
    /// which layer, and whether this frame's atlas holds valid maps (the mirror reuses them)
    spot: [OnceCell<SpotShadows>; 3],
    /// index in `SPOT_SIZES` of this frame's atlas
    spot_size: Cell<usize>,
    spot_alloc: RefCell<SpotAlloc>,
    /// the same for the headlight layers (`HEAD_LAYERS`, atlas layer `LAMP_LAYERS + n`)
    head_alloc: RefCell<SpotAlloc>,
    spot_ready: Cell<bool>,
    /// the shadow map holds this frame's cars (the rear mirror reuses it)
    shadow_ready: Cell<bool>,
    /// REMASTER: bit k set = car k (mesh / CAR_MESHES) is drawn with its original model in the view being
    /// drawn (`far_cars`); `far_memory` is the main view's choice of the last frame (the hysteresis band)
    far_mask: Cell<u64>,
    far_memory: Cell<u64>,
    /// #718 phase 2: bit k set = car k (mesh / CAR_MESHES) is faded over `FADE_NO_CAST` in the view being drawn (`faded`)
    fade_mask: Cell<u64>,
    /// REMASTER: multisample, HDR, bloom and grade targets of the main view
    targets: RefCell<Option<Targets>>,
    post: OnceCell<Post>,
    bloom: OnceCell<Bloom>,
    aa: OnceCell<Aa>,
    smaa: OnceCell<Smaa>,
    taa: OnceCell<Taa>,
    ssao: OnceCell<Ssao>,
    /// REMASTER volumetric fog (`volfog.rs`), built on first use
    volfog: OnceCell<crate::volfog::VolFog>,
    /// REMASTER Dynamic sky (#439): the atmosphere's passes and capture, built on first use
    atmosphere: OnceCell<crate::atmosphere::Atmosphere>,
    /// REMASTER Dynamic sky: what the capture holds (the recipe's air, sun direction) and what was read back from it
    sky_built: Option<((crate::sky_dyn::Recipe, [f32; 3]), crate::atmosphere::Baked)>,
    /// REMASTER Dynamic sky, a sun placed by hand (#636): the read-back of a build at the track's own sun (key: the recipe's
    /// air, the track's sun direction), what `placed_gain` compares the placed sun's with
    sky_ref: Option<((crate::sky_dyn::Recipe, [f32; 3]), crate::atmosphere::Baked)>,
    /// REMASTER time of day (#444 phase 7): the read-back of a build at the recipe's own placed sun (a `SunPlace` line or the
    /// F11 one), the look the day is anchored at (`day_light`); built only with a time of day and a recipe sun
    sky_anchor: Option<((crate::sky_dyn::Recipe, [f32; 3]), crate::atmosphere::Baked)>,
    /// REMASTER time of day, night tracks by day (#444 phase 7 stage C): the read-back of a build of the clear Earth sky at
    /// `DAY_REF_ELEVATION`, what a night track's day light is measured against (`GpuScene::day_ref`)
    sky_day_ref: Option<((crate::sky_dyn::Recipe, [f32; 3]), crate::atmosphere::Baked)>,
    /// REMASTER time of day, a running day (#444 phase 7 stage B): the key of a build the atmosphere is reading back
    /// (`Atmosphere::submit`); `sky_built` keeps the last one until it lands
    sky_pending: Option<(crate::sky_dyn::Recipe, [f32; 3])>,
    /// REMASTER time of day (#444 phase 7 stage B): the exposure factor the light asks for, eased (`day_exposure`), and when
    /// it was last eased; None: not taken yet (the next frame takes the target at once)
    day_exposure: Option<(f32, std::time::Instant)>,
    /// REMASTER time of day: when the last trace line was written (`render=debug`, once a second) and the sky steps since
    day_trace: (Option<std::time::Instant>, u32),
    /// REMASTER Dynamic sky clouds (#439 phase 2, `cumulus.rs`): the cloud map and its passes, built on first use
    cumulus: OnceCell<crate::cumulus::Cumulus>,
    /// REMASTER water (water.wgsl): shader modules and detail maps, built on first use
    water: OnceCell<WaterGpu>,
    /// REMASTER grass (grass.wgsl): its shader module, built on first use
    grass: OnceCell<wgpu::ShaderModule>,
    /// REMASTER grass trail (trail.wgsl): its pipelines, built on first use
    trail: OnceCell<TrailGpu>,
    /// REMASTER Ultra grass blades: their pipelines and buffers, built on first use
    blades: OnceCell<BladeGpu>,
    /// REMASTER rain streaks (#201 phase 3): the shader module and the draw pipelines per target, built on the first wet frame
    rain: OnceCell<RainGpu>,
    /// REMASTER soft particles (#201 phase 4, soft.wgsl): built on the first frame with smoke on screen
    soft: OnceCell<SoftGpu>,
    /// REMASTER rain streaks: the main view's camera at its last frame (position, clock, velocity), for the streaks' relative motion
    rain_cam: Cell<Option<(Vec3, f32, Vec3)>>,
    /// REMASTER rain camera droplets (#201 phase 6c, lens.wgsl): built on the first frame with a wet lens
    lens: OnceCell<LensGpu>,
    frame_no: Cell<u32>,
    /// REMASTER TAA: main frames drawn with it (the jitter's index)
    taa_frame: Cell<u32>,
    /// CLASSIC sky band, per window (`view_now`): the U offset and the heading it was last advanced
    /// at (0x6fc308 / 0x6fc30c); the offset is accumulated frame by frame like the original's
    sky_scroll: RefCell<Vec<Option<(f32, f32)>>>,
    probe: EnvProbe,
    blur_layout: wgpu::BindGroupLayout,
    history: RefCell<Option<History>>,
    /// REMASTER velocity blur: pipelines (built on first use) and the last main view's
    /// matrices
    vel_blur: OnceCell<VelBlur>,
    /// REMASTER hologram podium emblem (#719, `emblem_pass`), per [LDR, HDR] target: [additive, darkening scrim]
    emblem_pipes: [OnceCell<[wgpu::RenderPipeline; 2]>; 2],
    /// REMASTER cine depth of field (#421): pipelines, built on first use
    dof: OnceCell<DofPipes>,
    dissolve: OnceCell<wgpu::RenderPipeline>,
    prev_view: RefCell<Option<PrevView>>,
    /// DEBUG second view (motorview's ghost window): the fields above hold the current view's
    /// state; the other views' wait here (`select_view`)
    views: RefCell<Vec<ViewState>>,
    view_now: Cell<usize>,
    /// lens-flare visibility from the depth (`flare_vis_pass`), per depth kind (MSAA or not)
    flare_vis: [OnceCell<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>; 2],
    /// REMASTER water animation clock, and a pinned time in its place (headless shots, so the
    /// water and the grass wind are the same run to run)
    water_clock: std::time::Instant,
    clock_pin: Cell<Option<f32>>,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    car_uniforms: Vec<wgpu::Buffer>,
    /// lit objects already in world space (scene objects)
    prop_uniform: wgpu::Buffer,
    /// CLASSIC per-object light records of the scene objects and the record of each vertex of the
    /// props buffer (shader.wgsl `prop_myw`, `prop_of`; `PROP_REC`)
    prop_lights: wgpu::Buffer,
    prop_of: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// #528 `sampler` clamped to the edge, for the layers within one tile (`Scene::layer_clamp`; shader `samp_clamp`)
    sampler_clamp: wgpu::Sampler,
    /// REMASTER Dynamic sky light (#439 phase 3): the cloud shadow map (`cumulus::SHADE` square, white until the clouds
    /// march it), group 0 binding 14 and the volumetric fog's inject and apply. Made at start, not on first use (1 MB),
    /// so the bind groups that hold it never need rebuilding [design choice].
    cloud_shade: wgpu::TextureView,
    scene: Option<GpuScene>,
    /// REMASTER local light (#83): the loaded scene's bake input (kept: a new sun rebakes, #192)
    local_src: Option<std::sync::Arc<crate::probes::BakeSource>>,
    /// REMASTER local light: the bake running on a worker thread (dropped by `load`: cancelled),
    /// and whether its volume fades in (the first one) or replaces the shown one at once
    local_bake: Option<(crate::probes::Baking, bool)>,
    /// REMASTER local light: the sun of the volume shown or baking (None: none started)
    local_sun: Option<[f32; 3]>,
    /// REMASTER local light: the sun the view last wanted, and since when
    local_want: ([f32; 3], std::time::Instant),
    /// REMASTER local light: bake on the calling thread and show the volume at once (headless shots)
    local_wait: bool,
    ui_pipe: wgpu::RenderPipeline,
    ui_layout: wgpu::BindGroupLayout,
    ui_uniform: wgpu::Buffer,
    /// REMASTER #571 phase 4: the vertex buffers of the front end's UI layers, by layer slot, kept across frames
    /// (`draw_ui_slot`, `draw_glow_slot`)
    ui_slots: RefCell<Vec<[Option<UiSlot>; 2]>>,
    /// REMASTER: the rev meter's look constants (`revmeter::RevLook`), binding 4 of the sharp UI
    rev_look: wgpu::Buffer,
    ui_bind: Option<wgpu::BindGroup>,
    /// the UI atlas and its sampler (also bound by the sharp HUD)
    ui_atlas: Option<(wgpu::TextureView, wgpu::Sampler)>,
    /// the UI atlas texture (`update_ui` rewrites parts of it)
    ui_tex: Option<wgpu::Texture>,
    /// REMASTER sharp HUD: pipeline + bind group with the field atlas, built on first use
    ui_sharp: OnceCell<UiSharp>,
    glow: OnceCell<Glow>,
    /// REMASTER frosted hologram (`draw_hologram_frosted`); `frosting` while its sharp pass draws
    holo_frost: OnceCell<HoloFrost>,
    /// REMASTER frosted scene (`draw_scene_frosted`)
    scene_frost: OnceCell<SceneFrostGpu>,
    frosting: Cell<bool>,
    /// CHEAT ramlosa / h2o (#317): the wobble pass (`draw_underwater`); `warping` while its sharp copy draws
    underwater: OnceCell<UnderwaterGpu>,
    warping: Cell<bool>,
    /// REMASTER menu car preview anti-aliasing (`draw_studio_aa`): its offscreen MSAA frame, the pipelines that
    /// also write alpha, and the composite; `studio_aa` while the offscreen frame draws
    studio: OnceCell<StudioAa>,
    studio_pipes: OnceCell<Pipes>,
    studio_aa: Cell<bool>,
}

/// What the scene pipelines are built from (kept for the lazily built Remaster sets; cloned onto the
/// race-warm worker, #596: handles only).
#[derive(Clone)]
struct PipeSrc {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    /// REMASTER: `layout` plus the anisotropic sampler group
    remaster_layout: wgpu::PipelineLayout,
    /// REMASTER car shadows: the caster pass layout (group 0, the sampler group, the map's
    /// uniform as group 2)
    shadow_layout: wgpu::PipelineLayout,
    blur_shader: wgpu::ShaderModule,
    blur_layout: wgpu::PipelineLayout,
    /// REMASTER water: group 3 (scene copy, depth, detail maps; [single, multisampled depth])
    /// and the pipeline layout with it after the Remaster groups
    water_groups: [wgpu::BindGroupLayout; 2],
    water_layouts: [wgpu::PipelineLayout; 2],
    /// REMASTER soft particles (#201 phase 4): group 3 (the scene's depth; [single, multisampled]) and the pipeline layout
    /// with it after the Remaster groups
    soft_groups: [wgpu::BindGroupLayout; 2],
    soft_layouts: [wgpu::PipelineLayout; 2],
    /// REMASTER grass: group 3 (the edge map and its sampler) and the pipeline layout with it
    grass_group: wgpu::BindGroupLayout,
    grass_layout: wgpu::PipelineLayout,
    /// REMASTER Ultra grass blades (`BladeGpu`): the placement pass's group 1 and layout
    /// (globals, this, the grass group as 3), the draw's group 3 (the records) and its layout
    blade_group: wgpu::BindGroupLayout,
    blade_read_group: wgpu::BindGroupLayout,
    blade_compute_layout: wgpu::PipelineLayout,
    blade_draw_layout: wgpu::PipelineLayout,
    /// REMASTER Dynamic sky clouds (#439 phase 2): group 3 of the Dynamic sky's pipeline (the cloud map's layers at
    /// binding 8, their sampler at 9, the moon's disc (#630) at 10 and its relief at 11, the star grid (#630 phase 3) at 12:
    /// shader.wgsl `cu_maps`, `cu_samp`, `moon_tex`, `moon_relief`, `star_grid`) and the pipeline layout with it
    sky_group: wgpu::BindGroupLayout,
    sky_layout: wgpu::PipelineLayout,
}

/// REMASTER water (water.wgsl, re-notes/16-water.md): the shader per depth kind (shader.wgsl plus
/// water.wgsl), tuxalin's detail maps, the scene sampler and the group 3 of the views that have
/// no scene copy (mirror, viewports; `Globals::water_t` y = 0 so it isn't read).
struct WaterGpu {
    modules: [wgpu::ShaderModule; 2],
    parts: WaterParts,
    /// a 1x1x1 stand-in for the fog volume where there is none (never sampled: only a volumetric view reads it)
    no_fog: wgpu::TextureView,
    dummy: wgpu::BindGroup,
    film_state: RefCell<FilmState>,
}

/// REMASTER water: what every view's group 3 binds besides its scene copy, depth and fog volume
struct WaterParts {
    normal: wgpu::TextureView,
    foam: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// REMASTER rain (#201 phase 4): the tyre tracks in the wet road's water film, R8 `FILM_SIZE` squared round the
    /// camera (group 3 binding 6 of every view, the mirror's too), and its state (`Gpu::film_pass`)
    film: wgpu::TextureView,
    /// REMASTER FFT waves (#682): the oceans' wave array (binding 13, updated by `OceanFft::update` in `Gpu::draw`) and
    /// its repeating sampler (binding 14)
    ocean: crate::ocean_fft::OceanFft,
    repeat: wgpu::Sampler,
}

/// REMASTER water: the copy of the opaque scene the water pass reads, and its group 3
struct WaterTargets {
    src: wgpu::Texture,
    bind: wgpu::BindGroup,
}

/// REMASTER grass trail: when the trail texture was last relaxed (sim seconds; None = never,
/// the texture is clear) and the fraction of an R8 step not yet applied.
#[derive(Default)]
struct TrailState {
    time: Option<f32>,
    carry: f32,
}

/// REMASTER grass trail (trail.wgsl): the relax (full-texture subtract) and stamp (footprint
/// quads, max blend) pipelines into the R8 trail, and their uniform (the map transform, the step).
struct TrailGpu {
    relax: wgpu::RenderPipeline,
    stamp: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    /// REMASTER rain (#201 phase 4): the tyre film's capsule stamps (`vs_film` / `fs_film`) and its own uniform (the
    /// relax pipeline is shared)
    film_stamp: wgpu::RenderPipeline,
    film_uniform: wgpu::Buffer,
    film_bind: wgpu::BindGroup,
}

/// REMASTER rain (#201 phase 4): the tyre-film window's state (as `TrailState`): when it was last relaxed, the part of
/// an R8 step not yet applied, and its centre (view-space xz; None = never drawn)
#[derive(Default)]
struct FilmState {
    time: Option<f32>,
    carry: f32,
    centre: Option<Vec2>,
}

/// REMASTER Ultra grass blades (grass.wgsl, 18-grass.md "Ultra", Gitea #31): the placement
/// compute pipeline, the draw pipelines per target ([hdr][sample count], built on first use),
/// the blade records (`ULTRA_MAX_BLADES` x 32 bytes), the indirect draw args the placement
/// counts into, and the draw's group 3 over the records. Built once, on the first Ultra frame.
struct BladeGpu {
    compute: wgpu::ComputePipeline,
    /// per [the car shadows' factor target (#690)][hdr][log2 samples]
    draw: [[[OnceCell<wgpu::RenderPipeline>; 5]; 2]; 2],
    records: wgpu::Buffer,
    args: wgpu::Buffer,
    read_bind: wgpu::BindGroup,
}

/// REMASTER rain streaks (rain.wgsl, #201 phase 3): the shader module (shader.wgsl plus rain.wgsl, the Remaster layout) and
/// the draw pipelines per target ([hdr][sample count], built on first use).
struct RainGpu {
    module: wgpu::ShaderModule,
    draw: [[OnceCell<wgpu::RenderPipeline>; 5]; 2],
    /// the spray drops' streaks (#201 phase 4b, spray.wgsl `fs_spray`), per [HDR][log2 samples]
    spray: [[OnceCell<wgpu::RenderPipeline>; 5]; 2],
}

/// REMASTER soft particles (#201 phase 4, soft.wgsl): the shader per depth kind [single, multisampled] (its group 3 and
/// layout are `PipeSrc::soft_groups` / `soft_layouts`); the smoke pipeline per [HDR][log2 samples].
struct SoftGpu {
    modules: [wgpu::ShaderModule; 2],
    draw: [[OnceCell<wgpu::RenderPipeline>; 5]; 2],
    /// REMASTER lighthouse beams (#676, beam.wgsl `fs_beam`), per [HDR][log2 samples]
    beam: [[OnceCell<wgpu::RenderPipeline>; 5]; 2],
}

/// #596 REMASTER: what a `Gpu::warm_race` worker built: the water resources and the grass module when they were
/// missing, and the scene sets as (HDR target, samples, pipelines); #597 the Dynamic sky's clouds, the post and
/// ambient occlusion pipelines when the view uses them, and the lens-flare visibility pass, when they were missing.
struct RaceWarmed {
    water: Option<WaterGpu>,
    grass: Option<wgpu::ShaderModule>,
    cumulus: Option<crate::cumulus::Cumulus>,
    post: Option<Post>,
    ssao: Option<Ssao>,
    /// the lens-flare visibility pass for the main view's depth kind (multisampled)
    flare: Option<(bool, (wgpu::BindGroupLayout, wgpu::ComputePipeline))>,
    /// (HDR target, samples, with the car shadows' factor target (#690), pipelines)
    sets: Vec<(bool, u32, bool, Pipes)>,
    ms: f32,
}

/// The scene pipelines of one mode and sample count (09-remaster I3).
struct Pipes {
    tri: wgpu::RenderPipeline,
    /// REMASTER water surface (`vs_water` / `fs_water`); None in Classic
    water: Option<wgpu::RenderPipeline>,
    /// REMASTER rain (#201 phase 2): the wet road (`vs_remaster` / `fs_wet`); None in Classic
    wet: Option<wgpu::RenderPipeline>,
    /// REMASTER glass reflections (#626 phase 3, glass_ssr.wgsl `vs_remaster` / `fs_glass_ssr`): the glass triangles
    /// again over the opaque scene, depth LessEqual without writing it, no blending; None in Classic
    glass_ssr: Option<wgpu::RenderPipeline>,
    /// REMASTER see-through glass (#694 phase 2, `Pass::GlassSee`): without and with the light split stream; None in
    /// Classic and in the sets that never draw it (the velocity blur's `shade` set, the menu car preview's)
    glass_see: Option<[wgpu::RenderPipeline; 2]>,
    /// REMASTER see-through glass (#694 phase 2, `Pass::GlassDepth`); None as `glass_see`
    glass_depth: Option<wgpu::RenderPipeline>,
    /// REMASTER grass shells (`vs_grass` / `fs_grass`); None in Classic
    grass: Option<wgpu::RenderPipeline>,
    tri_mirror: wgpu::RenderPipeline,
    /// REMASTER light split (#444 phase 2): `tri` / `tri_mirror` with the world's second stream (`vs_remaster_world`);
    /// None in Classic
    tri_split: Option<[wgpu::RenderPipeline; 2]>,
    line: wgpu::RenderPipeline,
    /// DEBUG wire styles (`vs_flat` / `fs_flat`)
    wire: wgpu::RenderPipeline,
    wire_fill: wgpu::RenderPipeline,
    wire_xray: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    sky_cube: wgpu::RenderPipeline,
    /// REMASTER only
    sky_dome: Option<wgpu::RenderPipeline>,
    sky_cube_dome: Option<wgpu::RenderPipeline>,
    sky_dynamic: Option<wgpu::RenderPipeline>,
    /// CHEAT the cloud-ceiling sky of lemmy / ace (#316) and ramlosa / h2o (#317), both modes
    hell_sky: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    /// REMASTER detailed skid marks (`vs_skid` / `fs_skid`); None in Classic
    skid: Option<wgpu::RenderPipeline>,
    /// CLASSIC flat skid marks (`fs_skid_flat`)
    skid_flat: wgpu::RenderPipeline,
    /// CHEAT tribute to tron, REMASTER Neon grid (#320): the light walls; None in Classic
    light_wall: Option<wgpu::RenderPipeline>,
    /// REMASTER spoke blur discs (#77 phase 2); None in Classic
    wheel_disc: Option<wgpu::RenderPipeline>,
    halo: wgpu::RenderPipeline,
    smoke: wgpu::RenderPipeline,
    spark: wgpu::RenderPipeline,
    /// DEBUG: line list without depth test (`Frame::debug_xray`)
    xray: wgpu::RenderPipeline,
    xray_solid: wgpu::RenderPipeline,
    holo: wgpu::RenderPipeline,
    holo_fill: wgpu::RenderPipeline,
    ghost: Option<wgpu::RenderPipeline>,
    /// CLASSIC far silhouettes (#460), plain and mirrored; None in Remaster
    far: Option<[wgpu::RenderPipeline; 2]>,
    /// CLASSIC Glenz's Phong pass (#549, `Pass::Glenz`), plain and mirrored; None in Remaster
    glenz: Option<[wgpu::RenderPipeline; 2]>,
    /// CLASSIC MotionBlur's frame blend: single-target even in a `shade` set (#690), which is drawn only with the velocity
    /// blur, never with this
    blur: wgpu::RenderPipeline,
}

/// What `Gpu::view_fx` reads of a frame: the main view, the wireframe on, a hologram pass, a cine depth of field, rain
/// drops on the lens, TAA's jitter.
#[derive(Clone, Copy)]
struct FxIn {
    main: bool,
    wire: bool,
    hologram: bool,
    dof: bool,
    lens: bool,
    taa: bool,
}

/// REMASTER `Gpu::view_fx`: the post effects a view draws (`targets`' key), the render size (SSAA) and the wet road's look.
struct ViewFx {
    vblur: bool,
    ssao: bool,
    water_fx: bool,
    wet_fx: bool,
    /// REMASTER glass (#626 phase 3, #694 phase 2): the glass pass over the scene copy is drawn, for the screen-space
    /// reflections (Glass = SSR) or the see-through panes
    glass_fx: bool,
    /// REMASTER see-through glass (#694 phase 2): the view draws the see-through panes in that pass (the shader's
    /// `g.glass_n.z`: the opaque pass leaves them out)
    glass_see: bool,
    rain: Option<crate::weather::WeatherLook>,
    dof: bool,
    lens_fx: bool,
    post: bool,
    render: wgpu::Extent3d,
    motion: bool,
    keep_depth: bool,
    hdr: bool,
    fogvol: bool,
    post_aa: PostAaKind,
}

/// REMASTER render targets of the main view, rebuilt when the size or options change.
struct Targets {
    /// output size, render size (SSAA), samples, post pass, HDR, velocity blur, ambient occlusion,
    /// volumetric fog, FXAA, water, depth of field
    key: (wgpu::Extent3d, wgpu::Extent3d, u32, bool, bool, bool, bool, bool, PostAaKind, bool, bool),
    /// multisampled colour and depth (MSAA on; the depth can be sampled with velocity blur)
    msaa: Option<(wgpu::TextureView, wgpu::TextureView)>,
    /// velocity blur without MSAA: a depth that can be sampled (the caller's can't)
    depth: Option<wgpu::TextureView>,
    vblur: Option<VelTargets>,
    ssao: Option<SsaoTargets>,
    /// REMASTER volumetric fog: the apply pass's bind group over the scene's depth
    vol: Option<wgpu::BindGroup>,
    /// the resolved scene before the post pass (`HDR` or the swapchain format): texture,
    /// view, post bind group
    scene: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    /// SSAA: the scene at the render size, with the bind group of the downsample into `scene`
    hi: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    /// post AA: the tonemapped image the post pass writes instead of the surface, with the bind
    /// group of the AA pass that reads it (13.3 A3)
    ldr: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    /// SMAA: the edge and weight targets with the bind groups of its three passes
    smaa: Option<SmaaTargets>,
    /// TAA: the two history images with their passes' bind groups
    taa: Option<TaaTargets>,
    /// HDR bloom chain: one view per mip, and per mip the bind groups of its downsample
    /// (reads the scene or the mip above) and upsample (reads the mip below) passes
    bloom: Option<(Vec<wgpu::TextureView>, Vec<wgpu::BindGroup>, Vec<wgpu::BindGroup>)>,
    /// REMASTER water: the scene copy and the water pass's group 3
    water: Option<WaterTargets>,
    /// REMASTER cine depth of field (#421): the colour + CoC target and the two passes' bind groups
    dof: Option<DofTargets>,
    /// REMASTER soft particles (#201 phase 4): group 3 of `fs_smoke_soft` over the scene's depth (`msaa` or `depth`)
    soft: OnceCell<wgpu::BindGroup>,
    /// REMASTER rain camera droplets (#201 phase 6b): built on the first frame with a wet lens
    lens: OnceCell<LensTargets>,
}

/// REMASTER rain camera droplets (#201 phases 6b, 6c): the scene in `LENS_LEVELS` mips from half size down (what the drops
/// on the lens show, upside down in miniature: lens.wgsl picks the mip of the miniature's scale), each filled by the
/// bloom's plain 13-tap downsample from the one above (the first from the scene), and the drops' bind group that reads them.
struct LensTargets {
    mips: Vec<wgpu::TextureView>,
    down: Vec<wgpu::BindGroup>,
    bind: wgpu::BindGroup,
}

/// REMASTER rain camera droplets (#201 phase 6b): the mips of `LensTargets` (half size to 1/128) [design choice]
const LENS_LEVELS: u32 = 7;

/// REMASTER rain camera droplets (#201 phase 6c): lens.wgsl's pipelines (alpha-blended instanced quads, one per drop, into the
/// post pass's scene: `hdr` for an HDR scene, `ldr` for one in the window's format), its bind group layout (0 the uniform:
/// the scene's size in pixels; 1 the `LensTargets` mips; 2 a trilinear clamp sampler) and the uniform.
struct LensGpu {
    hdr: wgpu::RenderPipeline,
    ldr: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

/// REMASTER cine depth of field (dof.wgsl, #421): the CoC pre-pass per depth kind (into `HDR`), the gather per scene
/// format (0: the swapchain's, 1: `HDR`).
struct DofPipes {
    coc_layouts: [wgpu::BindGroupLayout; 2],
    gather_layout: wgpu::BindGroupLayout,
    coc: [wgpu::RenderPipeline; 2],
    gather: [wgpu::RenderPipeline; 2],
    uniform: wgpu::Buffer,
}

/// REMASTER cine depth of field (#421): the colour + CoC target at the render size, the bind group of the pre-pass (the
/// scene and its depth) and of the gather (that target)
struct DofTargets {
    src: wgpu::TextureView,
    coc: wgpu::BindGroup,
    gather: wgpu::BindGroup,
}

/// What a view keeps between frames: its size-keyed targets (TAA history included), the motion
/// blur history and the last view matrices, and the TAA jitter index. One per window.
#[derive(Default)]
struct ViewState {
    targets: Option<Targets>,
    history: Option<History>,
    prev_view: Option<PrevView>,
    taa_frame: u32,
}

/// REMASTER TAA targets (taa.wgsl): two history images at the output size in the scene's format,
/// ping-ponged; `read` is the newest.
struct TaaTargets {
    hist: [wgpu::TextureView; 2],
    /// per history image: the resolve reading it (and the scene), the sharpen reading it
    resolve: [wgpu::BindGroup; 2],
    sharpen: [wgpu::BindGroup; 2],
    read: Cell<usize>,
    /// the history holds the previous frame of this view (cleared on a cut or when TAA was off)
    valid: Cell<bool>,
}

/// REMASTER TAA (taa.wgsl): the resolve and sharpen pipelines per scene format (swapchain, `HDR`).
struct Taa {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    resolve: [wgpu::RenderPipeline; 2],
    sharpen: [wgpu::RenderPipeline; 2],
}

/// REMASTER SMAA targets (smaa.wgsl): edges (RG8) and blend weights (RGBA8) at the output size.
struct SmaaTargets {
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    /// each pass reads the tonemapped image, plus the target before it; the other bindings
    /// of the shared layout get a texture that is not written in that pass
    edges_bind: wgpu::BindGroup,
    weights_bind: wgpu::BindGroup,
    blend_bind: wgpu::BindGroup,
}

/// REMASTER velocity blur targets: a copy of the scene to read from, the cars' velocity and
/// its depth, the blur pass's bind group.
struct VelTargets {
    src: wgpu::Texture,
    vel: wgpu::TextureView,
    vel_depth: wgpu::TextureView,
    bind: wgpu::BindGroup,
    /// every pixel's blur vector, depth and shadow factor (`fs_motion`), and the bind group of
    /// the pass that writes it (a dummy where `bind` has the target)
    motion: wgpu::TextureView,
    pre: wgpu::BindGroup,
    /// REMASTER (#690): the car shadows' factor (`SHADE`), the main pass's second target up to its split when the view has
    /// car shadows (`Gpu::draw`'s `shade_on`), read by `fs_motion`; under MSAA drawn into `shade_ms` and resolved here
    shade: wgpu::TextureView,
    shade_ms: Option<wgpu::TextureView>,
}

/// REMASTER velocity motion blur (vblur.wgsl, 09-remaster 9.17) [design choice].
struct VelBlur {
    /// the cars' velocity pass and its (current, previous) matrices per car slot
    vel_pipe: wgpu::RenderPipeline,
    vel_bind: wgpu::BindGroup,
    cars: wgpu::Buffer,
    /// per depth kind (single-sampled, MSAA)
    shaders: [wgpu::ShaderModule; 2],
    layouts: [wgpu::BindGroupLayout; 2],
    /// per depth kind and output format (swapchain, `HDR`)
    pipes: [[OnceCell<wgpu::RenderPipeline>; 2]; 2],
    /// the motion pass (`fs_motion`, always into `HDR`) per depth kind, and the 1x1 view that
    /// stands in for its target in its own bind group
    motion_pipes: [OnceCell<wgpu::RenderPipeline>; 2],
    motion_dummy: wgpu::TextureView,
    /// the sparks drawn over the blurred scene, same indices
    spark_pipes: [[OnceCell<wgpu::RenderPipeline>; 2]; 2],
    /// the Time Attack hologram drawn over the blurred scene (shell, edges) per output format
    holo_pipes: [OnceCell<[wgpu::RenderPipeline; 2]>; 2],
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

/// REMASTER velocity blur: the previous main view (camera, view-projection, car matrices by mesh).
#[derive(Clone)]
struct PrevView {
    view_proj: Mat4,
    pos: Vec3,
    fwd: Vec3,
    cars: std::collections::HashMap<usize, Mat4>,
    /// `Frame::props` as drawn (mesh, model), by index
    props: Vec<(usize, Mat4)>,
    /// REMASTER (#719): the hologram podium emblem's pieces' models (`EmblemFrame::motion`, by index)
    emblem: Vec<Mat4>,
}

/// REMASTER velocity blur: a saved `PrevView` (`Gpu::motion_history`).
pub struct MotionHistory(Option<PrevView>);

/// REMASTER velocity blur: how the car shadows move with their cars.
#[derive(Clone, Copy)]
enum VelShadow {
    None,
    /// real shadows from the shadow map: the main pass drew their factor (#690, `VelTargets::shade`)
    Map,
    /// the original's projected shadows
    Projected,
}

/// REMASTER velocity blur: the matrix that drops a point straight down onto the plane
/// y = a x + b z + c fitted (least squares) through the wheel hubs lowered by `VEL_WHEEL_R`.
/// `None` without three hubs.
fn ground_flatten(hubs: &[Vec3]) -> Option<Mat4> {
    if hubs.len() < 3 {
        return None;
    }
    let mid = hubs.iter().sum::<Vec3>() / hubs.len() as f32;
    let (mut xx, mut xz, mut zz, mut xy, mut zy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in hubs {
        let d = *p - mid;
        (xx, xz, zz, xy, zy) = (xx + d.x * d.x, xz + d.x * d.z, zz + d.z * d.z, xy + d.x * d.y, zy + d.z * d.y);
    }
    let det = xx * zz - xz * xz;
    let (a, b) = if det.abs() > 1e-4 { ((xy * zz - zy * xz) / det, (zy * xx - xy * xz) / det) } else { (0.0, 0.0) };
    let c = mid.y - VEL_WHEEL_R.get() - a * mid.x - b * mid.z;
    Some(Mat4::from_cols(Vec4::new(1.0, a, 0.0, 0.0), Vec4::ZERO, Vec4::new(0.0, b, 1.0, 0.0), Vec4::new(0.0, c, 0.0, 1.0)))
}

/// REMASTER velocity blur: draws in the velocity pass (cars, projected shadows, moving props).
const VEL_MAX: usize = 128;
/// Added to the ghost's mesh indices in the velocity pass (a multiple of `CAR_MESHES`, above any mesh).
const VEL_GHOST_KEY: usize = CAR_MESHES * 1_000_000;
// Wheel radius under the wheel hubs for the shadow footprint's ground plane, m [APPROX].
motor_tune::tunable! {
    /// Wheel radius under the wheel hubs for the shadow footprint's ground plane [APPROX].
    /// range: 0.1..1
    /// unit: m
    /// area: Graphics/View
    VEL_WHEEL_R: f32 = 0.33;
}

/// REMASTER post pass (post.wgsl): HDR tonemap and bloom composite, colour grade.
struct Post {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    /// bound as the bloom texture when there is none
    no_bloom: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

/// REMASTER SSAA: the most pixels the scene is drawn with (16x of a 1280x800 window asks for
/// 16.4 M, of a 4K window for 133 M, which clamps; the colour, depth and velocity targets take
/// about 1.2 GB at 80 M) [design choice].
const SSAA_MAX_PIXELS: f64 = 80e6;

/// REMASTER anti-aliasing passes (aa.wgsl, 13-antialiasing.md): the SSAA downsample and FXAA.
struct Aa {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// the output size in pixels
    uniform: wgpu::Buffer,
    /// downsample into the swapchain format or `HDR`
    down: [wgpu::RenderPipeline; 2],
    /// FXAA 3.11 (swapchain format in and out)
    fxaa: wgpu::RenderPipeline,
}

/// REMASTER SMAA 1x (smaa.wgsl): the edge, weight and blend pipelines.
struct Smaa {
    layout: wgpu::BindGroupLayout,
    /// edge threshold and search length
    uniform: wgpu::Buffer,
    edges: wgpu::RenderPipeline,
    weights: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
}

/// REMASTER: the sharp HUD's pipeline and bind group (UI atlas + field atlas), the same
/// pipeline for the glow target, and the field atlas for other bind groups
struct UiSharp {
    pipe: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    glow_pipe: wgpu::RenderPipeline,
    fields: wgpu::TextureView,
}

/// REMASTER smooth glow (glow.wgsl): sources at half size, a gaussian blur, added over the
/// target. The two half-size targets are made on first use and kept.
struct Glow {
    blur: wgpu::RenderPipeline,
    comp: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    targets: RefCell<Option<GlowTargets>>,
}

/// REMASTER frosted hologram (#296, `Gpu::draw_hologram_frosted`): the composite pipeline
/// (holofrost.wgsl), its group 3, and the window-size sharp copy plus two half-size blur targets
/// for one window size (remade when it changes).
struct HoloFrost {
    pipe: wgpu::RenderPipeline,
    group: wgpu::BindGroupLayout,
    targets: RefCell<Option<FrostTargets>>,
}

/// the frosted hologram's window size, its sharp target (colour format), two half-size `HDR`
/// targets, and the composite's group 3 (sharp, the blurred one, the glow's sampler)
type FrostTargets = ((u32, u32), wgpu::TextureView, [wgpu::TextureView; 2], wgpu::BindGroup);

/// REMASTER frosted scene (#300, `Gpu::draw_scene_frosted`): the composite pipeline
/// (scenefrost.wgsl) and, for one window size, the sharp copy and two half-size blur targets.
/// REMASTER menu car preview: the multisample count of its offscreen frame [design choice]
const STUDIO_MSAA: u32 = 4;

/// REMASTER menu car preview: the premultiplied composite of its resolved frame over the window, and that
/// frame's texture view and bind group (window size of the rectangle it covers).
struct StudioAa {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    frame: RefCell<Option<StudioFrame>>,
}

/// the offscreen frame's size, view and bind group
type StudioFrame = ((u32, u32), wgpu::TextureView, wgpu::BindGroup);

/// CHEAT ramlosa / h2o (#317, `Gpu::draw_underwater`): the wobble pass's pipeline (underwater.wgsl) and, for one window
/// size, the copy the scene is drawn into.
struct UnderwaterGpu {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    copy: RefCell<Option<((u32, u32), wgpu::TextureView)>>,
}

struct SceneFrostGpu {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    targets: RefCell<Option<SceneFrostTargets>>,
}

/// the frosted scene's window size, its sharp copy (colour format) and two half-size `HDR` blur targets
type SceneFrostTargets = ((u32, u32), wgpu::TextureView, [wgpu::TextureView; 2]);

/// the glow's half-size size and its two ping-pong targets
type GlowTargets = ((u32, u32), [wgpu::TextureView; 2]);

// the glow's blur radius (gaussian sigma, canvas px) and the gain of the added light
motor_tune::tunable! {
    /// Glow blur radius (gaussian sigma, canvas pixels).
    /// range: 0.5..32
    /// unit: px
    /// area: Graphics/Post
    GLOW_SIGMA: f32 = 4.0;
    /// Gain of the glow light added to the canvas.
    /// range: 0..4
    /// area: Graphics/Post
    GLOW_COMPOSITE: f32 = 1.0;
}

/// REMASTER bloom (bloom.wgsl): a dual-filter chain, 13-tap downsamples (the first with a
/// soft threshold and Karis average) then additive tent upsamples [design choice].
struct Bloom {
    first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
}

/// REMASTER ambient occlusion (ssao.wgsl, 09-remaster 9.28) [design choice]: GTAO at half size,
/// a depth-aware blur and a multiply over the scene.
struct Ssao {
    /// one shader per depth kind (single-sampled, MSAA)
    shaders: [wgpu::ShaderModule; 2],
    gtao_layouts: [wgpu::BindGroupLayout; 2],
    gtao: [wgpu::RenderPipeline; 2],
    blur_layout: wgpu::BindGroupLayout,
    blur_h: wgpu::RenderPipeline,
    blur_v: wgpu::RenderPipeline,
    apply_layout: wgpu::BindGroupLayout,
    /// per sample count (log2) and output (swapchain, `HDR`)
    apply: [[OnceCell<wgpu::RenderPipeline>; 2]; 5],
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

/// REMASTER ambient occlusion targets of the main view: two half-size (visibility, linear depth)
/// textures (A: GTAO, then the vertical blur; B: the horizontal blur) and each pass's bind group.
struct SsaoTargets {
    a: wgpu::TextureView,
    b: wgpu::TextureView,
    gtao: wgpu::BindGroup,
    blur_h: wgpu::BindGroup,
    blur_v: wgpu::BindGroup,
    apply: wgpu::BindGroup,
    /// (#742) the traced pass's group 2 (`Rt::ao_groups`: the uniform and the depth); None without ray tracing
    rt: Option<wgpu::BindGroup>,
}

/// REMASTER, Enhanced car paint: a small cube map of the surroundings, redrawn every frame around the
/// followed car [design choice]. Linear HDR light (`HDR`, drawn with `LINEAR_FLAG`): the sun and the
/// lamps keep their real brightness, the paint shaders decode it (`env_gamma`).
struct EnvProbe {
    /// one render view per cube face (+X -X +Y -Y +Z -Z)
    faces: Vec<wgpu::TextureView>,
    cube: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// 1x1 stand-in bound while the probe itself is the render target
    dummy: wgpu::TextureView,
    /// the cube itself (DEBUG `Gpu::env_cube` reads it back)
    tex: wgpu::Texture,
}

/// Probe face size in pixels and its far plane in metres [design choice].
const PROBE_SIZE: u32 = 128;
motor_tune::tunable! {
    /// Far plane of the env probe faces.
    /// range: 50..2000
    /// unit: m
    /// area: Graphics/View
    PROBE_FAR: f32 = 400.0;
}

impl EnvProbe {
    fn new(d: &wgpu::Device) -> Self {
        let cube_tex = |size, label| {
            d.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let cube_view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
        let tex = cube_tex(PROBE_SIZE, "env probe");
        let faces = (0..6)
            .map(|i| {
                tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let depth = d
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("env probe depth"),
                size: wgpu::Extent3d { width: PROBE_SIZE, height: PROBE_SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        EnvProbe { faces, cube: cube_view(&tex), depth, dummy: cube_view(&cube_tex(1, "env dummy")), tex }
    }

    /// Face cameras in wgpu's cube order. A cube lookup is left-handed, so the faces are drawn
    /// with x flipped (the mirrored mesh pipeline); the up vectors make the face images line
    /// up with `textureSample(cube, r)` for the world-space direction r.
    fn face_views(centre: Vec3) -> [(Mat4, Vec3); 6] {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        [(x, y), (-x, y), (y, -z), (-y, z), (z, y), (-z, y)].map(|(f, up)| (glam::camera::rh::view::look_to_mat4(centre, f, up), f))
    }
}

/// The group 0 bind groups of a scene (`Gpu::global_binds`).
struct GlobalBinds {
    bind: wgpu::BindGroup,
    car_binds: Vec<wgpu::BindGroup>,
    prop_bind: wgpu::BindGroup,
    probe_bind: wgpu::BindGroup,
    probe_car_binds: Vec<wgpu::BindGroup>,
    probe_prop_bind: wgpu::BindGroup,
}

/// REMASTER local light (#83): the probe volume on the GPU (probes.rs `Packed`, shader.wgsl
/// `local_ambient`).
struct LocalLightGpu {
    index: wgpu::TextureView,
    atlas: wgpu::TextureView,
    /// the sun's share per probe (#192), the atlas layout of one channel
    sun: wgpu::TextureView,
    /// the brick coordinates of the index's low corner; None = the 1x1x1 dummies
    origin: Option<[i32; 3]>,
    /// when a volume baked in the background was uploaded (it fades in, `LOCAL_FADE`); None =
    /// shown at full strength
    shown: Option<std::time::Instant>,
}

struct GpuScene {
    tris: wgpu::Buffer,
    n_tris: u32,
    /// REMASTER light split (#444 phase 2): `tris`' second stream (`split_buffer`); None when the track has no split
    tris_split: Option<wgpu::Buffer>,
    /// REMASTER light split (#444 phase 3 stage B, `split_mean_gain`): the world corners' mean directional and lamp share
    /// (luminance, over all corners) and the share of corners that have shares
    split_mean: [f32; 3],
    /// REMASTER local lights (#444 phase 4, `tint_balance`): the world's white balance for `world_tint`
    tint_bal: [f32; 3],
    /// REMASTER street-lamp pools (#444 phase 4 stage C, `world_pools`): the track's positive MYW lights and their formula
    /// (`lightsplit::Split::pools`); empty when the world has no shares
    pools: (Vec<crate::lightsplit::Pool>, usize),
    /// the world's axis-aligned box (min, max): the sun shafts' caster depth range
    world_box: (Vec3, Vec3),
    /// REMASTER world fill (`Scene::fill`); None when there is none
    fill: Option<(wgpu::Buffer, u32)>,
    /// the fill's box (#725: a cliff may stand above or outside the world's own box): joins `world_box` as the depth
    /// range of the sun's casters (`draw_cascades`, `draw_shaft_map`), which draw the fill
    fill_bounds: Option<(Vec3, Vec3)>,
    /// REMASTER light split (#444 phase 3): the fill's second stream (`fill_split_buffer`); None without shares
    fill_split: Option<wgpu::Buffer>,
    /// REMASTER clouds (`Scene::clouds`, #470), packed into the globals per frame
    clouds: Vec<crate::procgen::fill::Cloud>,
    /// REMASTER cover boxes (#649): the fill's `Piece cover` overrides of the shelter test (`pack_covers`)
    covers: Vec<crate::procgen::fill::Cover>,
    /// REMASTER cover boxes (#649 phase 2, `caster_buffer`): the casting ones, drawn into the sun shadow cascades alone
    casters: Option<Casters>,
    /// REMASTER water surface (`Scene::water`) and the world without the triangles tagged as water
    water: Option<(wgpu::Buffer, u32)>,
    /// REMASTER rain (#201 phase 2): the wet road (`Scene::wet_road`, wet.wgsl); None in a dry race
    wet_road: Option<(wgpu::Buffer, u32)>,
    /// REMASTER hide boxes (#699): the wet road without the hidden objects, for the world fill (`Scene::wet_cut`): None when
    /// the hide leaves it as it is, Some(None) when none of it is left
    wet_cut: Option<Option<(wgpu::Buffer, u32)>>,
    /// #201 phase 4e: `Scene::wet_lap` (the lap its road coordinates span; `Globals::weather` w)
    wet_lap: f32,
    tris_dry: Option<GpuWorld>,
    /// REMASTER the world with the water texture but with the tree models (water off, trees on); None
    /// without trees
    tris_trees: Option<GpuWorld>,
    /// REMASTER hide boxes (#687 phase 2): the world without the hidden objects (`cut_worlds`), water off / on, drawn with
    /// the world fill; None when nothing is hidden. `water_src` = the water's hidden triangles and bed the last `set_water`
    /// (or the load) cut with, so `set_fill_hide` cuts the water variant again without a new water mesh.
    tris_cut: Option<GpuWorld>,
    tris_dry_cut: Option<GpuWorld>,
    water_src: (Vec<bool>, Vec<Vertex>, Vec<[u8; 4]>),
    /// REMASTER hide boxes (#687 phase 2): the original's lamp halos, lights and pools they take away (`hide_lights`)
    hide: HideLights,
    water_params: Vec<[[f32; 4]; crate::procgen::water::ROWS]>,
    /// REMASTER glass curtain walls (#626): `Scene::glass_params`, `Scene::glass_layer`
    glass_params: Vec<[[f32; 4]; crate::procgen::glass::ROWS]>,
    glass_layer: Option<usize>,
    /// REMASTER glass (#626 phase 3): the world's and the fill's glass triangles, drawn again by the screen-space
    /// reflection pass (`glass_buffer`); None without glass
    glass_tris: Option<(wgpu::Buffer, u32)>,
    glass_fill: Option<(wgpu::Buffer, u32)>,
    /// REMASTER see-through glass (#694 phase 2): the world's and the fill's triangles of the frameless styles with
    /// `GlassSee` above 0, drawn again by the see-through pass and its depth pass (`glass_see_world`, `glass_see_fill`);
    /// None without any
    glass_see: Option<GlassSee>,
    glass_see_fill: Option<GlassSee>,
    /// REMASTER hide boxes (#699): the world's glass without the hidden objects, for the world fill (`glass_cuts`): None
    /// when the hide leaves that glass as it is, Some(None) when none of it is left
    glass_cut: Option<Option<(wgpu::Buffer, u32)>>,
    glass_see_cut: Option<Option<GlassSee>>,
    /// REMASTER grass shells (`Scene::grass`) and their bodies' parameters
    grass: Option<(wgpu::Buffer, u32)>,
    /// REMASTER light split (#444 phase 3): the grass's second stream (`grass_split_buffer`), with `grass`
    grass_split: Option<wgpu::Buffer>,
    grass_params: Vec<[[f32; 4]; crate::procgen::grass::ROWS]>,
    /// the edge map's group 3 (a 1x1 zero without one) and, with one, its transform and cap
    grass_bind: wgpu::BindGroup,
    grass_edge: Option<([f32; 4], f32)>,
    /// REMASTER grass trail (#158): the R8 "pressed how recently" map over the edge map's
    /// rectangle (binding 2 of `grass_bind`; None without grass) and the decay state
    grass_trail: Option<(wgpu::Texture, wgpu::TextureView)>,
    trail: RefCell<TrailState>,
    /// REMASTER Ultra grass blades: the placement pass's group 1 over this scene's grass
    /// vertices (built on the first Ultra frame, `Gpu::blade_pass`; None again after `set_grass`)
    blade_bind: RefCell<Option<wgpu::BindGroup>>,
    /// REMASTER hide boxes (#699): the grass without the hidden objects, for the world fill (`Scene::grass_cut`); None when
    /// the hide touches no grass. Read through `grass`
    grass_cut: Option<GrassCut>,
    lines: wgpu::Buffer,
    n_lines: u32,
    bind: wgpu::BindGroup,
    /// (vertex buffer, vertex count) per car mesh
    cars: Vec<(wgpu::Buffer, u32)>,
    /// REMASTER the same for `Scene::remaster_cars` (None: draw the original); read through `car`
    remaster_cars: Vec<Option<(wgpu::Buffer, u32)>>,
    /// REMASTER spoke blur discs (#77 phase 2, `Scene::wheel_discs`) per car mesh; None: none
    wheel_discs: Vec<Option<(wgpu::Buffer, u32)>>,
    /// REMASTER (#530): `Scene::remaster_drop`, per car; applied by `lowered`
    remaster_drop: Vec<f32>,
    /// CLASSIC body levels OBJ1, OBJ2, OBJ3 per car (`Scene::car_lods`; None: draw OBJ0)
    car_lods: Vec<[Option<(wgpu::Buffer, u32)>; 3]>,
    car_binds: Vec<wgpu::BindGroup>,
    prop_bind: wgpu::BindGroup,
    /// the same with the dummy env cube, for drawing into the probe
    probe_bind: wgpu::BindGroup,
    probe_car_binds: Vec<wgpu::BindGroup>,
    probe_prop_bind: wgpu::BindGroup,
    /// the textures of the group 0 bind groups (layers, sky band, sky dome, texture pack, its night glow #669): kept to rebuild
    /// them when the local light is baked
    views: [wgpu::TextureView; 5],
    /// REMASTER texture pack: the layer ids per base layer (`pack_ids` in the shader)
    pack_map: wgpu::Buffer,
    /// REMASTER local light (#83): the probe volume (dummies until baked)
    local: LocalLightGpu,
    /// scene object meshes (object-local view space), skinned on the CPU each frame
    props: Vec<Vec<Vertex>>,
    look: Look,
    point_lights: PointLights,
    world_halos: Vec<HaloInst>,
    /// the original's lamps (`Scene::lamps`), then from `fill_from` on the world fill's planted lamp posts (#673); read
    /// through `lamps`
    lamps: Vec<LampLight>,
    fill_from: usize,
    /// REMASTER the planted lamps' head halos (#673), drawn at night with the world fill
    lamp_halos: Vec<HaloInst>,
    /// REMASTER lighthouse lanterns (#676, `Scene::beacons`)
    beacons: Vec<crate::scene::Beacon>,
    car_halos: Vec<Vec<HaloInst>>,
    /// REMASTER the halos of the generated bodies (empty: the original's); read through `halos`
    remaster_car_halos: Vec<Vec<HaloInst>>,
    prop_halos: Vec<Vec<HaloInst>>,
    /// REMASTER the scene objects' headlamps (`PROP_HEADLAMPS`)
    prop_lamps: Vec<PropLamps>,
    /// REMASTER (#756) per scene-object mesh: an added scene's (`Scene::prop_extra`), drawn only with the World fill
    prop_extra: Vec<bool>,
    /// REMASTER (#757) per scene-object mesh: its part in a rigged model's swap (`Scene::prop_swap`)
    prop_swap: Vec<crate::scene::PropSwap>,
    fx: crate::scene::FxLayers,
    /// sky image size in pixels (0 x 0 when the track has none)
    sky_size: (u32, u32),
    /// REMASTER sky dome: the sun's azimuth and elevation in the track's HDRI (None: the track has none)
    dome: Option<crate::sky::Dome>,
    /// REMASTER the HDRI texture (or its 1x1 stand-in): `views[2]` is a view of it or of the Dynamic capture (`dome_bound`)
    hdri_tex: wgpu::Texture,
    /// REMASTER rain sky (#639): the file `hdri_tex` holds (`sky::Hdri::path`; None: the stand-in)
    hdri_path: Option<std::path::PathBuf>,
    /// REMASTER which dome group 0 binding 5 holds (`Gpu::update_sky`): `Hdri` (the HDRI texture) or `Dynamic` (the capture)
    dome_bound: SkySource,
    /// REMASTER Dynamic sky (#439): the capture's dome (the track's sun, no turn, the recipe's exposure) and the sun disc
    /// (`Globals::sky_sun`), set by `Gpu::update_sky`
    sky_dyn: Option<(crate::sky::Dome, [f32; 4])>,
    /// REMASTER Dynamic sky clouds (#439 phase 2): what the cloud map is marched from (the recipe's clouds, the
    /// weather, the sun and the sky's light), set by `Gpu::update_sky`
    sky_cloud: Option<crate::cumulus::Params>,
    /// REMASTER Dynamic sky moon (#630, `moon_rows`): the recipe's moon as uniform rows, None without one; set by `Gpu::update_sky`
    sky_moon: Option<[[f32; 4]; 4]>,
    /// REMASTER Dynamic sky stars (#630 phase 3, `star_rows`): the recipe's stars as uniform rows, None without; set by
    /// `Gpu::update_sky`
    sky_star: Option<[[f32; 4]; 5]>,
    /// REMASTER Dynamic sky, a sun placed by hand (#636, `placed_gain`): the placed sun's light and sky ambient over the
    /// track's own sun's, None while the sun is the track's; set by `Gpu::update_sky`, applied by `sky_look`
    sky_gain: Option<SunGain>,
    /// REMASTER time of day (#444 phase 7, `day_light`): the time's sun light and sky ambient over the day's anchor (the
    /// recipe's sun, else the track's own: the look a race has without a time), None without a time of day
    day_gain: Option<SunGain>,
    /// REMASTER time of day, night tracks by day (#444 phase 7 stage C): the time's sun light and sky ambient over the clear
    /// Earth sky's at `DAY_REF_ELEVATION` (`sky_look`'s day light, `lift_light`), None but on a night track's day side
    day_ref: Option<SunGain>,
    /// REMASTER night versions (#444 phase 5, `night_of`): how dark the track is drawn; the track's own (`Look::darkness`)
    /// until `Gpu::update_sky` sets it for a view
    night: Night,
    /// CHEAT tribute to tron: the scene was loaded for it (its Neon grid keeps the graded HDRI whatever the sky source)
    tron: bool,
    view_distance: f32,
    /// wire buffers: world, then per car mesh (empty until `load_wireframe`)
    wire: Option<GpuWire>,
    /// REMASTER hide boxes (#699): the world's wire without what `Scene::fill_hide` hides, drawn with the world fill (None:
    /// nothing hidden, or the wire not loaded)
    wire_cut: Option<GpuWire>,
    car_wires: Vec<GpuWire>,
    /// the same for the generated bodies and wheels (`Scene::remaster_cars`); None where there is none
    car_wires_gen: Vec<Option<GpuWire>>,
    /// REMASTER hologram: the car meshes' edges (`Frame::hologram`)
    holo_wires: Vec<(wgpu::Buffer, u32)>,
    /// the same for the generated bodies and wheels (`Car models: Generated`); none where there is none
    holo_wires_gen: Vec<Option<(wgpu::Buffer, u32)>>,
    /// #666 per car whether `holo_wires` / `holo_wires_gen` hold its edges (`SceneUpload::with_holo`, `Gpu::ensure_holo_car`)
    holo_done: Vec<bool>,
    /// REMASTER hologram: the road surface's edges (front end Main drive, `Gpu::load_holo_road`)
    holo_road: Option<(wgpu::Buffer, u32)>,
    /// DEBUG (motorview Swap mesh): the car slot drawn with the other model than `generated`
    /// asks for, original <-> generated (`Gpu::set_car_swap`); None in the game
    car_swap: Option<usize>,
    /// REMASTER live paint (`Frame::paint`): per car slot the stock Colour1..3 (`Scene::car_colours`)
    /// and the brightness they were emitted with (`Scene::object_scale`)
    car_colours: Vec<[[u8; 3]; 3]>,
    /// REMASTER rain (#201 phase 5): per car slot its wheel frame for `Globals::car_frame` (half track, front and rear axle
    /// z, hub height) and the wheel radius (`Scene::wheel_hubs`)
    car_hubs: Vec<([f32; 4], f32)>,
    /// CLASSIC wheel spin blur: `Scene::wheel_blur`
    wheel_blur: Vec<[Option<[f32; 4]>; 4]>,
    object_scale: [f32; 3],
}

impl GpuScene {
    /// REMASTER street lamps as lights: the original's, and with the world fill (`View::world_fill`) its planted lamp
    /// posts too (#673). Indices are the same either way (the posts come last).
    fn lamps(&self, fill: bool) -> &[LampLight] {
        if fill { &self.lamps } else { &self.lamps[..self.fill_from.min(self.lamps.len())] }
    }
    /// REMASTER hide boxes (#687 phase 2): per lamp of `lamps` whether a hide box took it away (with the world fill; empty:
    /// none). Indices stay those of `lamps`, so the shadow layers keep their lamps.
    fn lamp_off(&self, fill: bool) -> &[bool] {
        if fill { &self.hide.lamp_off } else { &[] }
    }
    /// REMASTER hide boxes (#689): per MYW point light whether a hide box took it away (with the world fill; empty: none).
    fn myw_off(&self, fill: bool) -> &[bool] {
        if fill { &self.hide.myw_off } else { &[] }
    }
    /// REMASTER glass (#626 phase 3): the world's screen-space reflection triangles, without the hidden objects with the
    /// world fill (#699).
    fn glass_world(&self, fill: bool) -> Option<&(wgpu::Buffer, u32)> {
        match &self.glass_cut {
            Some(c) if fill => c.as_ref(),
            _ => self.glass_tris.as_ref(),
        }
    }
    /// REMASTER grass shells: the vertices, their light split stream and the Ultra blades' placement bind, without the
    /// hidden objects with the world fill (#699).
    fn grass(&self, fill: bool) -> GrassRef<'_> {
        match &self.grass_cut {
            Some(c) if fill => GrassRef { verts: c.verts.as_ref(), split: c.split.as_ref(), blade_bind: &c.blade_bind },
            _ => GrassRef { verts: self.grass.as_ref(), split: self.grass_split.as_ref(), blade_bind: &self.blade_bind },
        }
    }
    /// REMASTER rain (#201 phase 2): the wet road, without the hidden objects with the world fill (#699).
    fn wet_of(&self, fill: bool) -> Option<&(wgpu::Buffer, u32)> {
        match &self.wet_cut {
            Some(c) if fill => c.as_ref(),
            _ => self.wet_road.as_ref(),
        }
    }
    /// REMASTER see-through glass (#694 phase 2): the world's panes, without the hidden objects with the world fill (#699).
    fn glass_see_of(&self, fill: bool) -> Option<&GlassSee> {
        match &self.glass_see_cut {
            Some(c) if fill => c.as_ref(),
            _ => self.glass_see.as_ref(),
        }
    }
    /// The world halos drawn in Remaster: without the ones a hide box took away when the world fill is on (#687 phase 2).
    fn world_halos(&self, fill: bool) -> &[HaloInst] {
        match &self.hide.halos {
            Some(h) if fill => h,
            _ => &self.world_halos,
        }
    }
    /// The world triangles to draw: REMASTER without the ones the water surface replaces (every
    /// world draw goes through here, so the texture never shows under or beside the water).
    /// With trees, the tree models in place of the cards (`WorldVerts`).
    /// REMASTER (#444 phase 2): with the light split's stream in the same order (None: the track has no split).
    fn world(&self, v: &View) -> (&wgpu::Buffer, std::ops::Range<u32>, Option<&wgpu::Buffer>) {
        let trees = v.trees();
        fn pick(w: &GpuWorld, trees: bool) -> (&wgpu::Buffer, std::ops::Range<u32>, Option<&wgpu::Buffer>) {
            (&w.0, if trees { w.2.clone() } else { w.1.clone() }, w.3.as_ref())
        }
        // REMASTER hide boxes (#687 phase 2): with the world fill, the world without the hidden objects
        if v.world_fill() {
            if let Some(w) = self.tris_dry_cut.as_ref().filter(|_| v.water()) {
                return pick(w, trees);
            }
            if let Some(w) = &self.tris_cut {
                return pick(w, trees);
            }
        }
        if let Some(w) = self.tris_dry.as_ref().filter(|_| v.water()) {
            return pick(w, trees);
        }
        if let Some(w) = self.tris_trees.as_ref().filter(|_| trees) {
            return pick(w, trees);
        }
        (&self.tris, 0..self.n_tris, self.tris_split.as_ref())
    }
    /// Whether car mesh `mesh` draws its generated model: `generated`, turned over for the
    /// swapped car (DEBUG `car_swap`; in Classic that shows the generated body through the
    /// Classic shading, whatever it makes of the generated parts' env tags).
    fn gen_for(&self, mesh: usize, generated: bool) -> bool {
        generated != (self.car_swap == Some(mesh / CAR_MESHES))
    }

    /// REMASTER (#530): `cars` (mesh, model matrix) with every mesh of a car that draws its generated
    /// set (`gen_for`) moved down by the car's `remaster_drop`, times the matrix's size (the car-size
    /// cheat), so its smaller wheels still stand on the road. Straight down in world space: the same
    /// shift for body and wheels, so the car stays rigid [design choice: on a 30° bank the tyres end up
    /// at most about 1.4 cm sideways of a drop along the car's own up]. CLASSIC cars stay as they are.
    fn lowered(&self, cars: &[(usize, Mat4)], generated: bool) -> Vec<(usize, Mat4)> {
        cars.iter()
            .map(|&(mesh, m)| {
                let d = if self.gen_for(mesh, generated) { self.remaster_drop.get(mesh / CAR_MESHES).copied().unwrap_or(0.0) } else { 0.0 };
                (mesh, crate::scene::remaster_lowered(m, d))
            })
            .collect()
    }

    /// Car mesh `mesh`: REMASTER the generated one when `generated` and there is one, else the
    /// original.
    fn car(&self, mesh: usize, generated: bool) -> Option<&(wgpu::Buffer, u32)> {
        let generated = self.gen_for(mesh, generated);
        generated.then(|| self.remaster_cars.get(mesh)).flatten().and_then(Option::as_ref).or_else(|| self.cars.get(mesh))
    }

    /// REMASTER: car mesh `mesh` as `car`, or its original model (OBJ0 and the original wheels) when `far`
    /// and the generated one would be drawn. The halos stay those of the generated set.
    fn car_lod(&self, mesh: usize, generated: bool, far: bool) -> Option<&(wgpu::Buffer, u32)> {
        if far && self.gen_for(mesh, generated) {
            self.cars.get(mesh)
        } else {
            self.car(mesh, generated)
        }
    }

    /// CLASSIC car mesh `mesh` at body `level` (`CarDetail::body_level`): OBJ1 or OBJ2 of its car for a
    /// body, else (level 0, a wheel, a missing level) `car`.
    fn car_level(&self, mesh: usize, level: usize, generated: bool) -> Option<&(wgpu::Buffer, u32)> {
        let lod = (level > 0 && mesh.is_multiple_of(CAR_MESHES) && !self.gen_for(mesh, generated)).then(|| self.car_lods.get(mesh / CAR_MESHES)).flatten();
        lod.and_then(|l| l[level - 1].as_ref()).or_else(|| self.car(mesh, generated))
    }

    /// The halos of car mesh `mesh`: REMASTER the generated body's when `generated` and they moved.
    fn halos(&self, mesh: usize, generated: bool) -> Option<&Vec<HaloInst>> {
        let generated = self.gen_for(mesh, generated);
        generated.then(|| self.remaster_car_halos.get(mesh)).flatten().filter(|h| !h.is_empty()).or_else(|| self.car_halos.get(mesh))
    }

    /// The wireframe edges of car mesh `mesh`, like `car`.
    fn car_wire(&self, mesh: usize, generated: bool) -> Option<&GpuWire> {
        let generated = self.gen_for(mesh, generated);
        generated.then(|| self.car_wires_gen.get(mesh)).flatten().and_then(Option::as_ref).or_else(|| self.car_wires.get(mesh))
    }

    /// The hologram edges of car mesh `mesh`, like `car`.
    fn holo_wires(&self, mesh: usize, generated: bool) -> Option<&(wgpu::Buffer, u32)> {
        let generated = self.gen_for(mesh, generated);
        generated.then(|| self.holo_wires_gen.get(mesh)).flatten().and_then(Option::as_ref).or_else(|| self.holo_wires.get(mesh))
    }
}

/// DEBUG wire styles: one mesh's vertex lists on the GPU (wire.rs).
struct WireBufs {
    lines: (wgpu::Buffer, u32),
    xray: (wgpu::Buffer, u32),
    fill: (wgpu::Buffer, u32),
}

/// `plain` = Lines and Solid; `check` = the analysed Check style (cars only).
struct GpuWire {
    plain: WireBufs,
    check: Option<WireBufs>,
    stats: WireStats,
}

impl GpuWire {
    fn bufs(&self, style: WireStyle) -> &WireBufs {
        if style == WireStyle::Check { self.check.as_ref().unwrap_or(&self.plain) } else { &self.plain }
    }
}

/// REMASTER hide boxes (#699): the grass without the hidden objects (`Scene::grass_cut`) with its own light split stream
/// and Ultra blade bind (`GpuScene::blade_bind`); `verts` None when none of the grass is left.
struct GrassCut {
    verts: Option<(wgpu::Buffer, u32)>,
    split: Option<wgpu::Buffer>,
    blade_bind: RefCell<Option<wgpu::BindGroup>>,
}

impl GrassCut {
    fn new(d: &wgpu::Device, c: &crate::procgen::grass::Cut, verts: Option<(wgpu::Buffer, u32)>) -> Self {
        let verts = verts.or_else(|| (!c.verts.is_empty()).then(|| (grass_buffer(d, &c.verts), c.verts.len() as u32)));
        GrassCut { split: verts.as_ref().map(|_| grass_split_buffer(d, &c.shares, c.verts.len())), verts, blade_bind: RefCell::new(None) }
    }
}

/// The grass one frame draws (`GpuScene::grass`).
struct GrassRef<'a> {
    verts: Option<&'a (wgpu::Buffer, u32)>,
    split: Option<&'a wgpu::Buffer>,
    blade_bind: &'a RefCell<Option<wgpu::BindGroup>>,
}

/// DEBUG wire styles: the wire buffers of `tris` in `color`, with the mesh check's when `check`.
fn gpu_wire(d: &wgpu::Device, tris: &[Vertex], color: [f32; 4], check: bool) -> GpuWire {
    let buf = |v: &[Vertex]| {
        let b = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wireframe"),
            contents: bytemuck::cast_slice(if v.is_empty() { &[Vertex { pos: [0.0; 3], uv: [0.0; 2], color: [0.0; 4], layer: -1.0, normal: [0.0; 3], env: 0.0 }] } else { v }),
            usage: wgpu::BufferUsages::VERTEX,
        });
        (b, v.len() as u32)
    };
    let bufs = |w: &wire::WireSet| WireBufs { lines: buf(&w.lines), xray: buf(&w.xray), fill: buf(&w.fill) };
    let plain = wire::plain(tris, color);
    let c = check.then(|| wire::analyse(tris));
    GpuWire { stats: c.as_ref().map_or(plain.stats, |c| c.stats), plain: bufs(&plain), check: c.as_ref().map(bufs) }
}

/// REMASTER hide boxes (#699): the world's wire without the triangles `Scene::fill_hide` hides; None when none is.
fn wire_cut(d: &wgpu::Device, s: &Scene) -> Option<GpuWire> {
    let hidden = |t: usize| s.fill_hide.get(t).copied().unwrap_or(false);
    let tris = s.tris.as_chunks::<3>().0;
    (0..tris.len()).any(hidden).then(|| {
        let kept: Vec<Vertex> = tris.iter().enumerate().filter(|&(t, _)| !hidden(t)).flat_map(|(_, v)| *v).collect();
        gpu_wire(d, &kept, WIRE_WORLD, false)
    })
}

/// Wireframe line colours (debug view).
const WIRE_WORLD: [f32; 4] = [0.2, 0.9, 0.3, 1.0];
const WIRE_CAR: [f32; 4] = [1.0, 0.85, 0.2, 1.0];
const WIRE_PROP: [f32; 4] = [0.3, 0.8, 1.0, 1.0];
/// hologram edge colour; alpha = the line's strength (ui.wgsl `fs_holo` keeps the hue)
const HOLO_LINE: [f32; 4] = [1.0, 1.0, 1.0, 0.20];
/// the generated bodies have many more, smaller triangles: fainter edges
const HOLO_LINE_GEN: [f32; 4] = [1.0, 1.0, 1.0, 0.04];

/// #335 the CPU half of `Gpu::load`, built on the race loading worker (`Gpu::load_prepared`,
/// `Gpu::begin_load` with the same `Scene`): the texture layers' mip chains, the world without
/// its water triangles, the hologram edges.
pub struct SceneUpload {
    /// levels 1.. of each base layer (level 0 is `Scene::layers`)
    mips: Vec<Vec<Vec<u8>>>,
    /// the same for the texture pack's layers (none for the 1x1 dummy without a pack)
    pack_mips: Vec<Vec<Vec<u8>>>,
    /// and for its night glow layers (#669)
    glow_mips: Vec<Vec<Vec<u8>>>,
    dry: Option<WorldVerts>,
    /// the world for water off with trees on (None without trees)
    wet_trees: Option<WorldVerts>,
    /// REMASTER hide boxes (#687 phase 2, `cut_worlds`): the world without the hidden objects, water off / on
    cut: Option<WorldVerts>,
    dry_cut: Option<WorldVerts>,
    holo: Vec<Vec<Vertex>>,
    holo_gen: Vec<Option<Vec<Vertex>>>,
    /// #666 per car whether `holo` / `holo_gen` hold its edges (`with_holo`); None: every car's (`new`)
    holo_cars: Option<Vec<bool>>,
    world_box: (Vec3, Vec3),
}

impl SceneUpload {
    /// Whether this half was built for a scene with `s`'s layer counts (#572: a half for another scene wrote mip
    /// levels the new scene's textures did not have, a wgpu panic).
    fn fits(&self, s: &Scene) -> bool {
        self.mips.len() == s.layers.len() && self.pack_mips.len() == s.pack.layers.len() && self.glow_mips.len() == s.pack.glow.len()
    }

    pub fn new(s: &Scene) -> Self {
        Self::build(s, None)
    }

    /// REMASTER (#666): `new` with the hologram edges of cars `cars` alone (the menu's drawn car; the others' are
    /// built when a hologram first draws them, `Gpu::ensure_holo_car`). The menu scene's edges weigh about 240 MB.
    pub fn with_holo(s: &Scene, cars: &[usize]) -> Self {
        let n = s.cars.len() / CAR_MESHES;
        Self::build(s, Some((0..n).map(|c| cars.contains(&c)).collect()))
    }

    fn build(s: &Scene, holo_cars: Option<Vec<bool>>) -> Self {
        let below = |layer: &[u8], size: u32| mips_of(layer, size).split_off(1);
        let t_start = std::time::Instant::now();
        let mips = s.layers.iter().map(|l| below(l, TEX)).collect();
        let pack_mips = s.pack.layers.iter().map(|l| below(l, s.pack.size)).collect();
        let glow_mips = s.pack.glow.iter().map(|l| below(l, s.pack.glow_size)).collect();
        let t_world = std::time::Instant::now();
        let dry = remaster_world(&s.tris, &s.water_hide, &s.water_bed, &s.tree_hide, &s.trees);
        let wet_trees = remaster_world(&s.tris, &[], &[], &s.tree_hide, &s.trees).filter(|_| !s.tree_hide.is_empty());
        let (cut, dry_cut) = cut_worlds(s, &s.water_hide, &s.water_bed);
        let t_holo = std::time::Instant::now();
        let wanted = |m: usize| holo_cars.as_ref().is_none_or(|h| h.get(m / CAR_MESHES).copied().unwrap_or(false));
        let holo: Vec<Vec<Vertex>> = s.cars.iter().enumerate().map(|(m, c)| if wanted(m) { edges(c, HOLO_LINE) } else { Vec::new() }).collect();
        let holo_gen: Vec<Option<Vec<Vertex>>> = s.remaster_cars.iter().enumerate().map(|(m, c)| (!c.is_empty() && wanted(m)).then(|| edges(c, HOLO_LINE_GEN))).collect();
        let t_box = std::time::Instant::now();
        let world_box = s.tris.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), v| (lo.min(Vec3::from(v.pos)), hi.max(Vec3::from(v.pos))));
        // #666: where the upload half's time goes, and what the hologram edges weigh
        let ms = |from: std::time::Instant, to: std::time::Instant| (to - from).as_secs_f32() * 1000.0;
        let edge_verts: usize = holo.iter().chain(holo_gen.iter().flatten()).map(Vec::len).sum();
        log::debug!(
            target: "render",
            "scene upload half: mips {:.0} ms, world {:.0} ms, hologram edges {:.0} ms ({:.0} MB), total {:.0} ms",
            ms(t_start, t_world),
            ms(t_world, t_holo),
            ms(t_holo, t_box),
            (edge_verts * std::mem::size_of::<Vertex>()) as f64 / 1e6,
            ms(t_start, std::time::Instant::now())
        );
        SceneUpload { mips, pack_mips, glow_mips, dry, wet_trees, cut, dry_cut, holo, holo_gen, holo_cars, world_box }
    }
}

/// #335 vertex buffers above this many bytes are written a slice a step (about 1 ms each)
const UPLOAD_CHUNK: usize = 4 << 20;

/// #335 a scene upload in progress (`Gpu::begin_load`, `Gpu::load_step`).
pub struct SceneLoad {
    up: SceneUpload,
    tex: wgpu::Texture,
    layers: u32,
    pack_tex: wgpu::Texture,
    pack_layers: u32,
    pack_size: u32,
    /// REMASTER #669 the pack's night glow layers (a 1x1 dummy without any)
    glow_tex: wgpu::Texture,
    glow_layers: u32,
    glow_size: u32,
    sky: Option<wgpu::Texture>,
    hdri: wgpu::Texture,
    bufs: std::collections::HashMap<VSrc, (wgpu::Buffer, u32)>,
    /// the big buffer being written and the bytes written so far
    partial: Option<(wgpu::Buffer, usize)>,
    jobs: Vec<UploadStep>,
    next: usize,
}

impl SceneLoad {
    /// The share of the steps done, 0..1.
    pub fn frac(&self) -> f32 {
        self.next as f32 / self.jobs.len().max(1) as f32
    }

    /// The base texture layers this upload writes (the device's limit applied).
    pub fn layers(&self) -> u32 {
        self.layers
    }
}

#[derive(Clone, Copy)]
enum UploadStep {
    /// a base texture layer with its mips
    Layer(u32),
    PackLayer(u32),
    GlowLayer(u32),
    Sky,
    /// a level of the HDRI dome
    Hdri(u32),
    Buf(VSrc),
    /// the bind groups and the swap
    Finish,
}

/// The vertex lists of a scene upload.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum VSrc {
    Tris,
    Fill,
    Water,
    WetRoad,
    Dry,
    WetTrees,
    Cut,
    DryCut,
    Grass,
    GrassCut,
    Lines,
    Car(usize),
    RemasterCar(usize),
    WheelDisc(usize),
    Lod(usize, usize),
    Holo(usize),
    HoloGen(usize),
}

impl VSrc {
    fn verts<'a>(self, s: &'a Scene, up: &'a SceneUpload) -> &'a [Vertex] {
        match self {
            VSrc::Tris => &s.tris,
            VSrc::Fill => &s.fill,
            VSrc::Water => &s.water,
            VSrc::WetRoad => &s.wet_road,
            VSrc::Dry => up.dry.as_ref().map_or(&[], |w| &w.verts[..]),
            VSrc::WetTrees => up.wet_trees.as_ref().map_or(&[], |w| &w.verts[..]),
            VSrc::Cut => up.cut.as_ref().map_or(&[], |w| &w.verts[..]),
            VSrc::DryCut => up.dry_cut.as_ref().map_or(&[], |w| &w.verts[..]),
            VSrc::Grass => &s.grass,
            VSrc::GrassCut => s.grass_cut.as_ref().map_or(&[], |c| &c.verts[..]),
            VSrc::Lines => &s.lines,
            VSrc::Car(i) => &s.cars[i],
            VSrc::RemasterCar(i) => &s.remaster_cars[i],
            VSrc::WheelDisc(i) => &s.wheel_discs[i],
            VSrc::Lod(i, k) => &s.car_lods[i][k],
            VSrc::Holo(i) => &up.holo[i],
            VSrc::HoloGen(i) => up.holo_gen[i].as_deref().unwrap_or_default(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            VSrc::Tris => "tris",
            VSrc::Fill => "world fill",
            VSrc::Water => "water",
            VSrc::WetRoad => "wet road",
            VSrc::Dry => "world without water",
            VSrc::WetTrees => "world with tree models",
            VSrc::Cut => "world without hidden objects",
            VSrc::DryCut => "world without water and hidden objects",
            VSrc::Grass => "grass",
            VSrc::GrassCut => "grass without hidden objects",
            VSrc::Lines => "lines",
            VSrc::Car(_) => "car",
            VSrc::RemasterCar(_) => "remaster car",
            VSrc::WheelDisc(_) => "wheel blur disc",
            VSrc::Lod(..) => "car level",
            VSrc::Holo(_) => "hologram",
            VSrc::HoloGen(_) => "hologram generated",
        }
    }
}


/// The box-filtered mip chain of a square RGBA8 image of `size` (a power of two).
/// REMASTER bind group 1 per anisotropy level: `samp_hq`, its clamp-to-edge twin, and (#725) the fill material's maps
/// `mat` (shader.wgsl `tex_mat`: the embedded cliff rock and scree gravel, or the 1x1 dummy until a fill needs them).
fn aniso_groups(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, samplers: &[(wgpu::Sampler, wgpu::Sampler)], mat: &wgpu::TextureView) -> Vec<wgpu::BindGroup> {
    samplers
        .iter()
        .map(|(s, sc)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("anisotropic sampler"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(s) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(sc) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(mat) },
                ],
            })
        })
        .collect()
}

/// The axis-aligned box (min, max) of `v`'s positions; None when empty.
fn bounds_of(v: &[Vertex]) -> Option<(Vec3, Vec3)> {
    (!v.is_empty()).then(|| v.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), v| (lo.min(Vec3::from(v.pos)), hi.max(Vec3::from(v.pos)))))
}

/// `a` grown to hold `b`.
fn box_union(a: (Vec3, Vec3), b: Option<(Vec3, Vec3)>) -> (Vec3, Vec3) {
    b.map_or(a, |b| (a.0.min(b.0), a.1.max(b.1)))
}

fn mips_of(layer: &[u8], size: u32) -> Vec<Vec<u8>> {
    let mut out = vec![layer.to_vec()];
    let mut size = size as usize;
    while size > 1 {
        let prev = out.last().unwrap();
        let half = size / 2;
        let mut next = vec![0u8; half * half * 4];
        for (y, row) in next.chunks_exact_mut(half * 4).enumerate() {
            // the two source rows of this row, a pixel pair (8 bytes) per output pixel
            let (r0, r1) = (&prev[2 * y * size * 4..][..size * 4], &prev[(2 * y + 1) * size * 4..][..size * 4]);
            for ((px, a), b) in row.as_chunks_mut::<4>().0.iter_mut().zip(r0.as_chunks::<8>().0).zip(r1.as_chunks::<8>().0) {
                for c in 0..4 {
                    px[c] = ((a[c] as u32 + a[c + 4] as u32 + b[c] as u32 + b[c + 4] as u32) / 4) as u8;
                }
            }
        }
        out.push(next);
        size = half;
    }
    out
}

impl Gpu {
    /// `adapter` tells which MSAA counts above 4 the device can use (`crate::device` asks for
    /// the adapter's format features).
    pub fn new(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue, color_format: wgpu::TextureFormat) -> Self {
        let device_limit = device.limits().max_texture_dimension_2d;
        let specific = device.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
        let msaa_counts = RemasterView::MSAA_LEVELS
            .into_iter()
            .filter(|&n| match n {
                1 | 4 => true,
                _ => specific && [color_format, HDR, DEPTH].iter().all(|&f| adapter.get_texture_format_features(f).flags.sample_count_supported(n)),
            })
            .collect();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader"),
            source: wgpu::ShaderSource::Wgsl(crate::shaders::scene().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                // (COMPUTE: the REMASTER Ultra grass blade placement, `Gpu::blade_pass`, reads the
                // globals and samples the world textures)
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // (VERTEX: the local light's atlas in `vs_remaster`)
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                // REMASTER sky dome HDRI (equirectangular, RGBA16F; a 1x1 black one when the track has none)
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // REMASTER local light (#83): the probe volume's brick index (R32Uint) and atlas
                // (RGBA16F), `LocalLightGpu`; read per vertex too (per-pixel light off)
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false },
                    count: None,
                },
                // and the probes' sun term and open sky above (RG8, #192, #641)
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false },
                    count: None,
                },
                // REMASTER texture pack (#211, texpack.rs): its layers (a 1x1 dummy without one) and,
                // per layer of binding 1, the pack's colour and normal layer ids
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
                // (COMPUTE: rt.wgsl's colour key, `layer_clamps`, in the traced fog lights, #743)
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                // CLASSIC scene objects' own point lights (`prop_myw`) and the record of each vertex (`prop_of`)
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                // #528 the texture sampler clamped to the edge (`samp_clamp`)
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // REMASTER Dynamic sky light (#439 phase 3): the cloud shadow map (`cloud_shade`), read per vertex too
                // (per-pixel light off). With it the water's fragment stage held 16 sampled textures, the default
                // limit (`max_sampled_textures_per_shader_stage`); the tyre film (#201 phase 4) is the 17th, so lib.rs
                // `device` asks for the adapter's limit.
                // (COMPUTE, with the probes' 6 and 7: the storm light of the Ultra blades, #444 phase 3 stage B)
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                // REMASTER #669 the texture pack's night glow layers (`tex_glow`, `PackMap.emit` ids; a 1x1 dummy without any),
                // smaller than binding 9's; one more sampled texture in every fragment stage of this layout (the water's 19th)
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let aniso_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("anisotropic sampler"),
            // `samp_hq` and (#528) its clamp-to-edge twin `samp_hq_clamp` (binding 4: grass.wgsl's blade pass has 1-3);
            // REMASTER cliff material (#725): the fill material's maps `tex_mat` at binding 5 (`aniso_groups`,
            // `ensure_fill_material`), one more sampled texture in every fragment stage with this group (the water's 20th);
            // the samplers COMPUTE too: rt.wgsl's colour key in the traced fog lights (#743)
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry { binding: 4, visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
            ],
        });
        let blur_layout = blur_bind_layout(&device);
        // REMASTER car shadows: group 2 samples the map (read) or holds its uniform (caster pass)
        let uniform_entry_at = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let uniform_entry = |visibility| uniform_entry_at(0, visibility);
        let shadow_read = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow map"),
            entries: &[
                uniform_entry(wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                // REMASTER lamp shadows: the atlas and its matrices
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
                uniform_entry_at(4, wgpu::ShaderStages::FRAGMENT),
                // REMASTER world sun shadows (#444 phase 6): the cascades and their matrices
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
                uniform_entry_at(6, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let shadow_write = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow caster"),
            entries: &[uniform_entry(wgpu::ShaderStages::VERTEX)],
        });
        let water_groups = [false, true].map(|msaa| {
            let depth = wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
                count: None,
            };
            // REMASTER binding 5: the volumetric fog volume (a 3D texture), read by the surface in a volumetric view
            let fog_volume = wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false },
                count: None,
            };
            // REMASTER FFT waves (#682, ocean_fft.rs) bindings 13 / 14: the wave array and its repeating sampler, read by
            // `vs_water` too
            let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
            let waves = wgpu::BindGroupLayoutEntry {
                binding: 13,
                visibility: both,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                count: None,
            };
            let repeat = wgpu::BindGroupLayoutEntry { binding: 14, visibility: both, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None };
            // REMASTER rain (#201 phase 4) binding 6: the tyre film (R8, wet.wgsl `w_film`)
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("water"), entries: &[tex_entry(0, true), depth, tex_entry(2, true), tex_entry(3, true), sampler_entry(4), fog_volume, tex_entry(6, true), waves, repeat] })
        });
        // REMASTER soft particles (#201 phase 4): binding 0 the scene's depth
        let soft_groups = [false, true].map(|msaa| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("soft particles depth"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
                    count: None,
                }],
            })
        });
        // (the grass group is read by the Ultra blade placement compute pass too)
        let compute_too = |mut e: wgpu::BindGroupLayoutEntry| {
            e.visibility |= wgpu::ShaderStages::COMPUTE;
            e
        };
        let grass_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("grass edge"), entries: &[compute_too(tex_entry(0, true)), compute_too(sampler_entry(1)), compute_too(tex_entry(2, true))] });
        // REMASTER Ultra grass blades (grass.wgsl `cs_blades`, `vs_blade`): group 1 of the compute
        // pass = the grass vertices, the blade records and the indirect args (bindings 1..3:
        // binding 0 of group 1 is the sampler of the draw layouts); group 3 of the draw = the
        // records, read-only, at binding 3 (0..2 are the edge map's)
        let storage = |binding, read_only, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let blade_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grass blades"),
            // (binding 4: the grass's light split shares, #444 phase 3)
            entries: &[storage(1, true, wgpu::ShaderStages::COMPUTE), storage(2, false, wgpu::ShaderStages::COMPUTE), storage(3, false, wgpu::ShaderStages::COMPUTE), storage(4, true, wgpu::ShaderStages::COMPUTE)],
        });
        let blade_read_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("grass blades read"), entries: &[storage(3, true, wgpu::ShaderStages::VERTEX)] });
        let sky_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky cloud map"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
                sampler_entry(9),
                // #630: the moon's disc (10) and its relief (11, phase 2)
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                // #630 phase 3: the star grid (12, `stars.rs`)
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
                    count: None,
                },
            ],
        });
        let src = PipeSrc {
            shader,
            layout: pl,
            remaster_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("remaster layout"),
                bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read)],
                immediate_size: 0,
            }),
            shadow_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow caster layout"),
                bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_write)],
                immediate_size: 0,
            }),
            blur_shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("motion blur shader"),
                source: wgpu::ShaderSource::Wgsl(crate::shaders::src("blur.wgsl")),
            }),
            blur_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("motion blur"), bind_group_layouts: &[Some(&blur_layout)], immediate_size: 0 }),
            water_layouts: water_groups.each_ref().map(|wg| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("water layout"),
                    bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read), Some(wg)],
                    immediate_size: 0,
                })
            }),
            water_groups,
            soft_layouts: soft_groups.each_ref().map(|sg| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("soft particles layout"),
                    bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read), Some(sg)],
                    immediate_size: 0,
                })
            }),
            soft_groups,
            grass_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("grass layout"),
                bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read), Some(&grass_group)],
                immediate_size: 0,
            }),
            // (no group 2: the placement needs no shadow map)
            blade_compute_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("grass blade placement layout"),
                bind_group_layouts: &[Some(&layout), Some(&blade_group), None, Some(&grass_group)],
                immediate_size: 0,
            }),
            blade_draw_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("grass blade layout"),
                bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read), Some(&blade_read_group)],
                immediate_size: 0,
            }),
            sky_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("dynamic sky layout"),
                bind_group_layouts: &[Some(&layout), Some(&aniso_layout), Some(&shadow_read), Some(&sky_group)],
                immediate_size: 0,
            }),
            sky_group,
            grass_group,
            blade_group,
            blade_read_group,
        };
        let classic = scene_pipes(&device, &src, color_format, 1, false, None, None, false, false);
        // REMASTER ray tracing (#625): its layouts on a device made with ray queries; the rest on first use
        let rt = device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY).then(|| crate::rt::Rt::new(&device, [&layout, &aniso_layout, &shadow_read], src.water_groups.each_ref()));
        let ubuf = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<Globals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = ubuf("globals");
        let car_uniforms = (0..MAX_CARS).map(|_| ubuf("car globals")).collect();
        let prop_uniform = ubuf("prop globals");
        let sbuf = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
        };
        let prop_lights = sbuf("prop lights", PROP_RECS * PROP_REC * 16);
        let prop_of = sbuf("prop light records", PROP_VERTS * 4);
        let filtering = wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        };
        let sampler = device.create_sampler(&filtering);
        // #528 the same, clamped to the edge: the layers of polygons within one tile (`Scene::layer_clamp`)
        let clamped = |d: wgpu::SamplerDescriptor<'static>| wgpu::SamplerDescriptor { address_mode_u: wgpu::AddressMode::ClampToEdge, address_mode_v: wgpu::AddressMode::ClampToEdge, ..d };
        let sampler_clamp = device.create_sampler(&clamped(filtering.clone()));
        let cloud_shade = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("cloud shadow map"),
                    size: wgpu::Extent3d { width: crate::cumulus::SHADE, height: crate::cumulus::SHADE, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: crate::cumulus::SHADE_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &vec![255u8; (crate::cumulus::SHADE * crate::cumulus::SHADE * 4) as usize],
            )
            .create_view(&Default::default());
        let aniso_samplers: Vec<(wgpu::Sampler, wgpu::Sampler)> = RemasterView::ANISOTROPY_LEVELS
            .iter()
            .map(|&a| {
                let d = wgpu::SamplerDescriptor { anisotropy_clamp: a, ..filtering.clone() };
                (device.create_sampler(&d), device.create_sampler(&clamped(d.clone())))
            })
            .collect();
        // REMASTER cliff material (#725): until a fill carries the material, `tex_mat` is four 1x1 layers no fragment
        // reads (a mid grey and a flat normal per material)
        let mat_dummy = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("fill material (none yet)"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 4 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[128, 128, 128, 255, 128, 128, 255, 255, 128, 128, 128, 255, 128, 128, 255, 255],
            )
            .create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let aniso = aniso_groups(&device, &aniso_layout, &aniso_samplers, &mat_dummy);
        let (ui_pipe, ui_layout) = ui_pipeline(&device, color_format, false);
        let ui_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui globals"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let rev_look = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rev look"),
            contents: bytemuck::cast_slice(&crate::revmeter::RevLook::default().pack()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let probe = EnvProbe::new(&device);
        Gpu {
            src,
            classic,
            remaster: Default::default(),
            remaster_shade: Default::default(),
            race_warm: RefCell::new(None),
            msaa_counts,
            rt,
            max_dim: device_limit,
            aniso,
            aniso_samplers,
            aniso_layout: aniso_layout.clone(),
            fill_mat_ready: false,
            shadow: OnceCell::new(),
            shaft: OnceCell::new(),
            cascades: OnceCell::new(),
            cascade_ready: Cell::new(false),
            shadow_layouts: (shadow_read, shadow_write),
            shadow_ready: Cell::new(false),
            far_mask: Cell::new(0),
            far_memory: Cell::new(0),
            fade_mask: Cell::new(0),
            spot: [OnceCell::new(), OnceCell::new(), OnceCell::new()],
            spot_size: Cell::new(0),
            spot_alloc: RefCell::new(SpotAlloc::default()),
            head_alloc: RefCell::new(SpotAlloc::with_layers(HEAD_LAYERS)),
            spot_ready: Cell::new(false),
            targets: RefCell::new(None),
            post: OnceCell::new(),
            bloom: OnceCell::new(),
            aa: OnceCell::new(),
            smaa: OnceCell::new(),
            taa: OnceCell::new(),
            ssao: OnceCell::new(),
            volfog: OnceCell::new(),
            atmosphere: OnceCell::new(),
            sky_built: None,
            sky_ref: None,
            sky_anchor: None,
            sky_day_ref: None,
            sky_pending: None,
            day_exposure: None,
            day_trace: (None, 0),
            cumulus: OnceCell::new(),
            water: OnceCell::new(),
            grass: OnceCell::new(),
            trail: OnceCell::new(),
            blades: OnceCell::new(),
            rain: OnceCell::new(),
            soft: OnceCell::new(),
            rain_cam: Cell::new(None),
            lens: OnceCell::new(),
            frame_no: Cell::new(0),
            taa_frame: Cell::new(0),
            sky_scroll: RefCell::new(Vec::new()),
            probe,
            ui_pipe,
            ui_layout,
            ui_uniform,
            ui_slots: RefCell::new(Vec::new()),
            rev_look,
            ui_bind: None,
            ui_atlas: None,
            ui_tex: None,
            ui_sharp: OnceCell::new(),
            glow: OnceCell::new(),
            holo_frost: OnceCell::new(),
            scene_frost: OnceCell::new(),
            frosting: Cell::new(false),
            underwater: OnceCell::new(),
            warping: Cell::new(false),
            studio: OnceCell::new(),
            studio_pipes: OnceCell::new(),
            studio_aa: Cell::new(false),
            device,
            queue,
            color_format,
            blur_layout,
            history: RefCell::new(None),
            vel_blur: OnceCell::new(),
            emblem_pipes: Default::default(),
            dof: OnceCell::new(),
            dissolve: OnceCell::new(),
            prev_view: RefCell::new(None),
            views: RefCell::new(Vec::new()),
            view_now: Cell::new(0),
            flare_vis: Default::default(),
            water_clock: std::time::Instant::now(),
            clock_pin: Cell::new(None),
            layout,
            uniforms,
            car_uniforms,
            prop_uniform,
            prop_lights,
            prop_of,
            sampler,
            sampler_clamp,
            cloud_shade,
            scene: None,
            local_src: None,
            local_bake: None,
            local_sun: None,
            local_want: ([0.0; 3], std::time::Instant::now()),
            local_wait: false,
        }
    }

    /// REMASTER ray tracing (#625): was the device made with ray queries (`crate::device`: the adapter has them and the
    /// kill switch allows them)?
    pub fn rt_available(&self) -> bool {
        self.rt.is_some()
    }

    /// REMASTER ray tracing (#625 phases 2-3): does this view's reflective surfaces trace (`RT_REFL_FLAG`)? The main view
    /// with RT reflections on, on a device that traces; never the mirror, a viewport, the probe, the garage or the
    /// hologram (`draw`'s `rt_bind` adds the garage test). The glass's screen-space reflections are not drawn then
    /// (`view_fx`); the see-through panes trace in their own pass too (#739, `rt_see_pipes`) and skip theirs.
    fn rt_reflects(&self, v: &View, main: bool, wire: bool, hologram: bool) -> bool {
        main && v.mode == RenderMode::Remaster && v.remaster.traced_reflections() && !wire && !hologram && self.rt_available()
    }

    /// REMASTER pipelines for a sample count (one of `msaa_counts`) and target (`hdr`: the HDR
    /// scene target, else the swapchain format), built on first use.
    fn remaster_pipes(&self, samples: u32, hdr: bool) -> &Pipes {
        self.remaster_set(samples, hdr, false)
    }

    /// REMASTER velocity blur (#690): `remaster_pipes` with the scene pass's second target, the car shadows' factor
    /// (`SHADE`; `fs_remaster_shade`, `fs_grass_shade` write it, every other pipeline leaves it), for the main pass up to
    /// its split.
    fn remaster_shade_pipes(&self, samples: u32, hdr: bool) -> &Pipes {
        self.remaster_set(samples, hdr, true)
    }

    fn remaster_set(&self, samples: u32, hdr: bool, shade: bool) -> &Pipes {
        let format = if hdr { HDR } else { self.color_format };
        let cells = if shade { &self.remaster_shade } else { &self.remaster };
        let cell = &cells[hdr as usize][samples.ilog2() as usize];
        // REMASTER #596: a set the loading screen's worker is building is waited for, not built twice
        if cell.get().is_none() {
            self.adopt_race_warm(true);
        }
        cell.get_or_init(|| {
            let ms = (samples > 1) as usize;
            scene_pipes(&self.device, &self.src, format, samples, true, Some((&self.water_gpu().modules[ms], &self.src.water_layouts[ms])), Some(self.grass_shader()), false, shade)
        })
    }

    /// REMASTER ray tracing (#625): this frame's traced scene into `enc` (rt.rs `Rt::frame`), and its bind group (group 3
    /// of `rt_pipes`). It is what the main pass draws as meshes: the world range and the fill in use, the scene objects
    /// within the view distance, the cars with the model (`car_lod`) and the matrix (`cars`: lowered) they are drawn with.
    /// Every car mesh of the scene has a BLAS, so a car that switches model by distance needs no rebuild. Not in it: the
    /// grass, the water surface, skid marks, shadows, wheel blur discs and particles (they are not meshes of this pass).
    /// APPROX: a wheel's calipers turn with it (the raster pass counter-spins them in the vertex shader, `unspin`).
    #[allow(clippy::too_many_arguments)]
    fn rt_frame(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, v: &View, f: &Frame, cars: &[(usize, Mat4)], eye: Vec3, clip_far: f32) -> Option<wgpu::BindGroup> {
        use crate::rt::{Inst, MeshRef, Sources, CAR, FILL, PROP, WORLD};
        let rt = self.rt.as_ref()?;
        let (world, range, split) = s.world(v);
        let fill = s.fill.as_ref().filter(|_| v.world_fill());
        let mut gpu = vec![(world, range.clone(), split)];
        gpu.extend(fill.map(|(b, n)| (b, 0..*n, s.fill_split.as_ref())));
        gpu.extend(s.cars.iter().chain(s.remaster_cars.iter().flatten()).map(|(b, n)| (b, 0..*n, None)));
        let mut insts = Vec::new();
        if !(v.debug.hide_world || f.cars_only) {
            insts.push(Inst { mesh: MeshRef::Gpu(world, range.start), model: Mat4::IDENTITY, kind: WORLD, id: 0 });
            if let Some((b, _)) = fill {
                insts.push(Inst { mesh: MeshRef::Gpu(b, 0), model: Mat4::IDENTITY, kind: FILL, id: 0 });
            }
        }
        for (k, &(mesh, m)) in f.props.iter().enumerate() {
            // (the distance cut of the pass's world-space buffer)
            if (m.w_axis.truncate() - eye).length() <= clip_far + 50.0 {
                insts.push(Inst { mesh: MeshRef::Prop(mesh), model: m, kind: PROP, id: k as u32 });
            }
        }
        let generated = v.generated_cars();
        for &(mesh, m) in cars.iter().take(MAX_CARS) {
            if let Some((b, _)) = s.car_lod(mesh, generated, self.is_far(mesh)) {
                insts.push(Inst { mesh: MeshRef::Gpu(b, 0), model: m, kind: CAR, id: (mesh / CAR_MESHES) as u32 });
            }
        }
        rt.frame(&self.device, &self.queue, enc, &Sources { gpu, props: &s.props }, &insts)
    }

    /// REMASTER ray tracing (#625): the mesh pass's pipelines that trace (`tri` and the light split's), `remaster_set`'s
    /// state from the RT shader module and `Rt::layout` (group 3 = the traced scene); built on first use. None without
    /// ray tracing.
    fn rt_pipes(&self, samples: u32, hdr: bool, shade: bool) -> Option<&crate::rt::RtPipes> {
        let rt = self.rt.as_ref()?;
        let format = if hdr { HDR } else { self.color_format };
        Some(rt.pipes[shade as usize][hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let src = PipeSrc { shader: rt.shader(&self.device).clone(), remaster_layout: rt.layout.clone(), ..self.src.clone() };
            let c = PipeCtx { device: &self.device, src: &src, color_format: format, samples, remaster: true, water: None, grass: None, alpha_out: false, shade };
            let list = wgpu::PrimitiveTopology::TriangleList;
            crate::rt::RtPipes { tri: scene_pipe(&c, list, "tris traced", Pass::Mesh(false), false), tri_split: scene_pipe(&c, list, "world with light split traced", Pass::Mesh(false), true) }
        }))
    }

    /// REMASTER ray tracing (#739): the see-through glass's pipelines that trace (`Pass::GlassSee` without and with the
    /// light split), `Pipes::glass_see` from the water module's traced flavour (`water_rt_text`) and `Rt::see_layouts`
    /// (group 3 the water group, group 4 the traced scene); built on first use. None without ray tracing or with fewer
    /// than 5 bind groups.
    fn rt_see_pipes(&self, samples: u32, hdr: bool) -> Option<&[wgpu::RenderPipeline; 2]> {
        let rt = self.rt.as_ref()?;
        let layouts = rt.see_layouts.as_ref()?;
        let format = if hdr { HDR } else { self.color_format };
        let ms = (samples > 1) as usize;
        Some(rt.see_pipes[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let module = rt.see_shader[ms].get_or_init(|| self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("water shader with ray tracing"), source: wgpu::ShaderSource::Wgsl(water_rt_text(ms == 1).into()) }));
            let c = PipeCtx { device: &self.device, src: &self.src, color_format: format, samples, remaster: true, water: Some((module, &layouts[ms])), grass: None, alpha_out: false, shade: false };
            [false, true].map(|split| scene_pipe(&c, wgpu::PrimitiveTopology::TriangleList, "see-through glass traced", Pass::GlassSee, split))
        }))
    }

    /// REMASTER ray tracing (#741): the wet road's and the water surface's pipelines that trace [`Pass::Wet`, `Pass::Water`]
    /// (`Pipes::wet` / `Pipes::water` from `water_rt_text`, as `rt_see_pipes`); built on first use. None without ray tracing or
    /// with fewer than 5 bind groups.
    fn rt_water_pipes(&self, samples: u32, hdr: bool) -> Option<&[wgpu::RenderPipeline; 2]> {
        let rt = self.rt.as_ref()?;
        let layouts = rt.see_layouts.as_ref()?;
        let format = if hdr { HDR } else { self.color_format };
        let ms = (samples > 1) as usize;
        Some(rt.water_pipes[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let module = rt.see_shader[ms].get_or_init(|| self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("water shader with ray tracing"), source: wgpu::ShaderSource::Wgsl(water_rt_text(ms == 1).into()) }));
            let c = PipeCtx { device: &self.device, src: &self.src, color_format: format, samples, remaster: true, water: Some((module, &layouts[ms])), grass: None, alpha_out: false, shade: false };
            [Pass::Wet, Pass::Water].map(|pass| scene_pipe(&c, wgpu::PrimitiveTopology::TriangleList, "water traced", pass, false))
        }))
    }

    /// REMASTER menu car preview: pipelines for its offscreen frame, which keep the coverage alpha (no water or
    /// grass: the preview draws cars only)
    fn studio_pipes(&self, samples: u32) -> &Pipes {
        self.studio_pipes.get_or_init(|| scene_pipes(&self.device, &self.src, self.color_format, samples, true, None, None, true, false))
    }

    /// DEBUG Constants page (#398): build every shader again from `shaders` (the WGSL overrides of
    /// `motor_tune::wgsl` put in). Every source is compiled first under an error scope: a value
    /// that does not compile is reported and nothing changes. Then the scene and blur shaders, the
    /// Classic pipelines and the UI pipeline are rebuilt, and everything built on first use
    /// (Remaster pipelines, post passes, shadows, water, grass, frost …) is dropped, with the
    /// targets and histories that hold its bind groups: the next frame builds them from the new
    /// shaders. Bind group layouts and the scene's data stay.
    pub fn rebuild_shaders(&mut self) -> Result<usize, String> {
        let t0 = std::time::Instant::now();
        let n = check_shaders(&self.device)?;
        let d = &self.device;
        self.src.shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shader"), source: wgpu::ShaderSource::Wgsl(crate::shaders::scene().into()) });
        self.src.blur_shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("motion blur shader"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("blur.wgsl")) });
        self.classic = scene_pipes(d, &self.src, self.color_format, 1, false, None, None, false, false);
        self.ui_pipe = ui_pipeline_for(d, self.color_format, false, Some(&self.ui_layout)).0;
        // (a race-warm worker's sets are from the old shaders: detached, never adopted)
        *self.race_warm.get_mut() = None;
        self.remaster = Default::default();
        self.remaster_shade = Default::default();
        if let Some(rt) = &mut self.rt {
            rt.reset_shaders();
        }
        self.studio_pipes = OnceCell::new();
        self.shadow = OnceCell::new();
        self.shaft = OnceCell::new();
        self.cascades = OnceCell::new();
        self.spot = Default::default();
        self.post = OnceCell::new();
        self.bloom = OnceCell::new();
        self.aa = OnceCell::new();
        self.smaa = OnceCell::new();
        self.taa = OnceCell::new();
        self.ssao = OnceCell::new();
        self.volfog = OnceCell::new();
        // REMASTER Dynamic sky: rebuilt with the new shader; the scene goes back to the HDRI binding until `update_sky`
        // binds the new capture
        self.atmosphere = OnceCell::new();
        self.sky_built = None;
        self.sky_ref = None;
        self.sky_anchor = None;
        self.sky_day_ref = None;
        self.sky_pending = None;
        self.cumulus = OnceCell::new();
        if self.scene.as_ref().is_some_and(|g| g.dome_bound == SkySource::Dynamic) {
            self.bind_dome(SkySource::Hdri);
        }
        self.water = OnceCell::new();
        self.grass = OnceCell::new();
        self.trail = OnceCell::new();
        self.blades = OnceCell::new();
        self.rain = OnceCell::new();
        self.soft = OnceCell::new();
        self.lens = OnceCell::new();
        self.vel_blur = OnceCell::new();
        self.emblem_pipes = Default::default();
        self.dof = OnceCell::new();
        self.dissolve = OnceCell::new();
        self.flare_vis = Default::default();
        self.ui_sharp = OnceCell::new();
        self.glow = OnceCell::new();
        self.holo_frost = OnceCell::new();
        self.scene_frost = OnceCell::new();
        self.underwater = OnceCell::new();
        self.studio = OnceCell::new();
        self.shadow_ready.set(false);
        self.cascade_ready.set(false);
        self.spot_ready.set(false);
        // bind groups made with the dropped objects' layouts or buffers
        *self.targets.get_mut() = None;
        *self.history.get_mut() = None;
        *self.prev_view.get_mut() = None;
        self.taa_frame.set(0);
        for v in self.views.get_mut().iter_mut() {
            *v = ViewState::default();
        }
        if let Some(s) = &mut self.scene {
            *s.blade_bind.get_mut() = None;
            if let Some(c) = &mut s.grass_cut {
                *c.blade_bind.get_mut() = None;
            }
        }
        log::info!(target: "render", "shaders: {n} sources rebuilt in {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
        Ok(n)
    }

    /// Pin the animation clock (water, grass wind) at `t` seconds, or let it run again (None):
    /// headless shots pin it at their sim time so a shot repeats byte for byte.
    pub fn pin_clock(&self, t: Option<f32>) {
        self.clock_pin.set(t);
    }

    /// REMASTER: the largest supported MSAA count up to `want`
    pub fn msaa_samples(&self, want: u32) -> u32 {
        self.msaa_counts.iter().copied().filter(|&n| n <= want).max().unwrap_or(1)
    }

    /// REMASTER: the sampler group for an anisotropy (the nearest level at or below it)
    fn aniso_bind(&self, a: u16) -> &wgpu::BindGroup {
        &self.aniso[RemasterView::ANISOTROPY_LEVELS.iter().rposition(|&l| l <= a).unwrap_or(0)]
    }

    /// REMASTER main-view targets for this frame (rebuilt on a size or option change).
    /// `size` is the output, `render` what the scene is drawn at (larger with SSAA, `render_size`).
    #[allow(clippy::too_many_arguments)]
    fn targets(&self, size: wgpu::Extent3d, render: wgpu::Extent3d, samples: u32, post: bool, hdr: bool, vblur: bool, ssao: bool, fogvol: bool, post_aa: PostAaKind, water: bool, dof: bool) -> std::cell::Ref<'_, Targets> {
        let key = (size, render, samples, post, hdr, vblur, ssao, fogvol, post_aa, water, dof);
        if self.targets.borrow().as_ref().is_none_or(|t| t.key != key) {
            log::debug!(target: "render", "render targets: built for {}x{} (render {}x{}, {samples} samples){}", size.width, size.height, render.width, render.height, if self.targets.borrow().is_some() { " again" } else { "" });
            let d = &self.device;
            let format = if hdr { HDR } else { self.color_format };
            let tex = |label, size, mips, samples, format, usage| {
                d.create_texture(&wgpu::TextureDescriptor { label: Some(label), size, mip_level_count: mips, sample_count: samples, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
            };
            let attach = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let scaled = render != size;
            let msaa = (samples > 1).then(|| {
                let c = tex("msaa colour", render, 1, samples, format, wgpu::TextureUsages::RENDER_ATTACHMENT);
                // (sampled by the passes that read the depth, and the lens flares' `flare_vis_pass`)
                let z = tex("msaa depth", render, 1, samples, DEPTH, attach);
                (c.create_view(&Default::default()), z.create_view(&Default::default()))
            });
            // (SSAA: the caller's depth is the output size, so the scene gets its own)
            let depth = ((vblur || ssao || fogvol || water || scaled || dof) && samples == 1).then(|| tex("blur depth", render, 1, 1, DEPTH, attach).create_view(&Default::default()));
            // the chain starts at half size and stops above 8 pixels
            let half = wgpu::Extent3d { width: (size.width / 2).max(1), height: (size.height / 2).max(1), depth_or_array_layers: 1 };
            let levels = (half.width.min(half.height) / 8).max(1).ilog2().clamp(1, BLOOM_LEVELS);
            let bloom_tex = hdr.then(|| tex("bloom", half, levels, 1, HDR, attach));
            let mips: Vec<wgpu::TextureView> = bloom_tex.iter().flat_map(|t| (0..levels).map(|m| t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: m, mip_level_count: Some(1), ..Default::default() }))).collect();
            let scene = post.then(|| {
                let t = tex("post scene", size, 1, 1, format, attach | wgpu::TextureUsages::COPY_SRC);
                let view = t.create_view(&Default::default());
                let p = self.post();
                let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("post"),
                    layout: &p.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: p.uniform.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(mips.first().unwrap_or(&p.no_bloom)) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&p.sampler) },
                    ],
                });
                (t, view, bind)
            });
            // REMASTER SSAA: the scene at the render size and the filter down to `scene`
            let hi = scaled.then(|| {
                let a = self.aa_pipes();
                let t = tex("ssaa scene", render, 1, 1, format, attach | wgpu::TextureUsages::COPY_SRC);
                let view = t.create_view(&Default::default());
                let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ssaa down"),
                    layout: &a.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&a.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: a.uniform.as_entire_binding() },
                    ],
                });
                (t, view, bind)
            });
            // REMASTER post AA: the post pass's output, in the swapchain format (13.3 A3)
            let ldr = matches!(post_aa, PostAaKind::Fxaa | PostAaKind::Smaa).then(|| {
                let a = self.aa_pipes();
                let t = tex("post aa input", size, 1, 1, self.color_format, attach);
                let view = t.create_view(&Default::default());
                let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fxaa"),
                    layout: &a.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&a.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: a.uniform.as_entire_binding() },
                    ],
                });
                (t, view, bind)
            });
            // REMASTER SMAA: edge and weight targets (13.4 phase 4)
            let smaa = ldr.as_ref().filter(|_| post_aa == PostAaKind::Smaa).map(|l| {
                let s = self.smaa_pipes();
                let edges = tex("smaa edges", size, 1, 1, wgpu::TextureFormat::Rg8Unorm, attach).create_view(&Default::default());
                let weights = tex("smaa weights", size, 1, 1, wgpu::TextureFormat::Rgba8Unorm, attach).create_view(&Default::default());
                let bind = |label, e: &wgpu::TextureView, w: &wgpu::TextureView| {
                    d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(label),
                        layout: &s.layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&l.1) },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(e) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(w) },
                            wgpu::BindGroupEntry { binding: 3, resource: s.uniform.as_entire_binding() },
                        ],
                    })
                };
                SmaaTargets { edges_bind: bind("smaa edges", &l.1, &l.1), weights_bind: bind("smaa weights", &edges, &l.1), blend_bind: bind("smaa blend", &l.1, &weights), edges, weights }
            });
            let bloom = scene.as_ref().filter(|_| hdr).map(|(_, view, _)| {
                let b = self.bloom_pipes();
                let group = |src: &wgpu::TextureView| {
                    d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("bloom"),
                        layout: &b.layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&b.sampler) },
                            wgpu::BindGroupEntry { binding: 2, resource: b.uniform.as_entire_binding() },
                        ],
                    })
                };
                let down = (0..mips.len()).map(|m| group(if m == 0 { view } else { &mips[m - 1] })).collect();
                let up = (0..mips.len().saturating_sub(1)).map(|m| group(&mips[m + 1])).collect();
                (mips, down, up)
            });
            let vblur = scene.as_ref().filter(|_| vblur).map(|_| {
                let b = self.vel_blur();
                // REMASTER (#690): the car shadows' factor as the main pass drew it (multisampled with MSAA, resolved for the blur)
                let shade = tex("car shadow factor", render, 1, 1, SHADE, attach).create_view(&Default::default());
                let shade_ms = (samples > 1).then(|| tex("car shadow factor msaa", render, 1, samples, SHADE, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()));
                let src = tex("blur source", render, 1, 1, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
                let vel = tex("car velocity", render, 1, 1, HDR, attach).create_view(&Default::default());
                let vel_depth = tex("car velocity depth", render, 1, 1, DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
                let z = msaa.as_ref().map(|m| &m.1).or(depth.as_ref()).expect("velocity blur depth");
                let motion = tex("blur motion", render, 1, 1, HDR, attach).create_view(&Default::default());
                let src_view = src.create_view(&Default::default());
                let group = |label, m: &wgpu::TextureView| d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &b.layouts[(samples > 1) as usize],
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&b.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(z) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&vel) },
                        wgpu::BindGroupEntry { binding: 4, resource: b.uniform.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&shade) },
                        wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(m) },
                    ],
                });
                let bind = group("velocity blur", &motion);
                let pre = group("velocity motion", &b.motion_dummy);
                VelTargets { src, vel, vel_depth, bind, motion, pre, shade, shade_ms }
            });
            // REMASTER ambient occlusion: reads the depth (sample 0 when multisampled)
            let ssao = ssao.then(|| {
                let s = self.ssao_pipes();
                let half = wgpu::Extent3d { width: (render.width / 2).max(1), height: (render.height / 2).max(1), depth_or_array_layers: 1 };
                let a = tex("ssao a", half, 1, 1, SSAO_FORMAT, attach).create_view(&Default::default());
                let b = tex("ssao b", half, 1, 1, SSAO_FORMAT, attach).create_view(&Default::default());
                let z = msaa.as_ref().map(|m| &m.1).or(depth.as_ref()).expect("ssao depth");
                let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
                let bind = |layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry]| d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("ssao"), layout, entries });
                SsaoTargets {
                    gtao: bind(&s.gtao_layouts[(samples > 1) as usize], &[entry(0, s.uniform.as_entire_binding()), entry(1, wgpu::BindingResource::TextureView(z))]),
                    blur_h: bind(&s.blur_layout, &[entry(2, wgpu::BindingResource::TextureView(&a))]),
                    blur_v: bind(&s.blur_layout, &[entry(2, wgpu::BindingResource::TextureView(&b))]),
                    apply: bind(&s.apply_layout, &[entry(0, s.uniform.as_entire_binding()), entry(2, wgpu::BindingResource::TextureView(&a)), entry(3, wgpu::BindingResource::Sampler(&s.sampler))]),
                    rt: self.rt.as_ref().map(|rt| bind(&rt.ao_groups[(samples > 1) as usize], &[entry(crate::rt::AO_U_BINDING, s.uniform.as_entire_binding()), entry(crate::rt::AO_DEPTH_BINDING, wgpu::BindingResource::TextureView(z))])),
                    a,
                    b,
                }
            });
            // REMASTER volumetric fog: reads the depth (sample 0 when multisampled)
            let vol = fogvol.then(|| {
                let z = msaa.as_ref().map(|m| &m.1).or(depth.as_ref()).expect("fog depth");
                self.volfog().apply_bind(d, z, samples)
            });
            // REMASTER TAA: history images and the passes' bind groups (the motion is the velocity
            // blur's target, built here when only TAA wants it)
            let taa = scene.as_ref().zip(vblur.as_ref()).filter(|_| post_aa == PostAaKind::Taa).map(|(sc, vt)| {
                let t = self.taa_pipes();
                let hist = [0, 1].map(|_| tex("taa history", size, 1, 1, format, attach).create_view(&Default::default()));
                let group = |label, cur: &wgpu::TextureView, h: &wgpu::TextureView| d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &t.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(cur) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(h) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&vt.motion) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&t.sampler) },
                        wgpu::BindGroupEntry { binding: 4, resource: t.uniform.as_entire_binding() },
                    ],
                });
                TaaTargets {
                    resolve: [group("taa resolve", &sc.1, &hist[0]), group("taa resolve", &sc.1, &hist[1])],
                    sharpen: [group("taa sharpen", &hist[0], &hist[0]), group("taa sharpen", &hist[1], &hist[1])],
                    hist,
                    read: Cell::new(0),
                    valid: Cell::new(false),
                }
            });
            // REMASTER water: a copy of the opaque scene at the render size, with the depth
            let water = water.then(|| {
                let w = self.water_gpu();
                let src = tex("water scene copy", render, 1, 1, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
                let z = msaa.as_ref().map(|m| &m.1).or(depth.as_ref()).expect("water depth");
                // REMASTER volumetric fog: the surface, drawn after the volume's apply pass, looks the volume up itself (#189)
                let fog = if fogvol { self.volfog().volume() } else { &w.no_fog };
                let bind = water_bind(d, &self.src.water_groups[(samples > 1) as usize], &src.create_view(&Default::default()), z, &w.parts, fog);
                WaterTargets { src, bind }
            });
            // REMASTER cine depth of field (#421): reads the scene as drawn (the SSAA one when there is one) and its depth
            let dof = hi.as_ref().or(scene.as_ref()).filter(|_| dof).map(|work| {
                let p = self.dof_pipes();
                let src = tex("dof source", render, 1, 1, HDR, attach).create_view(&Default::default());
                let z = msaa.as_ref().map(|m| &m.1).or(depth.as_ref()).expect("dof depth");
                let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
                let u = || entry(2, p.uniform.as_entire_binding());
                DofTargets {
                    coc: d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("dof coc"),
                        layout: &p.coc_layouts[(samples > 1) as usize],
                        entries: &[entry(0, wgpu::BindingResource::TextureView(&work.1)), entry(1, wgpu::BindingResource::TextureView(z)), u()],
                    }),
                    gather: d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("dof gather"), layout: &p.gather_layout, entries: &[entry(0, wgpu::BindingResource::TextureView(&src)), u()] }),
                    src,
                }
            });
            *self.targets.borrow_mut() = Some(Targets { key, msaa, depth, vblur, ssao, vol, scene, hi, ldr, smaa, taa, bloom, water, dof, soft: OnceCell::new(), lens: OnceCell::new() });
        }
        std::cell::Ref::map(self.targets.borrow(), |t| t.as_ref().unwrap())
    }

    fn post(&self) -> &Post {
        // REMASTER #597: built by the loading screen's worker (waited for, not built twice)
        if self.post.get().is_none() {
            self.adopt_race_warm(true);
        }
        self.post.get_or_init(|| post_pipeline(&self.device, self.color_format))
    }

    fn smaa_pipes(&self) -> &Smaa {
        self.smaa.get_or_init(|| smaa_pipeline(&self.device, self.color_format))
    }

    fn taa_pipes(&self) -> &Taa {
        self.taa.get_or_init(|| taa_pipeline(&self.device, self.color_format))
    }

    /// REMASTER TAA: the history is stale (TAA was not drawn this frame)
    fn taa_reset(&self) {
        if let Some(t) = self.targets.borrow().as_ref().and_then(|t| t.taa.as_ref()) {
            t.valid.set(false);
        }
    }

    /// REMASTER: the next frame is a camera cut (the cine render's shot changes, #151). No velocity blur, TAA or
    /// volumetric-fog history carries over from the frame before, even when the two cameras stand close together
    /// (the automatic check, `CUT_DISTANCE` / `CUT_COS`, misses those).
    pub fn cut(&self) {
        *self.prev_view.borrow_mut() = None;
        self.taa_reset();
        if let Some(vf) = self.volfog.get() {
            vf.reset();
        }
        // REMASTER Dynamic sky clouds: the cloud map is marched whole for the new camera
        if let Some(c) = self.cumulus.get() {
            c.cut();
        }
    }

    fn aa_pipes(&self) -> &Aa {
        self.aa.get_or_init(|| aa_pipeline(&self.device, self.color_format))
    }

    /// REMASTER SSAA: the size the scene is drawn at, `scale` times the output, never above the
    /// device's texture limit (a 4K output may not get the full scale).
    fn render_size(&self, out: wgpu::Extent3d, scale: f32) -> wgpu::Extent3d {
        let budget = (SSAA_MAX_PIXELS / (out.width.max(1) as f64 * out.height.max(1) as f64)).sqrt() as f32;
        let k = scale.min(budget).min(self.max_dim as f32 / out.width.max(out.height).max(1) as f32).max(1.0);
        let px = |n: u32| ((n as f32 * k).round() as u32).clamp(1, self.max_dim);
        wgpu::Extent3d { width: px(out.width), height: px(out.height), depth_or_array_layers: 1 }
    }

    /// REMASTER rain camera droplets (#201 phases 6b, 6c): `LensTargets` for a scene of `size` (its view `scene`).
    fn lens_targets(&self, size: wgpu::Extent3d, scene: &wgpu::TextureView) -> LensTargets {
        let d = &self.device;
        let half = wgpu::Extent3d { width: (size.width / 2).max(1), height: (size.height / 2).max(1), depth_or_array_layers: 1 };
        let levels = (half.width.min(half.height) / 4).max(1).ilog2().clamp(1, LENS_LEVELS);
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens mips"),
            size: half,
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let mips: Vec<wgpu::TextureView> = (0..levels).map(|m| tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: m, mip_level_count: Some(1), ..Default::default() })).collect();
        let b = self.bloom_pipes();
        let down = (0..levels as usize)
            .map(|m| {
                d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lens down"),
                    layout: &b.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(if m == 0 { scene } else { &mips[m - 1] }) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&b.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: b.uniform.as_entire_binding() },
                    ],
                })
            })
            .collect();
        let all = tex.create_view(&Default::default());
        let g = self.lens_gpu();
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens drops"),
            layout: &g.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: g.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&all) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&g.sampler) },
            ],
        });
        LensTargets { mips, down, bind }
    }

    /// REMASTER rain camera droplets (#201 phase 6c): `LensGpu`, built on the first frame with a wet lens.
    fn lens_gpu(&self) -> &LensGpu {
        self.lens.get_or_init(|| {
            let d = &self.device;
            let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("lens drops"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("lens.wgsl")) });
            let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
            let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("lens drops"),
                entries: &[
                    wgpu::BindGroupLayoutEntry { binding: 0, visibility: vf, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                    wgpu::BindGroupLayoutEntry { binding: 1, visibility: vf, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                    wgpu::BindGroupLayoutEntry { binding: 2, visibility: vf, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                ],
            });
            let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lens drops"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let uniform = d.create_buffer(&wgpu::BufferDescriptor { label: Some("lens drops"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("lens drops"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            });
            let pipe = |format| {
                d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("lens drops"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_drop"),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<LensDrop>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                        })],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_drop"),
                        targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                        compilation_options: Default::default(),
                    }),
                    primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            LensGpu { hdr: pipe(HDR), ldr: pipe(self.color_format), layout, uniform, sampler }
        })
    }

    fn bloom_pipes(&self) -> &Bloom {
        self.bloom.get_or_init(|| bloom_pipeline(&self.device))
    }

    /// REMASTER grass shader (shader.wgsl plus grass.wgsl; the Remaster layout, no bindings of
    /// its own), built on first use
    fn grass_shader(&self) -> &wgpu::ShaderModule {
        if self.grass.get().is_none() {
            self.adopt_race_warm(true);
        }
        self.grass.get_or_init(|| grass_module(&self.device, grass_text()))
    }

    /// REMASTER water resources (`WaterGpu`), built on first use
    fn water_gpu(&self) -> &WaterGpu {
        if self.water.get().is_none() {
            self.adopt_race_warm(true);
        }
        self.water.get_or_init(|| water_build(&self.device, &self.queue, &self.src.water_groups[0], water_texts()))
    }
}

/// REMASTER water: the shader text per depth kind (shader.wgsl plus water.wgsl; single, multisampled), made on the
/// caller's thread (`shaders::src` reads the tune overrides)
fn water_texts() -> [String; 2] {
    [false, true].map(|msaa| water_text(crate::shaders::scene(), msaa))
}

/// REMASTER ray tracing (#739): the water text on the traced scene shader (rt.wgsl in group 4, the water group staying
/// group 3), for the see-through glass's pipelines (`Gpu::rt_see_pipes`). Only compiles with ray queries.
fn water_rt_text(msaa: bool) -> String {
    water_text(crate::shaders::scene_rt_at(4), msaa)
}

fn water_text(scene: String, msaa: bool) -> String {
    let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
    // REMASTER rain (#201 phase 2): the wet road shares the water's group 3 and helpers
    // REMASTER glass reflections (#626 phase 3): and the glass's screen-space reflection pass
    format!("{}\n{}\n{}\n{}", scene, crate::shaders::src("water.wgsl").replace("DEPTH_TEX", ty), crate::shaders::src("wet.wgsl"), crate::shaders::src("glass_ssr.wgsl"))
}

/// REMASTER soft particles (#201 phase 4): the shader text per depth kind [single, multisampled] (shader.wgsl plus
/// soft.wgsl)
fn soft_texts() -> [String; 2] {
    [false, true].map(|msaa| {
        let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        format!("{}\n{}\n{}", crate::shaders::scene(), crate::shaders::src("soft.wgsl").replace("DEPTH_TEX", ty), crate::shaders::src("beam.wgsl"))
    })
}

/// REMASTER grass: the shader text (shader.wgsl plus grass.wgsl)
fn grass_text() -> String {
    format!("{}\n{}", crate::shaders::scene(), crate::shaders::src("grass.wgsl"))
}

fn grass_module(d: &wgpu::Device, text: String) -> wgpu::ShaderModule {
    d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("grass shader"), source: wgpu::ShaderSource::Wgsl(text.into()) })
}

/// REMASTER water resources (`Gpu::water_gpu`) from `water_texts`; `group` is `PipeSrc::water_groups[0]`. Any thread (#596).
fn water_build(d: &wgpu::Device, queue: &wgpu::Queue, group: &wgpu::BindGroupLayout, texts: [String; 2]) -> WaterGpu {
    let modules = texts.map(|src| d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("water shader"), source: wgpu::ShaderSource::Wgsl(src.into()) }));
    // tuxalin's maps (assets/textures/water, MIT): 512 squared RGBA with mips
    let detail = |label, bytes: &[u8]| {
        let (w, h, px) = crate::ui::decode_rgba_png(bytes).filter(|(w, h, _)| w == h && w.is_power_of_two()).expect("water detail map");
        let chain = mips_of(&px, w);
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: chain.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (lvl, data) in chain.iter().enumerate() {
            let size = (w >> lvl).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: lvl as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 4), rows_per_image: Some(size) },
                wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            );
        }
        tex.create_view(&Default::default())
    };
    let normal = detail("water normal", include_bytes!("../../../assets/textures/water/normal.png"));
    let foam = detail("water foam", include_bytes!("../../../assets/textures/water/foam.png"));
    let sampler = clamp_sampler(d, "water scene");
    let repeat = d.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("ocean waves"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let one = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
    let tex = |label, format| {
        d.create_texture(&wgpu::TextureDescriptor { label: Some(label), size: one, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default())
    };
    let no_fog = d
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("water no fog volume"),
            size: one,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let film = d
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("tyre film"),
            size: wgpu::Extent3d { width: FILM_SIZE, height: FILM_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let parts = WaterParts { normal, foam, sampler, film, ocean: crate::ocean_fft::OceanFft::new(d), repeat };
    let dummy = water_bind(d, group, &tex("water no scene", wgpu::TextureFormat::Rgba8Unorm), &tex("water no depth", DEPTH), &parts, &no_fog);
    WaterGpu { modules, parts, no_fog, dummy, film_state: RefCell::new(FilmState::default()) }
}

impl Gpu {
    /// REMASTER grass trail (#158): the pipelines of trail.wgsl into the R8 trail texture.
    /// `relax` subtracts the frame's step from the whole texture (blend dst - src), `stamp`
    /// writes the car footprints with max blending; both read one small uniform
    /// (`TrailUniform`: the edge map's transform, the step, the sim time).
    fn trail_gpu(&self) -> &TrailGpu {
        self.trail.get_or_init(|| {
            let d = &self.device;
            let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("grass trail"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("trail.wgsl")) });
            let group = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("grass trail"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                }],
            });
            let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("grass trail"), bind_group_layouts: &[Some(&group)], immediate_size: 0 });
            let uniform = d.create_buffer(&wgpu::BufferDescriptor { label: Some("grass trail"), size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("grass trail"), layout: &group, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }] });
            let pipe = |label, vs, fs, op: wgpu::BlendOperation, buffers: &[Option<wgpu::VertexBufferLayout>]| {
                let blend = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: op };
                d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), buffers, compilation_options: Default::default() },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fs),
                        targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R8Unorm, blend: Some(wgpu::BlendState { color: blend, alpha: blend }), write_mask: wgpu::ColorWrites::RED })],
                        compilation_options: Default::default(),
                    }),
                    primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            let stamp_layout = wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<TrailStamp>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2],
            };
            let film_uniform = d.create_buffer(&wgpu::BufferDescriptor { label: Some("tyre film"), size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let film_bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("tyre film"), layout: &group, entries: &[wgpu::BindGroupEntry { binding: 0, resource: film_uniform.as_entire_binding() }] });
            TrailGpu {
                relax: pipe("grass trail relax", "vs_relax", "fs_relax", wgpu::BlendOperation::ReverseSubtract, &[]),
                stamp: pipe("grass trail stamp", "vs_stamp", "fs_stamp", wgpu::BlendOperation::Max, &[Some(stamp_layout.clone())]),
                film_stamp: pipe("tyre film stamp", "vs_film", "fs_film", wgpu::BlendOperation::Max, &[Some(stamp_layout)]),
                uniform,
                bind,
                film_uniform,
                film_bind,
            }
        })
    }

    /// REMASTER rain (#201 phase 4): bring the tyre film to the frame's sim time, as `trail_pass` does the grass trail: it
    /// refills by `(now - last) / FILM_REFILL` (R8 steps, the remainder carried), then the stamps newer than the last
    /// frame go in. The window (`FILM_SIZE` texels of `FILM_TEXEL`) sits `FILM_AHEAD` in front of the camera; once that
    /// spot is `FILM_SHIFT` away from its centre, or the clock went back, it moves there, is cleared and every stamp of
    /// `f.film` is drawn again (pre-aged by the shader). Returns the window's transform for `Globals::film`.
    fn film_pass(&self, enc: &mut wgpu::CommandEncoder, f: &Frame, cam: &Camera) -> [f32; 4] {
        let w = self.water_gpu();
        let span = FILM_SIZE as f32 * FILM_TEXEL;
        let fwd = cam.forward();
        let want = Vec2::new(cam.pos.x, cam.pos.z) + Vec2::new(fwd.x, fwd.z).normalize_or_zero() * FILM_AHEAD.get();
        let mut st = w.film_state.borrow_mut();
        let now = f.sim_time;
        let moved = st.centre.is_none_or(|c| c.distance(want) > FILM_SHIFT.get());
        let (clear, since) = match st.time {
            Some(t) if now >= t && !moved => (false, t),
            _ => (true, f32::NEG_INFINITY),
        };
        if clear {
            st.centre = Some(want);
        }
        let c = st.centre.unwrap_or(want);
        let map = [c.x - span * 0.5, c.y - span * 0.5, 1.0 / span, 1.0 / span];
        let refill = FILM_REFILL.get().max(0.01);
        let step = if clear { 0.0 } else { ((now - since) / refill + st.carry).min(1.0) };
        let quantised = (step * 255.0).floor() / 255.0;
        st.carry = if clear { 0.0 } else { step - quantised };
        st.time = Some(now);
        drop(st);
        let first = f.film.partition_point(|t| t.time <= since);
        let stamps = &f.film[first..];
        if !clear && quantised <= 0.0 && stamps.is_empty() {
            return map;
        }
        let t = self.trail_gpu();
        self.queue.write_buffer(&t.film_uniform, 0, bytemuck::cast_slice(&[map, [quantised, now, 1.0 / refill, 0.0]]));
        let buf = (!stamps.is_empty()).then(|| self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("tyre film stamps"), contents: bytemuck::cast_slice(stamps), usage: wgpu::BufferUsages::VERTEX }));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tyre film"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &w.parts.film,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.film_bind, &[]);
        if !clear && quantised > 0.0 {
            pass.set_pipeline(&t.relax);
            pass.draw(0..3, 0..1);
        }
        if let Some(b) = &buf {
            pass.set_pipeline(&t.film_stamp);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..6, 0..stamps.len() as u32);
        }
        map
    }

    /// REMASTER rain (#201 phase 4): the tyre-film window's transform as the main view last left it (0 = none yet).
    fn film_map(&self) -> [f32; 4] {
        let span = FILM_SIZE as f32 * FILM_TEXEL;
        self.water.get().and_then(|w| w.film_state.borrow().centre).map_or([0.0; 4], |c| [c.x - span * 0.5, c.y - span * 0.5, 1.0 / span, 1.0 / span])
    }

    /// REMASTER grass trail (#158): bring the trail texture to the frame's sim time. The whole
    /// texture decays by `(now - last) / TRAIL_RELAX` (in R8 steps, the remainder carried), then
    /// the footprints newer than the last frame are stamped. A clock that went back (rewind,
    /// restart) or a fresh texture clears it and replays every footprint of `f.trail`
    /// (pre-aged by the shader), so a headless shot after seconds of sim has its trails too.
    fn trail_pass(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, f: &Frame) {
        let Some((_, view)) = &s.grass_trail else { return };
        let Some((map, _)) = s.grass_edge else { return };
        let mut st = s.trail.borrow_mut();
        let now = f.sim_time;
        let (clear, since) = match st.time {
            Some(t) if now >= t => (false, t),
            _ => (true, f32::NEG_INFINITY),
        };
        let step = if clear { 0.0 } else { ((now - since) / TRAIL_RELAX.get() + st.carry).min(1.0) };
        let quantised = (step * 255.0).floor() / 255.0;
        st.carry = if clear { 0.0 } else { step - quantised };
        st.time = Some(now);
        drop(st);
        let first = f.trail.partition_point(|t| t.time <= since);
        let stamps = &f.trail[first..];
        if !clear && quantised <= 0.0 && stamps.is_empty() {
            return;
        }
        let t = self.trail_gpu();
        self.queue.write_buffer(&t.uniform, 0, bytemuck::cast_slice(&[map, [quantised, now, 1.0 / TRAIL_RELAX.get(), 0.0]]));
        let buf = (!stamps.is_empty()).then(|| self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("grass trail stamps"), contents: bytemuck::cast_slice(stamps), usage: wgpu::BufferUsages::VERTEX }));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grass trail"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.bind, &[]);
        if !clear && quantised > 0.0 {
            pass.set_pipeline(&t.relax);
            pass.draw(0..3, 0..1);
        }
        if let Some(b) = &buf {
            pass.set_pipeline(&t.stamp);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..6, 0..stamps.len() as u32);
        }
    }

    /// REMASTER Ultra grass blades: the placement pipeline, the record and indirect-args buffers
    /// and the draw's record group, built on first use (64 MB of records, kept alive).
    fn blade_gpu(&self) -> &BladeGpu {
        self.blades.get_or_init(|| {
            use crate::procgen::grass::{BLADE_SEGMENTS, ULTRA_MAX_BLADES};
            let d = &self.device;
            let compute = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("grass blade placement"),
                layout: Some(&self.src.blade_compute_layout),
                module: self.grass_shader(),
                entry_point: Some("cs_blades"),
                compilation_options: wgpu::PipelineCompilationOptions { constants: &blade_constants(), ..Default::default() },
                cache: None,
            });
            let records = d.create_buffer(&wgpu::BufferDescriptor { label: Some("grass blade records"), size: ULTRA_MAX_BLADES as u64 * 32, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
            let args = wgpu::util::DrawIndirectArgs { vertex_count: 2 * (BLADE_SEGMENTS + 1), instance_count: 0, first_vertex: 0, first_instance: 0 };
            let args = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("grass blade args"), contents: args.as_bytes(), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST });
            let read_bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("grass blades read"), layout: &self.src.blade_read_group, entries: &[wgpu::BindGroupEntry { binding: 3, resource: records.as_entire_binding() }] });
            BladeGpu { compute, draw: Default::default(), records, args, read_bind }
        })
    }

    /// REMASTER Ultra grass blades: the draw pipeline for a target (strips pulled from the
    /// records, depth tested and written, both faces, no blend); `shade`: with the car shadows' factor target (#690,
    /// `fs_blade_shade`).
    fn blade_pipe(&self, samples: u32, hdr: bool, shade: bool) -> &wgpu::RenderPipeline {
        let bg = self.blade_gpu();
        bg.draw[shade as usize][hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            let constants = blade_constants();
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("grass blades"),
                layout: Some(&self.src.blade_draw_layout),
                vertex: wgpu::VertexState { module: self.grass_shader(), entry_point: Some("vs_blade"), compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() }, buffers: &[] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: self.grass_shader(),
                    entry_point: Some(if shade { "fs_blade_shade" } else { "fs_blade" }),
                    compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL }), Some(wgpu::ColorTargetState { format: SHADE, blend: None, write_mask: wgpu::ColorWrites::ALL })][..1 + shade as usize],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// REMASTER rain (#201 phases 3, 4b): the rain streaks' and spray drops' shader module and pipelines.
    fn rain_gpu(&self) -> &RainGpu {
        self.rain.get_or_init(|| RainGpu {
            // (the spray drops' fragment stage is in the same module: one compile)
            module: self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("rain shader"), source: wgpu::ShaderSource::Wgsl(format!("{}\n{}\n{}", crate::shaders::scene(), crate::shaders::src("rain.wgsl"), crate::shaders::src("spray.wgsl")).into()) }),
            draw: Default::default(),
            spray: Default::default(),
        })
    }

    /// REMASTER rain streaks (#201 phase 3): the draw pipeline for a target: a four-vertex strip per drop pulled from the
    /// instance index (rain.wgsl), alpha blended, depth tested and not written, both faces.
    fn rain_pipe(&self, samples: u32, hdr: bool) -> &wgpu::RenderPipeline {
        let rg = self.rain_gpu();
        rg.draw[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rain streaks"),
                layout: Some(&self.src.remaster_layout),
                vertex: wgpu::VertexState { module: &rg.module, entry_point: Some("vs_rain"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &rg.module,
                    entry_point: Some("fs_rain"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::COLOR })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// REMASTER wheel spray (#201 phase 4b): the spray drops' streaks for a target, CPU quads (`drop_quads`) through
    /// `vs_remaster` into spray.wgsl `fs_spray`, alpha blended, depth tested and not written, both faces.
    fn spray_pipe(&self, samples: u32, hdr: bool) -> &wgpu::RenderPipeline {
        let rg = self.rain_gpu();
        rg.spray[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            let vbuf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &SCENE_ATTRS };
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("spray drops"),
                layout: Some(&self.src.remaster_layout),
                vertex: wgpu::VertexState { module: &rg.module, entry_point: Some("vs_remaster"), compilation_options: Default::default(), buffers: &[Some(vbuf)] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &rg.module,
                    entry_point: Some("fs_spray"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::COLOR })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    fn soft_gpu(&self) -> &SoftGpu {
        self.soft.get_or_init(|| SoftGpu {
            modules: soft_texts().map(|t| self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("soft particles shader"), source: wgpu::ShaderSource::Wgsl(t.into()) })),
            draw: Default::default(),
            beam: Default::default(),
        })
    }

    /// REMASTER lighthouse beams (#676): the soft pass's beam pipeline (beam.wgsl `vs_beam` / `fs_beam` over `beam_hull`s),
    /// added, depth not tested (`fs_beam` clips at the depth it reads) nor written, both faces (`fs_beam` keeps the far one).
    fn beam_pipe(&self, samples: u32, hdr: bool) -> &wgpu::RenderPipeline {
        let sg = self.soft_gpu();
        let msaa = (samples > 1) as usize;
        sg.beam[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            let vbuf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<BeamVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &BEAM_ATTRS };
            let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lighthouse beams"),
                layout: Some(&self.src.soft_layouts[msaa]),
                vertex: wgpu::VertexState { module: &sg.modules[msaa], entry_point: Some("vs_beam"), compilation_options: Default::default(), buffers: &[Some(vbuf)] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::Always), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &sg.modules[msaa],
                    entry_point: Some("fs_beam"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState { color: add, alpha: keep }), write_mask: wgpu::ColorWrites::COLOR })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// REMASTER soft particles (#201 phase 4): the smoke pipeline of the main view's soft pass (`Pass::Smoke`'s, with
    /// `fs_smoke_soft` reading the depth).
    fn soft_smoke_pipe(&self, samples: u32, hdr: bool) -> &wgpu::RenderPipeline {
        let sg = self.soft_gpu();
        let msaa = (samples > 1) as usize;
        sg.draw[hdr as usize][samples.ilog2() as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            let vbuf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &SCENE_ATTRS };
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("soft smoke"),
                layout: Some(&self.src.soft_layouts[msaa]),
                vertex: wgpu::VertexState { module: &sg.modules[msaa], entry_point: Some("vs_remaster"), compilation_options: Default::default(), buffers: &[Some(vbuf)] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &sg.modules[msaa],
                    entry_point: Some("fs_smoke_soft"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// REMASTER Ultra grass blades (18-grass.md "Ultra"): place this frame's blades. The args'
    /// instance count is zeroed in the encoder, then `cs_blades` walks the grass triangles (one
    /// workgroup row per triangle, `BLADE_SLICES` workgroups each) and appends a record per
    /// blade cell it keeps, counting into the args that the main pass draws indirectly.
    fn blade_pass(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, fill: bool) {
        let grass = s.grass(fill);
        let (Some((verts, n)), Some(shares)) = (grass.verts, grass.split) else { return };
        let bg = self.blade_gpu();
        let mut bind = grass.blade_bind.borrow_mut();
        let bind = bind.get_or_insert_with(|| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("grass blades"),
                layout: &self.src.blade_group,
                entries: &[
                    wgpu::BindGroupEntry { binding: 1, resource: verts.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: bg.records.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: bg.args.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: shares.as_entire_binding() },
                ],
            })
        });
        // instance_count = 0 (the second u32 of the args)
        enc.clear_buffer(&bg.args, 4, Some(4));
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("grass blade placement"), timestamp_writes: None });
        pass.set_pipeline(&bg.compute);
        pass.set_bind_group(0, &s.bind, &[]);
        pass.set_bind_group(1, &*bind, &[]);
        pass.set_bind_group(3, &s.grass_bind, &[]);
        let tris = n / 3;
        pass.dispatch_workgroups(tris.min(BLADE_DISPATCH_W), tris.div_ceil(BLADE_DISPATCH_W), BLADE_SLICES);
    }

    fn atmosphere(&self) -> &crate::atmosphere::Atmosphere {
        self.atmosphere.get_or_init(|| crate::atmosphere::Atmosphere::new(&self.device))
    }

    /// REMASTER Dynamic sky clouds (holds views of the atmosphere's captures: dropped with it)
    fn cumulus(&self) -> &crate::cumulus::Cumulus {
        // REMASTER #597: the clouds the loading screen's worker is building are waited for, not built twice
        if self.cumulus.get().is_none() {
            self.adopt_race_warm(true);
        }
        self.cumulus.get_or_init(|| {
            let atm = self.atmosphere();
            cumulus_build(&self.device, &self.queue, atm.clear_view(), atm.composed_target(), &self.src.sky_group, &self.cloud_shade)
        })
    }

    fn volfog(&self) -> &crate::volfog::VolFog {
        self.volfog.get_or_init(|| {
            let m = self.shaft_map();
            crate::volfog::VolFog::new(&self.device, &m.view, &m.sampler, &self.cloud_shade)
        })
    }

    fn ssao_pipes(&self) -> &Ssao {
        // REMASTER #597: built by the loading screen's worker (waited for, not built twice)
        if self.ssao.get().is_none() {
            self.adopt_race_warm(true);
        }
        self.ssao.get_or_init(|| ssao_pipeline(&self.device))
    }

    /// Lens-flare visibility (flarevis.wgsl, both modes; #123): after the opaque scene, each
    /// light's flare quads in `verts` are scaled by the share of depth taps round the light that
    /// the drawn scene leaves open [design choice: the original only tests the halo's cell]. The
    /// depth, not the COL: collision walls stand taller than the drawn ones and hid lamps in plain
    /// view; cars and colour-keyed texels now hide a lamp as drawn.
    fn flare_vis_pass(&self, enc: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, msaa: bool, verts: &wgpu::Buffer, lights: &[FlareLight], far: f32) {
        // REMASTER #597: the main view's kind is built by the loading screen's worker (waited for, not built twice)
        if self.flare_vis[msaa as usize].get().is_none() {
            self.adopt_race_warm(true);
        }
        let (layout, pipe) = self.flare_vis[msaa as usize].get_or_init(|| flare_vis_build(&self.device, msaa));
        let d = &self.device;
        let params = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("flare visibility"), contents: bytemuck::cast_slice(&[NEAR, far, FLARE_CLEARANCE.get(), 0.0]), usage: wgpu::BufferUsages::UNIFORM });
        let lights_buf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("flare lights"), contents: bytemuck::cast_slice(lights), usage: wgpu::BufferUsages::STORAGE });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flare visibility"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: lights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: verts.as_entire_binding() },
            ],
        });
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("flare visibility"), timestamp_writes: None });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((lights.len() as u32).div_ceil(64), 1, 1);
    }

    /// REMASTER: the pipeline that multiplies the scene by the occlusion, for a sample count and
    /// output (the pass has the scene's depth attached, so the pipeline declares it, unused)
    fn ssao_apply(&self, samples: u32, hdr: bool) -> &wgpu::RenderPipeline {
        let s = self.ssao_pipes();
        s.apply[samples.ilog2() as usize][hdr as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("ssao apply"), bind_group_layouts: &[Some(&s.apply_layout)], immediate_size: 0 });
            // scene * visibility
            let multiply = wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Src, operation: wgpu::BlendOperation::Add },
                alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            };
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ssao apply"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &s.shaders[0], entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::Always), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &s.shaders[0],
                    entry_point: Some("fs_apply"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(multiply), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    fn dof_pipes(&self) -> &DofPipes {
        self.dof.get_or_init(|| dof_pipeline(&self.device, self.color_format))
    }

    fn vel_blur(&self) -> &VelBlur {
        self.vel_blur.get_or_init(|| vel_blur_pipeline(&self.device))
    }
}

/// REMASTER sky dome (09-remaster 9.32): the dome this view draws, if any: the HDRI's (Remaster, Sky image HDRI, and
/// the track has `remaster/sky/trackNN.exr`) or the Dynamic sky's (#439; once `Gpu::update_sky` has bound its capture).
/// The tron cheat's Neon grid takes the HDRI for Dynamic too.
fn dome_sun(v: &View, s: &GpuScene) -> Option<crate::sky::Dome> {
    if v.mode != RenderMode::Remaster {
        return None;
    }
    match v.remaster.sky {
        SkySource::Classic => None,
        SkySource::Dynamic if !s.tron => s.sky_dyn.filter(|_| s.dome_bound == SkySource::Dynamic).map(|d| d.0),
        _ => s.dome.filter(|_| s.dome_bound == SkySource::Hdri),
    }
}

/// REMASTER the view draws the Dynamic sky (#439): its sun disc (`Globals::sky_sun`), else None.
fn dynamic_sun(v: &View, s: &GpuScene) -> Option<[f32; 4]> {
    (v.mode == RenderMode::Remaster && v.remaster.sky == SkySource::Dynamic && !s.tron && s.dome_bound == SkySource::Dynamic).then_some(s.sky_dyn?.1)
}

/// REMASTER the dome's turn (radians, `fog3.y`) and exposure scale (`fog3.z`). HDRI: the track's sun azimuth over the
/// image's plus the F11 / sky.cfg turn, and the F11 + sky.cfg exposure. Dynamic (`follow_sun` off, the capture is drawn
/// around the track's own sun): no turn, the recipe's exposure.
fn dome_turn_scale(v: &View, s: &GpuScene, d: &crate::sky::Dome) -> (f32, f32) {
    if !d.follow_sun && dynamic_sun(v, s).is_some() {
        return (0.0, d.exposure.exp2());
    }
    (s.look.sun_dir[0].atan2(-s.look.sun_dir[2]) - d.sun_azimuth + (v.remaster.sky_tune.yaw + d.yaw).to_radians(), (v.remaster.sky_tune.exposure + d.exposure).exp2())
}

/// REMASTER Dynamic sky (#439): the dome and the sun disc of a built atmosphere. The dome's sun is the view's (the track's,
/// or the recipe's `sun_place`, #635; `follow_sun` off: cars and shadows already have it), its exposure the recipe's; the disc's radiance is the sun's light at the camera over the
/// disc's solid angle.
fn dynamic_dome(r: &crate::sky_dyn::Recipe, sun_dir: [f32; 3], b: &crate::atmosphere::Baked) -> (crate::sky::Dome, [f32; 4]) {
    let dome = crate::sky::Dome {
        sun_azimuth: sun_dir[0].atan2(-sun_dir[2]),
        sun_elevation: sun_dir[1].clamp(-1.0, 1.0).asin(),
        horizon: b.horizon,
        sh: b.sh,
        yaw: 0.0,
        exposure: r.exposure,
        follow_sun: false,
    };
    let radius = (r.sun_size.max(0.0) * 0.5).to_radians();
    let disc = if radius > 0.0 {
        let solid = std::f32::consts::TAU * (1.0 - radius.cos());
        let k = r.exposure.exp2() / solid;
        [b.sun[0] * k, b.sun[1] * k, b.sun[2] * k, radius.cos()]
    } else {
        [0.0; 4]
    };
    (dome, disc)
}

/// REMASTER Dynamic sky moon (#630) [design choice]: the recipe's moon as `Globals::sky_moon` rows (the view's pixel size in
/// [1].w is filled in per view), None without one. The direction is the recipe's azimuth (clockwise from the game's +z, the
/// renderer's z is the game's negated, as `SkyWeather::of`) and elevation; the disc's up is the world's up on the tangent
/// plane. The light lies at the phase angle `acos(2 phase - 1)` from the viewer, on the bright limb's side:
/// (sin a sin limb, sin a cos limb, cos a). [3].x: the relief's height scale (phase 2).
fn moon_rows(r: &crate::sky_dyn::Recipe) -> Option<[[f32; 4]; 4]> {
    if r.moon_size.is_nan() || r.moon_size <= 0.0 {
        return None;
    }
    let (az, el) = (r.moon_azimuth.to_radians(), r.moon_elevation.clamp(-89.0, 89.0).to_radians());
    let m = Vec3::new(az.sin() * el.cos(), el.sin(), -az.cos() * el.cos());
    let up = (Vec3::Y - m * m.y).normalize();
    let (a, limb) = ((2.0 * r.moon_phase.clamp(0.0, 1.0) - 1.0).acos(), r.moon_limb.to_radians());
    let l = Vec3::new(a.sin() * limb.sin(), a.sin() * limb.cos(), a.cos());
    let radius = (r.moon_size * 0.5).to_radians();
    Some([[m.x, m.y, m.z, radius.sin()], [up.x, up.y, up.z, 0.0], [l.x, l.y, l.z, r.moon_gain * r.exposure.exp2()], [r.moon_relief.max(0.0), 0.0, 0.0, 0.0]])
}

/// REMASTER Dynamic sky stars (#630 phase 3) [design choice]: the recipe's stars as `Globals::sky_star` rows (the time in
/// [4].x and the view's half size in [4].zw are filled in per view), None without them. The rotation puts the sky
/// seen from `StarLatitude` with north at `StarNorth` at the sidereal angle `StarTurn` (`stars::world_from_equatorial`).
fn star_rows(r: &crate::sky_dyn::Recipe) -> Option<[[f32; 4]; 5]> {
    if r.star_gain.is_nan() || r.star_gain <= 0.0 {
        return None;
    }
    let m = crate::stars::world_from_equatorial(r.star_north, r.star_latitude.clamp(-90.0, 90.0), r.star_turn);
    // world -> equatorial is the transpose: its rows are these columns
    let (x, y, z) = (m.x_axis, m.y_axis, m.z_axis);
    Some([
        [x.x, x.y, x.z, r.star_gain * r.exposure.exp2()],
        [y.x, y.y, y.z, r.star_limit],
        [z.x, z.y, z.z, 0.0],
        [r.star_twinkle.max(0.0), r.star_twinkle_speed.max(0.0), r.star_moon_dim.max(0.0), r.star_moon_reach.max(0.1).to_radians()],
        [0.0, crate::stars::MARGIN_DEG.to_radians(), 0.0, 0.0],
    ])
}

/// The lens-flare visibility pass's layout and pipeline (flarevis.wgsl) for a depth kind (`Gpu::flare_vis_pass`, or the
/// `warm_race` worker, #597).
fn flare_vis_build(d: &wgpu::Device, msaa: bool) -> (wgpu::BindGroupLayout, wgpu::ComputePipeline) {
    let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("flare visibility"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("flarevis.wgsl").replace("DEPTH_TEX", ty).into()) });
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
    let storage = |read_only| wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None };
    let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("flare visibility"),
        entries: &[
            entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa }),
            entry(1, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
            entry(2, storage(true)),
            entry(3, storage(false)),
        ],
    });
    let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("flare visibility"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let pipe = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("flare visibility"), layout: Some(&pl), module: &module, entry_point: Some("cs_flare_vis"), compilation_options: Default::default(), cache: None });
    (layout, pipe)
}

/// REMASTER Dynamic sky clouds with the moon's discs and the star grid (`Gpu::cumulus`, or the `warm_race` worker, #597):
/// `clear` / `target` are the atmosphere's `clear_view` / `composed_target`.
fn cumulus_build(d: &wgpu::Device, queue: &wgpu::Queue, clear: wgpu::TextureView, target: wgpu::TextureView, sky_group: &wgpu::BindGroupLayout, shade: &wgpu::TextureView) -> crate::cumulus::Cumulus {
    let disc = disc_texture(d, queue, include_bytes!("../../../assets/sky/moon/moon_albedo.png"), "moon disc");
    let relief = disc_texture(d, queue, include_bytes!("../../../assets/sky/moon/moon_relief.png"), "moon relief");
    let stars = star_texture(d, queue);
    crate::cumulus::Cumulus::new(d, queue, clear, target, sky_group, shade, [&disc, &relief, &stars])
}

/// REMASTER Dynamic sky stars (#630 phase 3): the catalogue's cube grid (`stars.rs`, shader `star_grid`).
fn star_texture(d: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let n = crate::stars::GRID;
    let data = crate::stars::grid(&crate::stars::Star::list());
    let tex = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("star grid"),
        size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: crate::stars::LAYERS },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 16), rows_per_image: Some(n) },
        wgpu::Extent3d { width: n, height: n, depth_or_array_layers: crate::stars::LAYERS },
    );
    tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
}

/// REMASTER Dynamic sky moon (#630): a baked disc of `assets/sky/moon/` with its box mips: the albedo (gamma bytes, `moon_tex`)
/// or the relief (phase 2: tangent normal and height, `moon_relief`; box mips average them, which is what the shader expects).
fn disc_texture(d: &wgpu::Device, queue: &wgpu::Queue, png: &[u8], label: &str) -> wgpu::TextureView {
    let (w, h, px) = crate::ui::decode_rgba_png(png).filter(|(w, h, _)| w == h && w.is_power_of_two()).expect(label);
    let chain = mips_of(&px, w);
    let tex = d.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (lvl, data) in chain.iter().enumerate() {
        let size = (w >> lvl).max(1);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: lvl as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 4), rows_per_image: Some(size) },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
    }
    tex.create_view(&Default::default())
}

/// REMASTER menu car preview (`Frame::studio`) [design choice]: the Car screen mockup's turntable light
/// (`reference_materials/car-overhaul/assets/car.js` `TT.draw`): a neutral white key light fixed to the
/// camera, towards the light (-0.42, 0.78, -0.46) in the view's right / up / forward (upper left, on the
/// camera's side of the car), with its diffuse gain and a grey fill. Gamma-space gains like the Classic
/// light model. The env cube is linear light: grey sides, a bright top, a dark floor.
const STUDIO_KEY_DIR: [f32; 3] = [-0.42, 0.78, -0.46];
motor_tune::tunable! {
    /// Car preview studio: diffuse gain of the key light (gamma space).
    /// range: 0..3
    /// area: Graphics/Studio
    STUDIO_KEY: f32 = 0.85;
    /// Car preview studio: grey fill light.
    /// range: 0..3
    /// area: Graphics/Studio
    STUDIO_FILL: f32 = 0.52;
    /// Car preview studio: specular gain.
    /// range: 0..3
    /// area: Graphics/Studio
    STUDIO_SPEC: f32 = 1.0;
    /// Car preview studio env cube: brightness of the grey sides (linear light).
    /// range: 0..2
    /// area: Graphics/Studio
    STUDIO_SIDE: f64 = 0.16;
    /// Car preview studio env cube: brightness of the top.
    /// range: 0..4
    /// area: Graphics/Studio
    STUDIO_TOP: f64 = 1.1;
    /// Car preview studio env cube: brightness of the floor.
    /// range: 0..1
    /// area: Graphics/Studio
    STUDIO_FLOOR: f64 = 0.03;
}

/// `look` with the studio's light for a camera: neutral key and fill, no fog.
fn studio_look(look: &mut crate::scene::Look, cam: &Camera) {
    let [x, y, z] = STUDIO_KEY_DIR;
    look.sun_dir = (cam.right() * x + cam.up() * y + cam.forward() * z).normalize().to_array();
    (look.sun, look.object_ambient, look.specular) = ([STUDIO_KEY.get(); 3], [STUDIO_FILL.get(); 3], STUDIO_SPEC.get());
}

/// The track's lighting; with a dome and `SkyTune::sun` the sun direction is the one of the
/// HDRI's sun: the track's azimuth (plus the dome's turn, which carries the visible sun) at the
/// image's elevation [design choice]. The pre-lit world keeps its baked light.
fn sky_look(v: &View, s: &GpuScene) -> crate::scene::Look {
    let mut l = placed_sun(v, look_for_dome(v, dome_sun(v, s), s.look), s.tron);
    // REMASTER time of day, night tracks by day (#444 phase 7 stage C): the track's own light is the city's from above; it
    // keeps its direction and never gets brighter than at the track's own twilight, the day's sun comes in by `lift` below;
    // #722: its direction is the race's without a time (`own_sun_dir`, a `SunPlace` line included)
    let night_day = night_by_day(v, &s.look, s.tron);
    let by_day = night_day && dynamic_sun(v, s).is_some();
    let time_dir = l.sun_dir;
    // (#722: also on the frame before `update_sky` binds the Dynamic sky, where the probes bake, when the night is the own or
    // darker: there the bound frames keep the own sun too; the day side keeps the time's sun there, as before)
    if by_day || (night_day && night_of(v, &s.look, s.tron).lift <= 0.0) {
        l.sun_dir = own_sun_dir(v, &s.look);
    }
    // REMASTER rain (#201): under the HDRI and Classic skies the overcast takes a share of the sun (the Dynamic sky's
    // clouds dim it by themselves, `cloud_lit`); the look's gains are gamma space
    if let Some(w) = rain_look(v, s).filter(|_| dynamic_sun(v, s).is_none()) {
        let k = overcast_sun_left(w.overcast, 1.0 - s.night.amount).powf(1.0 / GAMMA);
        l.sun = l.sun.map(|c| c * k);
        l.specular *= k;
    }
    // REMASTER Dynamic sky, a sun placed by hand (#636): the gains are linear light, the look's are gamma-space gains;
    // `sky_sh` takes its brightness from `object_ambient`, so the SH ambient scales by exactly `ambient`
    if let Some(mut k) = s.sky_gain.filter(|_| dynamic_sun(v, s).is_some()) {
        if by_day {
            (k.sun, k.ambient) = (k.sun.map(|c| c.min(1.0)), k.ambient.min(1.0));
        }
        let g = |x: f32| x.max(0.0).powf(1.0 / GAMMA);
        l.sun = std::array::from_fn(|i| l.sun[i] * g(k.sun[i]));
        l.specular *= g(luma709(k.sun));
        l.object_ambient = l.object_ambient.map(|c| c * g(k.ambient));
    }
    // REMASTER night versions (#444 phase 5 stage B): a sun placed under the horizon hands the light over to the moon
    if let Some(m) = moon_light(v, &s.look, s.tron).filter(|_| dynamic_sun(v, s).is_some()) {
        l = moonlit(l, &m);
    }
    if let Some(d) = s.day_ref.filter(|_| by_day && s.night.lift > 0.0) {
        l = day_lit(l, time_dir, &d, s.night.lift);
    }
    l
}

/// REMASTER time of day, night tracks by day (#444 phase 7 stage C) [design choice]: `l` (the night track's own light) handed
/// over to a day's by `lift`: a day track's light (`DAY_REF_SUN`, `_AMBIENT`, `_SPEC`) times the time's sun and sky over the
/// clear Earth sky's at `DAY_REF_ELEVATION` (`d`, linear; the look's gains are gamma space), from the time's sun `dir`.
fn day_lit(mut l: crate::scene::Look, dir: [f32; 3], d: &SunGain, lift: f32) -> crate::scene::Look {
    let w = lift.clamp(0.0, 1.0);
    let g = |x: f32| x.max(0.0).powf(1.0 / GAMMA);
    let mix = |a: f32, b: f32| a + (b - a) * w;
    l.sun_dir = day_dir(l.sun_dir, dir, w);
    l.sun = std::array::from_fn(|i| mix(l.sun[i], DAY_REF_SUN.get().max(0.0) * g(d.sun[i])));
    l.object_ambient = l.object_ambient.map(|c| mix(c, DAY_REF_AMBIENT.get().max(0.0) * g(d.ambient)));
    l.specular = mix(l.specular, DAY_REF_SPEC.get().max(0.0) * g(luma709(d.sun)));
    l
}

/// The light's direction from the night's `night` to the day's `day` by `w`.
fn day_dir(night: [f32; 3], day: [f32; 3], w: f32) -> [f32; 3] {
    Vec3::from(night).lerp(Vec3::from(day), w.clamp(0.0, 1.0)).normalize_or(Vec3::from(day)).to_array()
}

/// REMASTER Dynamic sky, a sun placed by hand (#636) [design choice]: the placed sun's light and sky ambient over the track's
/// own sun's, in linear light, from two atmosphere builds (the same recipe). Scaling the look by them keeps the track's own
/// sun exactly as tuned. `sun`: per channel, the sun through the air (`Baked::sun`, 0 below the planet's horizon) times a
/// fade over the horizon (`SUN_HORIZON_FADE`); `ambient`: the luminance of the irradiance's constant term.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SunGain {
    sun: [f32; 3],
    ambient: f32,
}

fn luma709(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `SunGain` of a build at the placed sun over one at the track's own; the elevations in degrees.
fn placed_gain(own: &crate::atmosphere::Baked, own_el: f32, placed: &crate::atmosphere::Baked, placed_el: f32) -> SunGain {
    let fade = |el: f32| {
        let t = (el / SUN_HORIZON_FADE.get().max(1e-3)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let (fo, fp) = (fade(own_el), fade(placed_el));
    let ratio = |p: f32, o: f32| if o > 1e-9 { p / o } else { 1.0 };
    let (lo, lp) = (luma709(own.sh[0]), luma709(placed.sh[0]));
    SunGain { sun: std::array::from_fn(|i| ratio(placed.sun[i] * fp, own.sun[i] * fo)), ambient: ratio(lp, lo) }
}

/// `sky_look` for a scene that is not on the GPU (motorview's probe debug layer and
/// `--probes-stats`, which must bake for the sun the GPU volume is baked for, #198).
pub fn view_look(v: &View, s: &crate::scene::Scene) -> crate::scene::Look {
    let dome = s.hdri.as_ref().map(|h| h.dome()).filter(|_| v.mode == RenderMode::Remaster && (v.remaster.sky == SkySource::Hdri || (v.remaster.sky == SkySource::Dynamic && s.tron)));
    let mut l = placed_sun(v, look_for_dome(v, dome, s.look), s.tron);
    // #444 phase 7 stage C: a night track by day turns from the city's light to the time's sun, as `sky_look`
    let by_day = night_by_day(v, &s.look, s.tron);
    let time_dir = l.sun_dir;
    if by_day {
        l.sun_dir = own_sun_dir(v, &s.look);
    }
    // #444 phase 5 stage B: the moon's direction, as `sky_look` (the probes bake the sun share for it)
    let mut l = moon_light(v, &s.look, s.tron).map_or(l, |m| moonlit(l, &m));
    if by_day {
        l.sun_dir = day_dir(l.sun_dir, time_dir, night_of(v, &s.look, s.tron).lift);
    }
    l
}

/// REMASTER Dynamic sky (#635) [design choice]: the sun where the recipe places it (`Recipe::sun_place`: the F11 override,
/// else the track's `.sky` file), for every view that draws the Dynamic sky; the track's own (MYW) sun otherwise, and always
/// in Classic, HDRI and the tron cheat's grid. The sun's light and the sky ambient follow it through `GpuScene::sky_gain` (#636).
fn placed_sun(v: &View, mut l: crate::scene::Look, tron: bool) -> crate::scene::Look {
    if let Some(p) = sun_place_of(v, &l, tron) {
        l.sun_dir = crate::sky_dyn::sun_dir(p);
    }
    l
}

/// Where the view's sun is placed ([azimuth, elevation], degrees) when it is not the track's own: under the Dynamic sky
/// (not Classic, HDRI or the tron cheat's grid) the time of day's (#444 phase 7, `RemasterView::time_of_day`), else the
/// recipe's `sun_place` (#635). `look` holds the track's own sun and darkness.
fn sun_place_of(v: &View, look: &crate::scene::Look, tron: bool) -> Option<[f32; 2]> {
    if v.mode != RenderMode::Remaster || v.remaster.sky != SkySource::Dynamic || tron {
        return None;
    }
    match v.remaster.time_of_day {
        Some(t) => {
            let arc = day_arc(v, look);
            Some(arc.sun(t.hour_on(&arc)))
        }
        None => v.remaster.sky_recipe.unwrap_or(look.sky).sun_place,
    }
}

/// The track's day (#444 phase 7): the arc at the track's place through the day's anchor (`day_anchor`).
pub fn day_arc(v: &View, look: &crate::scene::Look) -> crate::sky_dyn::DayArc {
    crate::sky_dyn::DayArc::of(day_anchor(v.remaster.sky_recipe.unwrap_or(look.sky).sun_place, look.sun_dir, look.darkness), look.place)
}

/// Where a track's day passes at its own hour ([azimuth, elevation], degrees): the sun a race has without a time (the
/// recipe's `sun_place`, a `SunPlace` line or the F11 one, else the track's own MYW sun `sun_dir`). On a night track
/// (`darkness` above `OVERHEAD_DARKNESS`) that sun is the city's light from above, not a sun (09-remaster 9.48), so the
/// day passes its azimuth at the twilight whose night is the track's darkness (`twilight_el`) [design choice, #444 phase 7
/// stage C]: its own hour is an evening, the hours before it are daylight.
pub fn day_anchor(sun_place: Option<[f32; 2]>, sun_dir: [f32; 3], darkness: f32) -> [f32; 2] {
    let p = sun_place.unwrap_or_else(|| crate::sky_dyn::sun_place(sun_dir));
    if night_track(darkness) { [p[0], twilight_el(darkness)] } else { p }
}

/// A track darker than `OVERHEAD_DARKNESS` (RedRock, NeoCity, RuhrStadt, Goldbridge): its own look is a night.
fn night_track(darkness: f32) -> bool {
    darkness > OVERHEAD_DARKNESS.get()
}

/// How dark the sun at elevation `el` (degrees) makes a track (#444 phase 5): 0 above `NIGHT_SUN_START`, 1 under
/// `NIGHT_SUN_FULL`, smooth between.
fn sun_night(el: f32) -> f32 {
    let (full, start) = (NIGHT_SUN_FULL.get(), NIGHT_SUN_START.get());
    let t = ((el - full) / (start - full).max(1e-3)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// `sun_night` inverted: the elevation whose night is `n` (the smoothstep's inverse, `t = 1/2 - sin(asin(1 - 2y) / 3)`).
fn twilight_el(n: f32) -> f32 {
    let (full, start) = (NIGHT_SUN_FULL.get(), NIGHT_SUN_START.get());
    let y = (1.0 - n).clamp(0.0, 1.0);
    let t = 0.5 - ((1.0 - 2.0 * y).asin() / 3.0).sin();
    full + t * (start - full)
}

/// REMASTER time of day, night side of a night track (#724) [design choice]: the sun's elevation `el` as the night curve
/// (`sun_night`) sees it. Below the track's own hour `twilight_el(own)` the sun's depth is stretched so that full night comes
/// `NIGHT_SIDE_MIN` degrees down at the soonest: a track whose own night is almost full (NeoCity 0.93: own hour -7.1 deg,
/// full night -9 deg) would otherwise darken within 2 degrees of sun travel, about 10 minutes of game time. Continuous at
/// the own hour, the curve's shape unchanged; a track with a longer night side (RedRock 7.8 deg) keeps `el`.
fn night_side_el(own: f32, el: f32) -> f32 {
    let tw = twilight_el(own);
    let span = tw - NIGHT_SUN_FULL.get();
    let min = NIGHT_SIDE_MIN.get();
    if el < tw && span > 1e-3 && span < min {
        tw - (tw - el) * span / min
    } else {
        el
    }
}

/// REMASTER time of day (#444 phase 7 stage C): the view is a night track under a time of day in the Dynamic sky (its day
/// side: `Night::lift`, the cars' day light, the world's day shares).
fn night_by_day(v: &View, look: &crate::scene::Look, tron: bool) -> bool {
    v.remaster.time_of_day.is_some() && night_track(look.darkness) && sun_place_of(v, look, tron).is_some()
}

/// The sun of the race without a time (#722): the recipe's `sun_place` (a `SunPlace` line or the F11 one), else the track's
/// own (MYW) sun. A night track's own hour sits at its twilight on the day arc (`day_anchor`), but its look is this sun's.
fn own_sun_dir(v: &View, look: &crate::scene::Look) -> [f32; 3] {
    v.remaster.sky_recipe.unwrap_or(look.sky).sun_place.map_or(look.sun_dir, crate::sky_dyn::sun_dir)
}

/// REMASTER time of day, night tracks by day (#722) [design choice]: the sun the sky is built at, from the time's sun
/// `time_sun`. At the track's own hour it is the race's without a time (`own_sun_dir`: the night sky the recipe was tuned
/// for, not the twilight's black one); it hands over to the time's sun by the night's `sky_handover` (the day side and the
/// night side alike), so the sky, its fog colour and the gains measured from it move on without a jump. Every other view:
/// `time_sun`.
fn night_sky_sun(v: &View, look: &crate::scene::Look, tron: bool, time_sun: [f32; 3]) -> [f32; 3] {
    if !night_by_day(v, look, tron) {
        return time_sun;
    }
    let night = night_at(look.darkness, Some(crate::sky_dyn::sun_place(time_sun)[1]), true);
    // the ends exactly (a renormalised direction moves the build's float bits off the race's without a time)
    match sky_handover(night) {
        w if w <= 0.0 => own_sun_dir(v, look),
        w if w >= 1.0 => time_sun,
        w => day_dir(own_sun_dir(v, look), time_sun, w),
    }
}

/// How far a night track's sky has turned from its own sun to the time's (`night_sky_sun`): the day side's `lift` in the
/// recipe's `DAY_LIFT_STEP`s (`Recipe::day` blends the air by the same steps), the night side's `excess`; 0 at the own hour.
fn sky_handover(n: Night) -> f32 {
    if n.lift > 0.0 {
        let step = DAY_LIFT_STEP.get().clamp(0.01, 1.0);
        ((n.lift / step).round() * step).min(1.0)
    } else {
        n.excess.clamp(0.0, 1.0)
    }
}

/// REMASTER time of day (#444 phase 7 stage B): the view's day runs (a day length and a placed sun of its own: the Dynamic
/// sky in Remaster, not the tron cheat's grid).
fn day_runs(v: &View, look: &crate::scene::Look, tron: bool) -> bool {
    v.remaster.time_of_day.is_some_and(|t| t.cycles()) && sun_place_of(v, look, tron).is_some()
}

/// The sun a running day's sky is built at (`Gpu::update_sky`): the hour now stepped to `DAY_SKY_STEP` of hour angle, so
/// the sky is rebuilt a few times a second at most while the light and the shadows follow the sun smoothly.
fn day_sky_sun(v: &View, look: &crate::scene::Look) -> [f32; 3] {
    let arc = day_arc(v, look);
    let h = v.remaster.time_of_day.map_or(arc.own_hour, |t| t.hour_on(&arc));
    let step = DAY_SKY_STEP.get().max(0.001) / 15.0;
    crate::sky_dyn::sun_dir(arc.sun((h / step).round() * step))
}

/// REMASTER time of day (#444 phase 7 stage B) [design choice]: the picture's exposure from the light, never from the
/// picture (no pumping; tunnels and views of the sky as without a time): the world's mean light gain under the time's sun
/// and night (`day_night_gains` through `split_mean_gain`; a track without shares: the sun's and the sky's day gains
/// alike, APPROX) to the minus `DAY_EXPOSURE_K`, between 1 and `DAY_EXPOSURE_STOPS` up. 1 without a time of day.
fn day_exposure(v: &View, s: &GpuScene) -> f32 {
    if v.remaster.time_of_day.is_none() || sun_place_of(v, &s.look, s.tron).is_none() {
        return 1.0;
    }
    let gains = world_gains(v, s);
    let mean = match gains {
        Some(k) if s.tris_split.is_some() => split_mean_gain(s.split_mean, k),
        _ => s.day_gain.map_or(1.0, |d| 0.5 * (d.ambient.max(0.0).powf(1.0 / GAMMA) + luma709(d.sun).max(0.0).powf(1.0 / GAMMA))),
    };
    // #444 phase 7 stage D: a night track's day side is lit by the day's own sun and sky (`day_world`), which the share gains
    // do not hold: the exposure goes back to 1 by `lift` (stops scaled)
    exposure_for(mean).powf(1.0 - s.night.lift.clamp(0.0, 1.0))
}

/// `day_exposure` from the world's mean light gain.
fn exposure_for(mean: f32) -> f32 {
    mean.max(1e-3).powf(-DAY_EXPOSURE_K.get().max(0.0)).clamp(1.0, DAY_EXPOSURE_STOPS.get().max(0.0).exp2())
}

fn look_for_dome(v: &View, dome: Option<crate::sky::Dome>, mut l: crate::scene::Look) -> crate::scene::Look {
    if let Some(d) = dome.filter(|d| d.follow_sun && v.remaster.sky_tune.sun) {
        let (el, az) = (d.sun_elevation, l.sun_dir[0].atan2(-l.sun_dir[2]) + (v.remaster.sky_tune.yaw + d.yaw).to_radians());
        l.sun_dir = [el.cos() * az.sin(), el.sin(), -el.cos() * az.cos()];
    }
    l
}

/// REMASTER (#83, #641, #668): the view wants the probe volume: for Local light, for the shelter test of a wet race, or for
/// the gate that keeps the world's sun shadows off under cover.
fn probes_wanted(v: &View, s: &GpuScene) -> bool {
    v.local_light() || rain_look(v, s).is_some() || world_shadows_wanted(v, s)
}

/// REMASTER world sun shadows (#444 phase 6, #668): the view and scene part of the condition for drawing the cascades (the
/// frame's own terms, the hologram, the garage and the Neon grid, stay at the draw).
fn world_shadows_wanted(v: &View, s: &GpuScene) -> bool {
    v.car_shadows() && WORLD_SHADOWS.get() > 0.5 && s.night.amount <= OVERHEAD_DARKNESS.get()
}

/// REMASTER shelter (#641): how far the scene's probe volume is shown (0 = off or not baked yet, fades in to 1); `Globals::local.w`,
/// and the velocity blur's car-shadow factor follows it (#650).
fn local_fade(v: &View, s: &GpuScene) -> f32 {
    match s.local.origin {
        Some(_) if probes_wanted(v, s) => s.local.shown.map_or(1.0, |t| (t.elapsed().as_secs_f32() / LOCAL_FADE.get()).min(1.0)),
        _ => 0.0,
    }
}

/// REMASTER rain (#201): the rain look of a wet scene in a Remaster view (the F11 override over the scene's own); None in a
/// dry race and in Classic, so neither changes.
fn rain_look(v: &View, s: &GpuScene) -> Option<crate::weather::WeatherLook> {
    s.look.weather.filter(|_| v.mode == RenderMode::Remaster).map(|w| v.remaster.weather_tune.unwrap_or(w))
}

/// REMASTER rain (#639) [design choice]: the share of the sun shadows a wet race takes (`RAIN_SUN_SHADOW`, `Globals::storm`
/// w): under the HDRI and Classic skies the sun is gone behind the overcast, light rain included; 0 dry, in Classic, under
/// the Dynamic sky (its clouds take the sun per place), for the tron cheat and in the overhead mode (the lamps' map).
fn rain_shadow_take(v: &View, s: &GpuScene) -> f32 {
    rain_look(v, s)
        .filter(|_| dynamic_sun(v, s).is_none() && !s.tron && s.night.amount <= OVERHEAD_DARKNESS.get())
        .map_or(0.0, |_| RAIN_SUN_SHADOW.get().clamp(0.0, 1.0))
}

/// REMASTER rain (#201, #639) [design choice]: the share of the direct sun (linear light) an overcast `o` leaves under the HDRI
/// and Classic skies: `RAIN_SUN_STOPS` + `OVERCAST_SUN_STOPS` × `o` stops less (heavy rain's 0.7: about 3.5 stops, light
/// rain's 0.14: about 2.7; [O] track 2, scene luma dry 68, light 69.7 → about 56, heavy 63.4 → about 47, the Dynamic sky's
/// heavy rain 46), taken only by the day's part `day` (1 - the night's amount: on the night tracks the light from above is the city's, 09-remaster
/// 9.48), as the world's sun share and the cars' sun alike.
fn overcast_sun_left(o: f32, day: f32) -> f32 {
    let left = (-(RAIN_SUN_STOPS.get().max(0.0) + o.clamp(0.0, 1.0) * OVERCAST_SUN_STOPS.get().max(0.0))).exp2();
    1.0 - (1.0 - left) * day.clamp(0.0, 1.0)
}

/// REMASTER storm light (#444 phase 3 stage B) [design choice]: what the weather does to a world with light shares.
#[derive(Clone, Copy, Debug, PartialEq)]
struct StormLight {
    /// gains on the shares (x ambient rest, y sun, z lamps), times the F11 `WORLD_GAIN_*`
    split: [f32; 3],
    /// the car shadow's strength left on the world (sun mode)
    shadow: f32,
    /// the clouds' strength on the sun share (Dynamic sky; 0 = none)
    cloud: f32,
}

/// The storm light of a wet Remaster view of a world with shares (`Scene::world_shares`); None dry, in Classic, without a
/// fitted split (another install, `lightsplit::TRACKS`) and for the tron cheat, which keep every old path.
/// The sun share loses what the cars' sun loses (`sky_look`, gamma space) unless the Dynamic sky's clouds take it per place.
/// On the night tracks the bake's directional light is the city's light from above, not the sun (09-remaster 9.48: tracks
/// 1, 3, 8 are lit from straight above) [I]: the storm takes that share only by the day's part, 1 - `Look::darkness`
/// (NeoCity 0.93: almost none; Goldbridge 0.54: about half) [design choice]. The Dynamic sky's clouds take it in full: its
/// dry clouds already dim the whole world as if it were sun (`cloud_world_dark`), and a wet race must not be brighter.
fn storm_light(v: &View, s: &GpuScene) -> Option<StormLight> {
    let w = rain_look(v, s).filter(|_| s.tris_split.is_some() && !s.tron)?;
    let o = w.overcast.clamp(0.0, 1.0);
    let day = 1.0 - s.night.amount.clamp(0.0, 1.0);
    let dynamic = dynamic_sun(v, s).is_some();
    let sun = if dynamic { 1.0 } else { overcast_sun_left(o, day).powf(1.0 / GAMMA) };
    Some(StormLight {
        split: [1.0 - o * STORM_WORLD_SKY.get().clamp(0.0, 1.0), sun, 1.0],
        shadow: 1.0 - o * STORM_WORLD_SHADOW.get().clamp(0.0, 1.0),
        cloud: if dynamic { STORM_WORLD_CLOUD.get().clamp(0.0, 1.0) } else { 0.0 },
    })
}

/// REMASTER night versions (#444 phase 5) [design choice]: how dark a track is drawn. `amount` replaces the track's fixed
/// `Look::darkness` (0 bright, 1 night) wherever the car lights, street lamps, flares, the fog's sun glow and the overhead
/// car shadow ask for it; `excess` is how much of the way from the track's own darkness to full night that is (0 = the
/// track as it is, the world's light and the textures painted lit untouched).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Night {
    amount: f32,
    excess: f32,
    /// #444 phase 7 stage C: how much of the way from a night track's own darkness to full day `amount` is (0 = the track as
    /// it is; only a night track under a time of day gets lighter than its own)
    lift: f32,
}

impl Night {
    /// The track's own night (`Look::darkness`).
    fn own(darkness: f32) -> Night {
        Night { amount: darkness, excess: 0.0, lift: 0.0 }
    }
}

/// The night of a view: under the Dynamic sky with a sun placed by hand (`Recipe::sun_place`, #635), the sun's elevation
/// makes it darker than the track's own (from `NIGHT_SUN_START` down to full night at `NIGHT_SUN_FULL`), never lighter; the
/// track's own sun, the other skies, Classic and the tron cheat keep `Look::darkness`. Every default sun is above
/// `NIGHT_SUN_START` or on a track that is darker already, so a default race is unchanged. A night track under a time of
/// day (#444 phase 7 stage C, `night_by_day`) also gets lighter, down to 0 with the sun up (`Night::lift`).
fn night_of(v: &View, look: &crate::scene::Look, tron: bool) -> Night {
    let el = sun_place_of(v, look, tron).map(|_| crate::sky_dyn::sun_place(placed_sun(v, *look, tron).sun_dir)[1]);
    night_at(look.darkness, el, night_by_day(v, look, tron))
}

/// `night_of` for a track of darkness `own` and a placed sun at elevation `el` (degrees; None = the track's own sun);
/// `day`: it may get lighter than its own (a night track under a time of day).
fn night_at(own: f32, el: Option<f32>, day: bool) -> Night {
    let Some(el) = el else { return Night::own(own) };
    // #724: a night track by day takes its night side over at least `NIGHT_SIDE_MIN` degrees
    let el = if day && own > 0.0 { night_side_el(own, el) } else { el };
    let sun_night = sun_night(el);
    let o = own.clamp(0.0, 1.0);
    if sun_night <= o {
        let lift = if day && o > 0.0 { 1.0 - sun_night / o } else { 0.0 };
        // the own hour's twilight comes back from `twilight_el` within float noise: that is the track's own night
        if lift < 1e-4 {
            return Night::own(own);
        }
        return Night { amount: sun_night, excess: 0.0, lift };
    }
    let excess = if o < 1.0 { (sun_night - o) / (1.0 - o) } else { 0.0 };
    // #722: and from the dark side (a few ulps under `twilight_el`)
    if day && excess < 1e-4 {
        return Night::own(own);
    }
    Night { amount: sun_night, excess, lift: 0.0 }
}

/// What a night darker than the track's own does to the world's light shares (`Globals::split`, times the storm's and the F11
/// gains) and its tint (`Globals::night`); None at the track's own night, in Classic, without shares and for the tron cheat.
/// Each share's level at night `n` is `1 + (NIGHT_WORLD_* - 1) n`; the bake holds the track's own level, so the gain is the
/// night's over the own [design choice]: NeoCity forced to full night keeps 0.72 of its ambient, Goldbridge 0.28, a day
/// track 0.15 (ambient).
fn night_light(v: &View, s: &GpuScene) -> Option<([f32; 3], [f32; 4])> {
    let n = s.night;
    if v.mode != RenderMode::Remaster || s.tris_split.is_none() || s.tron || n.excess <= 0.0 {
        return None;
    }
    let own = s.look.darkness.clamp(0.0, 1.0);
    let gain = |w: f32| {
        let level = |x: f32| 1.0 + (w.clamp(0.0, 2.0) - 1.0) * x;
        level(n.amount) / level(own).max(1e-3)
    };
    let tint = night_tint(n.excess);
    Some(([gain(NIGHT_WORLD_SKY.get()), gain(NIGHT_WORLD_MOON.get()), gain(NIGHT_WORLD_LAMP.get())], [tint[0], tint[1], tint[2], n.excess]))
}

/// REMASTER time of day (#444 phase 7) [design choice]: what the time of day's sun does to the world's light shares, relative to
/// the race's look without a time (the day's anchor: the recipe's placed sun, a `SunPlace` line or the F11 one, else the
/// track's own; `GpuScene::day_gain`), as the cars' gains are taken (`sky_look`), gamma space: x the ambient rest (the sky's
/// irradiance), y the directional share (the sun's light through the air, its luminance), z 1; and its colour on the
/// directional share (`Globals::day`: rgb per channel over y). None without a time of day (so a race without one, a sun placed
/// by hand included, keeps its world as it is), in Classic, without shares and for the tron cheat.
fn day_light(v: &View, s: &GpuScene) -> Option<([f32; 3], [f32; 4])> {
    if v.mode != RenderMode::Remaster || s.tris_split.is_none() || s.tron {
        return None;
    }
    // #444 phase 7 stage C: a night track's day side has its own gains (`lift_light`)
    if s.night.lift > 0.0 {
        return None;
    }
    let k = s.day_gain.filter(|_| dynamic_sun(v, s).is_some())?;
    let g = |x: f32| x.max(0.0).powf(1.0 / GAMMA);
    let l = luma709(k.sun);
    let tint = if l > 1e-6 { k.sun.map(|c| g(c / l)) } else { [1.0; 3] };
    let day = if tint == [1.0; 3] { [0.0; 4] } else { [tint[0], tint[1], tint[2], 0.0] };
    Some(([g(k.ambient), g(l), 1.0], day))
}

/// REMASTER time of day, night tracks by day (#444 phase 7 stage C) [design choice]: the world's share gains on a night
/// track's day side (`Night::lift` > 0), by `lift`: the ambient rest up to the inverse of phase 5's night level (`1 / level(own)`
/// at `NIGHT_WORLD_SKY`, at most `DAY_WORLD_REST`) times the time's sky over the clear Earth sky's (`GpuScene::day_ref`), the
/// directional share (the city's light from above) and the lamps' going out by `DAY_CITY_SUN` / `DAY_WORLD_LAMP`; the shader
/// white balances the rest by `lift` (stage D, `split_rest_gain`) and adds the day's own sun and sky (`day_world`). None
/// elsewhere.
fn lift_light(v: &View, s: &GpuScene) -> Option<[f32; 3]> {
    let w = s.night.lift.clamp(0.0, 1.0);
    if w <= 0.0 || v.mode != RenderMode::Remaster || s.tris_split.is_none() || s.tron || dynamic_sun(v, s).is_none() {
        return None;
    }
    let own = s.look.darkness.clamp(0.0, 1.0);
    let level = 1.0 + (NIGHT_WORLD_SKY.get().clamp(0.0, 2.0) - 1.0) * own;
    let sky = s.day_ref.map_or(1.0, |d| d.ambient.max(0.0).powf(1.0 / GAMMA));
    // stage D: never below the track's own ambient (dusk keeps the city's glow)
    let rest = ((1.0 / level.max(1e-3)).min(DAY_WORLD_REST.get().max(1.0)) * sky).max(1.0);
    let mix = |a: f32, b: f32| a + (b - a) * w;
    // stage D: the lamps and the city's light go out as the day's sky gets light, not with `lift`, which is near 1 with the
    // sun still on the horizon (NeoCity: 0.87 at 19:00, the sky 3 % of the reference's)
    let off = lamps_out(s);
    Some([mix(1.0, rest), 1.0 - off * DAY_CITY_SUN.get().clamp(0.0, 1.0), 1.0 - off * DAY_WORLD_LAMP.get().clamp(0.0, 1.0)])
}

/// #444 phase 7 stage D: how far out the lamps of a night track's day side are (`Night::lift` times `lamps_off`; 0 elsewhere:
/// the shared curve of the baked lamp light, `lift_light`, and of everything else that shines as a lamp, `lamps_lit`).
fn lamps_out(s: &GpuScene) -> f32 {
    s.night.lift.clamp(0.0, 1.0) * lamps_off(s.day_ref.map_or(1.0, |d| d.ambient))
}

/// REMASTER time of day, night tracks by day (#745) [design choice]: how much of a street lamp's glow is lit, 1 at the track's
/// own night and darker, in Classic, without a time of day or shares and for the tron cheat, 0 once the day sky is light
/// (`DAY_LAMP_OFF`), in between at dusk and dawn: the curve of the baked lamp light, so the halos, flares and lamp heads go
/// out with the light the lamps throw. Scales the world halos and their flares.
fn lamps_lit(v: &View, s: &GpuScene) -> f32 {
    if s.night.lift <= 0.0 || v.mode != RenderMode::Remaster || s.tris_split.is_none() || s.tron || dynamic_sun(v, s).is_none() {
        return 1.0;
    }
    1.0 - lamps_out(s)
}

/// #444 phase 7 stage D [design choice]: how far a night track's lamps and city light are out by day, from the day sky's light
/// `sky` over the clear Earth sky's at `DAY_REF_ELEVATION` (`SunGain::ambient`): all out from `DAY_LAMP_OFF` up, all on at 0.
fn lamps_off(sky: f32) -> f32 {
    let t = (sky / DAY_LAMP_OFF.get().max(1e-3)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// REMASTER time of day, night tracks by day (#444 phase 7 stage D) [design choice]: the scenery's own day light on a night
/// track's day side (`Globals::day_sun` / `day_sky`): the time's sun (`DAY_WORLD_SUN` times the time's sun over the clear
/// Earth sky's, `GpuScene::day_ref`, linear) and the day sky (`DAY_WORLD_SKY` on the cars' sky ambient), both by `lift`, so
/// faces that held no sun in 1998 get one, with shadows. None where `lift_light` is None.
fn day_world(v: &View, s: &GpuScene) -> Option<([f32; 4], [f32; 4])> {
    lift_light(v, s)?;
    let w = s.night.lift.clamp(0.0, 1.0);
    let d = s.day_ref?;
    let k = DAY_WORLD_SUN.get().max(0.0) * w;
    Some((
        [d.sun[0].max(0.0) * k, d.sun[1].max(0.0) * k, d.sun[2].max(0.0) * k, w],
        [DAY_WORLD_SKY.get().max(0.0) * w, DAY_LIT_GLASS.get().clamp(0.0, 1.0), (s.look.time_tune.day_neutral * DAY_NEUTRAL_K.get()).clamp(0.0, 1.0) * w, DAY_LIT_LAMP.get().clamp(0.0, 1.0)],
    ))
}

/// The world's share gains under the view's time and night (the Globals' `split`, the exposure, the probes' bounce):
/// a night track's day side (`lift_light`), else the day's and the night's (`day_night_gains`).
fn world_gains(v: &View, s: &GpuScene) -> Option<[f32; 3]> {
    lift_light(v, s).or_else(|| day_night_gains(day_light(v, s).map(|d| d.0), night_light(v, s).map(|n| n.0), s.look.darkness))
}

/// The world's share gains of a placed sun's day (`day_light`) and its night (`night_light`) together: the night's lamps,
/// and for the rest and the directional share the day's gain, never below what is left of it at full night (`NIGHT_WORLD_*`
/// over the track's own level), so dusk does not dim twice and a full night is phase 5's [design choice].
fn day_night_gains(day: Option<[f32; 3]>, night: Option<[f32; 3]>, own: f32) -> Option<[f32; 3]> {
    let Some(d) = day else { return night };
    let own = own.clamp(0.0, 1.0);
    let floor = |w: f32| {
        let level = |x: f32| 1.0 + (w.clamp(0.0, 2.0) - 1.0) * x;
        level(1.0) / level(own).max(1e-3)
    };
    let lamp = night.map_or(1.0, |n| n[2]);
    Some([d[0].max(floor(NIGHT_WORLD_SKY.get())), d[1].max(floor(NIGHT_WORLD_MOON.get())), d[2] * lamp])
}

/// REMASTER time of day (#444 phase 7) [design choice]: a night drawn darker than the track's own comes on smoothly where its
/// lights switch: the overhead car shadow (on above `OVERHEAD_DARKNESS`) and the street lamps' shadow on the world fade in
/// over the next `OVERHEAD_RAMP` / `LAMP_SHADOW_RAMP` of the night amount. At the track's own night (excess 0) both are 1,
/// so the night tracks are as before.
fn overhead_fade(n: Night) -> f32 {
    night_ramp(n, OVERHEAD_DARKNESS.get(), OVERHEAD_RAMP.get())
}

fn lamp_shadow_fade(n: Night) -> f32 {
    night_ramp(n, 0.0, LAMP_SHADOW_RAMP.get())
}

fn night_ramp(n: Night, from: f32, over: f32) -> f32 {
    if n.excess <= 0.0 && n.lift <= 0.0 {
        return 1.0;
    }
    let t = ((n.amount - from) / over.max(1e-3)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The night tint at `excess` (1 = none at 0, `NIGHT_TINT_*` at 1).
fn night_tint(excess: f32) -> [f32; 3] {
    [NIGHT_TINT_R.get(), NIGHT_TINT_G.get(), NIGHT_TINT_B.get()].map(|c| 1.0 + (c - 1.0) * excess.clamp(0.0, 1.0))
}

/// What a night version adds to the recipe's sky (`Recipe::night`): the `NIGHT_MOON_SIZE` / `_GAIN`, `NIGHT_STAR_GAIN` tunables.
fn night_sky_parts() -> crate::sky_dyn::NightSky {
    crate::sky_dyn::NightSky { moon_size: NIGHT_MOON_SIZE.get().max(0.0), moon_gain: NIGHT_MOON_GAIN.get().max(0.0), star_gain: NIGHT_STAR_GAIN.get().max(0.0) }
}

/// REMASTER night sky (#444 phase 5 stage B, `Globals::night_sky`, shader `night_floor`) [design choice]: the floor a night
/// darker than the track's own adds to the Dynamic sky (rgb at the zenith, exposed linear radiance; w the horizon's
/// multiple), times `excess`. None (the sky as built) at the track's own night and under every other sky. The atmosphere
/// with the sun under the horizon is black; the floor stays under the stars' `STAR_DARK_SKY` at the zenith.
fn night_sky(v: &View, s: &GpuScene) -> Option<[f32; 4]> {
    let e = s.night.excess.clamp(0.0, 1.0);
    if e <= 0.0 || dynamic_sun(v, s).is_none() {
        return None;
    }
    Some([NIGHT_SKY_R.get() * e, NIGHT_SKY_G.get() * e, NIGHT_SKY_B.get() * e, NIGHT_SKY_HORIZON.get().max(1.0)].map(|x| x.max(0.0)))
}

/// REMASTER moonlight (#444 phase 5 stage B) [design choice]: the light of cars, props, grass and water at a night version.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MoonLight {
    /// the moon's direction (view space, as `Look::sun_dir`)
    dir: [f32; 3],
    /// how far it has taken over from the sun, 0 .. 1 (`NIGHT_MOON_RAMP` under the horizon)
    w: f32,
    /// its lit part (the recipe's phase) times its fade over the horizon (`SUN_HORIZON_FADE`)
    lit: f32,
    /// `Night::excess` of the view (the ambient floor's tint)
    excess: f32,
}

/// The moonlight of a view: under the Dynamic sky with a sun placed under the horizon (`placed_sun`); None otherwise (every
/// default race). The moon is the night recipe's (`Recipe::night`): the track's own or the one a night version gives it.
fn moon_light(v: &View, look: &crate::scene::Look, tron: bool) -> Option<MoonLight> {
    if v.mode != RenderMode::Remaster || v.remaster.sky != SkySource::Dynamic || tron {
        return None;
    }
    let recipe = v.remaster.sky_recipe.unwrap_or(look.sky);
    sun_place_of(v, look, tron)?;
    let el = crate::sky_dyn::sun_place(placed_sun(v, *look, tron).sun_dir)[1];
    // #444 phase 7 stage C: a night track by day hands over from its own twilight (its own hour keeps its own light)
    let from = if night_by_day(v, look, tron) { twilight_el(look.darkness).min(0.0) } else { 0.0 };
    let t = ((from - el) / NIGHT_MOON_RAMP.get().max(0.1)).clamp(0.0, 1.0);
    if t <= 0.0 {
        return None;
    }
    let night = night_of(v, look, tron);
    let r = recipe.night(night.excess, night_sky_parts());
    let fade = (r.moon_elevation / SUN_HORIZON_FADE.get().max(1e-3)).clamp(0.0, 1.0);
    let lit = if r.moon_size > 0.0 { r.moon_phase.clamp(0.0, 1.0) * fade * fade * (3.0 - 2.0 * fade) } else { 0.0 };
    Some(MoonLight { dir: crate::sky_dyn::sun_dir([r.moon_azimuth, r.moon_elevation]), w: t * t * (3.0 - 2.0 * t), lit, excess: night.excess })
}

/// `look` lit by the moon `m` (`sky_look`): the sun's direction turns to the moon's, its light and highlight hand over to
/// the moon's (`NIGHT_MOON_*`), the ambient keeps at least `NIGHT_AMBIENT` times the night tint. The sun's own light is 0
/// under the horizon (`placed_gain`), so the turn cannot be seen; on a track whose own sun sits on the horizon (NeoCity, the
/// gain's 0 / 0 case keeps its light) the light hands over with the turn.
fn moonlit(mut l: crate::scene::Look, m: &MoonLight) -> crate::scene::Look {
    let lit = moon_handover(LookLight { dir: l.sun_dir, sun: l.sun, specular: l.specular, ambient: l.object_ambient }, m);
    (l.sun_dir, l.sun, l.specular, l.object_ambient) = (lit.dir, lit.sun, lit.specular, lit.ambient);
    l
}

/// The parts of a `Look` the moon changes (`moonlit`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LookLight {
    dir: [f32; 3],
    sun: [f32; 3],
    specular: f32,
    ambient: [f32; 3],
}

fn moon_handover(l: LookLight, m: &MoonLight) -> LookLight {
    let w = m.w.clamp(0.0, 1.0);
    let moon = [NIGHT_MOON_R.get(), NIGHT_MOON_G.get(), NIGHT_MOON_B.get()].map(|c| c.max(0.0) * m.lit);
    let tint = night_tint(m.excess);
    LookLight {
        dir: Vec3::from(l.dir).lerp(Vec3::from(m.dir), w).normalize_or(Vec3::from(m.dir)).to_array(),
        sun: std::array::from_fn(|i| l.sun[i] * (1.0 - w) + moon[i] * w),
        specular: l.specular * (1.0 - w) + NIGHT_MOON_SPEC.get().max(0.0) * m.lit * w,
        ambient: std::array::from_fn(|i| l.ambient[i].max(NIGHT_AMBIENT.get().max(0.0) * tint[i] * w)),
    }
}

/// REMASTER light split (#444 phase 3 stage B) [APPROX]: what the shares' gains leave of the world's light on average (the
/// probes' bounce, which is baked from the full corner colours, scales by it). `mean`: `GpuScene::split_mean`. Exactly 1
/// at gains 1 (the caller skips it then).
fn split_mean_gain(mean: [f32; 3], k: [f32; 3]) -> f32 {
    let [sun, lamp, shared] = mean;
    (1.0 - shared) + sun * k[1] + lamp * k[2] + (shared - sun - lamp).max(0.0) * k[0]
}

/// REMASTER sky ambient (09-remaster 9.32) [design choice]: the HDRI's irradiance terms
/// (`sky::Hdri::sh`) scaled so their mean over the sphere has the luminance of the track's
/// ObjectAmbient in linear light: the tint (kept `SkyTune::ambient_tint`, the rest is mixed towards
/// grey) and the up/down contrast come from the image, the brightness stays as tuned. All zero (the shader keeps `ambient`) without a dome or with the
/// option off.
fn sky_sh(v: &View, s: &GpuScene, l: &crate::scene::Look) -> [[f32; 4]; 9] {
    let mut out = [[0.0; 4]; 9];
    let Some(d) = dome_sun(v, s).filter(|_| v.remaster.sky_tune.ambient) else {
        return out;
    };
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let target = luma(l.object_ambient.map(|c| c.max(0.0).powf(GAMMA)));
    let mean = luma(d.sh[0]);
    if mean <= 1e-6 || target <= 0.0 {
        return out;
    }
    let k = target / mean;
    let tint = v.remaster.sky_tune.ambient_tint.clamp(0.0, 1.0);
    for (o, c) in out.iter_mut().zip(d.sh) {
        // the luminance of each term is kept, so the mean and the contrast stay
        let grey = luma(c);
        let m = |i: usize| (grey + tint * (c[i] - grey)) * k;
        *o = [m(0), m(1), m(2), 0.0];
    }
    // REMASTER night versions (#444 phase 5 stage B): under the moon the dark sky's own shape and colour (the twilight under
    // the horizon) hand over to a flat ambient of the look's colour (`moonlit`'s floor)
    if let Some(m) = moon_light(v, &s.look, s.tron) {
        let (w, amb) = (m.w.clamp(0.0, 1.0), l.object_ambient.map(|c| c.max(0.0).powf(GAMMA)));
        for (i, o) in out.iter_mut().enumerate() {
            for (c, a) in o[..3].iter_mut().zip(amb) {
                *c = if i == 0 { *c + (a - *c) * w } else { *c * (1.0 - w) };
            }
        }
    }
    // REMASTER rain (#201): an overcast sky lights from everywhere alike, in grey: the colour goes towards each term's
    // luminance and the directional terms (bands 1, 2) shrink. The constant term's luminance, the ambient's brightness, stays
    if let Some(w) = rain_look(v, s) {
        let o = w.overcast.clamp(0.0, 1.0);
        let (grey, flat) = (o * OVERCAST_GREY.get().clamp(0.0, 1.0), 1.0 - o * OVERCAST_FLAT.get().clamp(0.0, 1.0));
        for (i, t) in out.iter_mut().enumerate() {
            let y = luma([t[0], t[1], t[2]]);
            let k = if i == 0 { 1.0 } else { flat };
            for c in &mut t[..3] {
                *c = (*c + (y - *c) * grey) * k;
            }
        }
    }
    out[0][3] = 1.0;
    out
}

/// REMASTER fog colour in linear light (17-fog-rework.md): the sky's horizon (the dome's ring at its
/// exposure when this view draws the dome, else the band's bottom rows), CueColour or an explicit
/// colour, times brightness and tint. Capped so a bright HDRI horizon does not wash the frame.
fn fog_colour(v: &View, s: &GpuScene, l: &crate::scene::Look, t: &FogTune) -> [f32; 3] {
    let lin = |c: [f32; 3]| c.map(|x| x.max(0.0).powf(GAMMA));
    let base = match t.colour {
        FogColour::Sky => match dome_sun(v, s) {
            Some(d) => {
                let k = dome_turn_scale(v, s, &d).1;
                // REMASTER night versions (#444 phase 5 stage B): the night sky's floor at the horizon (`night_sky`)
                let n = night_sky(v, s).map_or([0.0; 3], |n| [n[0] * n[3], n[1] * n[3], n[2] * n[3]]);
                std::array::from_fn(|i| d.horizon[i] * k + n[i])
            }
            None => lin(l.horizon_band),
        },
        FogColour::Track => {
            let c = lin(l.fog_colour);
            // REMASTER time of day, night tracks by day (#444 phase 7 stage C): the track's night fog turns to the day sky's
            // horizon by `lift`
            match dome_sun(v, s).filter(|_| s.night.lift > 0.0 && dynamic_sun(v, s).is_some()) {
                Some(d) => {
                    let (k, w) = (dome_turn_scale(v, s, &d).1, s.night.lift.clamp(0.0, 1.0));
                    std::array::from_fn(|i| c[i] + (d.horizon[i] * k - c[i]) * w)
                }
                None => c,
            }
        }
        FogColour::Rgb(c) => lin(c),
    };
    let c: [f32; 3] = std::array::from_fn(|i| (base[i] * t.brightness * t.tint[i]).clamp(0.0, FOG_COLOUR_MAX.get()));
    // REMASTER rain (#201): the haze greys (`WeatherLook::fog_grey`)
    match rain_look(v, s) {
        Some(w) => {
            let (y, g) = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2], w.fog_grey.clamp(0.0, 1.0));
            c.map(|x| x + (y - x) * g)
        }
        None => c,
    }
}

/// CHEAT the cloud-ceiling looks (`0x439e84`, `0x443570`): lemmy / ace "Hell mode" (#316) and ramlosa / h2o "Underwater"
/// (#317). Both force the fog, the sky gradient and the brightness every frame and draw the same ceiling sky.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ceiling {
    /// the red frame or a lightning one
    Hell { flash: bool },
    Underwater,
}

impl Ceiling {
    fn of(f: &Frame) -> Option<Ceiling> {
        f.hell.map(|flash| Ceiling::Hell { flash }).or(f.underwater.map(|_| Ceiling::Underwater))
    }

    /// sky top and bottom, 0..255
    fn sky(self) -> ([f32; 3], [f32; 3]) {
        use motor_sim::cheats::{HELL_SKY, HELL_SKY_FLASH, UNDERWATER_SKY};
        match self {
            Ceiling::Hell { flash: false } => HELL_SKY,
            Ceiling::Hell { flash: true } => HELL_SKY_FLASH,
            Ceiling::Underwater => UNDERWATER_SKY,
        }
    }

    /// CueColour, 0..1: black, white in a flash, teal under water
    fn fog(self) -> [f32; 3] {
        match self {
            Ceiling::Hell { flash } => [if flash { 1.0 } else { 0.0 }; 3],
            Ceiling::Underwater => motor_sim::cheats::UNDERWATER_FOG.map(|c| c / 255.0),
        }
    }

    /// the ceiling texture's scroll per metre of eye position (0.005, 0.001 under water: `0x443a49`)
    fn scroll(self) -> f32 {
        match self {
            Ceiling::Hell { .. } => motor_sim::cheats::HELL_SCROLL,
            Ceiling::Underwater => motor_sim::cheats::UNDERWATER_SCROLL,
        }
    }

    /// the colour gain over the baked brightness: `3 / brightness` on a lightning frame (both brightnesses 3.0), else 1
    fn gain(self) -> [f32; 4] {
        use motor_sim::cheats::{HELL_BRIGHTNESS, HELL_FLASH_BRIGHTNESS};
        match self {
            Ceiling::Hell { flash: true } => [HELL_FLASH_BRIGHTNESS / HELL_BRIGHTNESS[0], HELL_FLASH_BRIGHTNESS / HELL_BRIGHTNESS[1], HELL_FLASH_BRIGHTNESS / HELL_BRIGHTNESS[2], 0.0],
            _ => [1.0, 1.0, 1.0, 0.0],
        }
    }
}

/// CHEAT the ceiling looks: the fog and sky gradient are the cheat's, so everything that reads the look (the env
/// probe's sky, Remaster fog) follows.
fn ceiling_look(look: &mut crate::scene::Look, c: Ceiling) {
    let (top, bottom) = c.sky();
    look.sky_top = top.map(|c| c / 255.0);
    look.sky_bottom = bottom.map(|c| c / 255.0);
    look.fog_colour = c.fog();
    look.horizon_band = c.fog();
}

/// CHEAT the ceiling looks (`0x439e84`, `0x443570`): the frame's uniforms. The scene was baked with the cheat's
/// brightness (`scene::load_progress`), so the gain is `Ceiling::gain` and the user's Brightness option does not count.
/// The fog is the cheat's without the sun glow, the HDRI ambient is off, and the sky is the two quads of `0x443570`: the
/// env-map texture on a gradient above 0.6 of the height, plain below. Positions are the original's screen-space ones
/// (rhw 10 at the top, 1.11 at the bottom of the textured quad, so the texture reads as a ceiling plane); the texture
/// coordinates scroll with the eye (`Ceiling::scroll` per metre).
fn ceiling_globals(g: &mut Globals, c: Ceiling, cam: &Camera, v: &View, mirror: bool, across: f32) {
    g.gain = c.gain();
    g.params[2] = 1.0;
    let fog = c.fog();
    g.fog = [fog[0], fog[1], fog[2], 1.0];
    // the Remaster fog in linear light, without the fog tune's brightness and tint
    let lin = fog.map(|x| x.powf(GAMMA));
    g.fog4 = [lin[0], lin[1], lin[2], g.fog4[3]];
    g.fog2[3] = 0.0;
    g.sky_sh = [[0.0; 4]; 9];
    // the original works in game coordinates (z forward); ours are z negated
    // APPROX: the quads stay on the window, not shifted with a Cine preview's lens (`Camera::shift`, #441)
    // `across` = aspect / field: the field across is wider than `FOV_X` in Vert+ (#479)
    let fov = 2.0 * ((v.fov_x.to_radians() / 2.0).tan() / cam.zoom * across).atan();
    let fwd = cam.forward();
    let d = glam::Vec2::new(fwd.x, -fwd.z).normalize_or_zero();
    let rot = |a: f32| {
        let (sin, cos) = a.sin_cos();
        glam::Vec2::new(cos * d.x + sin * d.y, -sin * d.x + cos * d.y) * 1.5
    };
    let (left, right) = (rot(-fov / 2.0), rot(fov / 2.0));
    let (ox, oz) = ((cam.pos.x * c.scroll()) % 1.0, (-cam.pos.z * c.scroll()) % 1.0);
    let (top_v, bottom_v) = (oz + 0.1 * left.y, oz + 0.9 * right.y);
    let x = if mirror { -1.0 } else { 1.0 };
    // the textured quad over 0..0.6 of the height (ndc y 1 .. -0.2), then the plain one (-0.2 .. -1)
    let (near, far) = (1.0 / 1.111_111_2, 1.0 / 10.0);
    let rows = [
        ([-x, 1.0, far, 1.0], [ox + 0.1 * left.x, top_v, 0.0, 0.0]),
        ([x, 1.0, far, 1.0], [ox + 0.1 * right.x, top_v, 0.0, 0.0]),
        ([x, -0.2, near, 1.0], [ox + 0.9 * right.x, bottom_v, 1.0, 0.0]),
        ([-x, -0.2, near, 1.0], [ox + 0.9 * left.x, bottom_v, 1.0, 0.0]),
        ([-x, -0.2, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
        ([x, -0.2, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
        ([x, -1.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
        ([-x, -1.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
    ];
    for (k, (a, b)) in rows.into_iter().enumerate() {
        (g.hell[2 * k], g.hell[2 * k + 1]) = (a, b);
    }
}

/// The scene pipelines (sky, meshes, shadows, halos, particles, lines, motion blur) for one
/// sample count. `remaster` picks the REMASTER shader entry points; its multisampled mesh
/// pipelines turn colour keys into coverage.
/// A REMASTER world buffer: the world's tree cards first, then the rest, then the tree models, so one
/// buffer draws either: `off` (cards, no models) or `on` (models, no cards). Without trees both are the
/// whole buffer.
struct WorldVerts {
    verts: Vec<Vertex>,
    off: std::ops::Range<u32>,
    on: std::ops::Range<u32>,
    /// per vertex its index in `Scene::tris` (`u32::MAX` for the water bed and the tree models): the light split's
    /// stream follows the same order (`split_buffer`)
    src: Vec<u32>,
    /// REMASTER hide boxes (#689, `cut_worlds`): per re-baked vertex (its index here) its share bytes without the hidden
    /// pools, laid over the split stream by `world_split`; empty in every other variant
    fix: Vec<(u32, [u8; 8])>,
}

/// `WorldVerts` on the GPU: the buffer, `off`, `on`, the light split's stream in the same order (`split_buffer`)
type GpuWorld = (wgpu::Buffer, std::ops::Range<u32>, std::ops::Range<u32>, Option<wgpu::Buffer>);

/// REMASTER light split (#444 phase 2): the world's second vertex stream, `Scene::world_shares` in the order of a
/// world buffer (`src`: its `Scene::tris` index per vertex, `WorldVerts::src`; None = `Scene::tris` itself). #444 phase 3:
/// the vertices that are not world corners (`u32::MAX`, in `remaster_world`'s order) are the water bed `bed` (the track's
/// model at each vertex, `Split::of_verts`), then the tree models (`Scene::tree_shares`). #444 phase 4: each row carries
/// the vertex's smoothed normal after its shares (`split_row`; `Scene::world_normals`, the bed's and tree models' own).
/// None when the track has no split.
fn split_buffer(device: &wgpu::Device, s: &Scene, src: Option<&[u32]>, bed: Bed) -> Option<wgpu::Buffer> {
    let rows = split_rows(s, src, bed)?;
    Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("world light split"), contents: bytemuck::cast_slice(&rows), usage: SPLIT_USAGE }))
}

/// One row of a split stream (`SPLIT_ATTRS`, `split_row`).
type SplitRow = [u8; 16];

/// The water bed a world buffer holds (`Scene::water_bed` or the World Editor's live one) with its lift bytes
/// (`Scene::water_bed_lift`, 1:1, or empty: none).
type Bed<'a> = (&'a [Vertex], &'a [[u8; 4]]);

/// `split_buffer`'s rows. #691: a world corner's row ends with its lift bytes (`Scene::world_lift`); #691 phase B the bed's
/// (`Bed`) and the tree models' (`Scene::tree_shares`) too.
fn split_rows(s: &Scene, src: Option<&[u32]>, (bed, bed_lift): Bed) -> Option<Vec<SplitRow>> {
    if s.world_shares.is_empty() || s.world_shares.len() != s.tris.len() {
        return None;
    }
    use crate::lightsplit::{copy_lift, copy_light, copy_shares, NO_COPY, NO_LIFT};
    let normal = |i: usize| s.world_normals.get(i).copied().unwrap_or([0; 4]);
    let lift = |i: usize| s.world_lift.get(i).copied().unwrap_or(NO_LIFT);
    let rows: Vec<SplitRow> = match src {
        Some(src) => {
            let bed_shares = s.split.as_ref().map_or_else(Vec::new, |sp| sp.of_verts(bed));
            let bed_light = bed_shares.iter().enumerate().map(|(k, &sh)| copy_light(sh, bed_lift.get(k).copied().unwrap_or(NO_LIFT)));
            let mut extra = bed_light.chain(s.tree_shares.iter().copied());
            let mut extra_n = crate::lightsplit::normal_bytes(bed).into_iter().chain(crate::lightsplit::normal_bytes(&s.trees));
            src.iter()
                .map(|&i| {
                    if i == u32::MAX {
                        let l = extra.next().unwrap_or(NO_COPY);
                        split_row(copy_shares(&l), extra_n.next().unwrap_or([0; 4]), copy_lift(&l))
                    } else {
                        split_row(s.world_shares.get(i as usize).copied().unwrap_or(crate::lightsplit::NONE), normal(i as usize), lift(i as usize))
                    }
                })
                .collect()
        }
        None => s.world_shares.iter().enumerate().map(|(i, &sh)| split_row(sh, normal(i), lift(i))).collect(),
    };
    Some(rows)
}

/// REMASTER (#444 phase 4): one row of a split stream (`SPLIT_ATTRS`): the share bytes, the normal's snorm bytes, then
/// (#691) the lift bytes (`lightsplit::Split::world_lift`; `NO_LIFT` = the unshade step leaves the vertex alone).
fn split_row(sh: [u8; 8], n: [i8; 4], lift: [u8; 4]) -> SplitRow {
    let mut r = [0u8; 16];
    r[..8].copy_from_slice(&sh);
    r[8..12].copy_from_slice(&n.map(|x| x as u8));
    r[12..].copy_from_slice(&lift);
    r
}

/// REMASTER light split (#444 phase 3): the world fill's second stream (`Scene::fill_shares`, 1:1 with its vertices
/// `verts`, whose own normals it carries, #444 phase 4); None when no vertex has shares (no split: the fill draws through
/// the plain pipeline, as before).
/// REMASTER glass curtain walls (#626 phase 3): the glass triangles of `verts` (`procgen::glass::triangles`) for the
/// screen-space reflection pass; None without glass.
fn glass_buffer(device: &wgpu::Device, verts: &[Vertex], label: &str) -> Option<(wgpu::Buffer, u32)> {
    let t = crate::procgen::glass::triangles(verts);
    (!t.is_empty()).then(|| (device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(&t), usage: wgpu::BufferUsages::VERTEX }), t.len() as u32))
}

/// One draw of `Gpu::water_pass`: the pipeline, the mesh, its light split stream (the see-through glass's, #694 phase 2)
/// and the vertex count.
type WaterDraw<'a> = (&'a wgpu::RenderPipeline, &'a wgpu::Buffer, Option<&'a wgpu::Buffer>, u32);

/// REMASTER see-through glass (#694 phase 2): the triangles of the see-through styles (`procgen::glass::see_indices`) with
/// their rows of the light split stream (None where the mesh they come from draws without one), so the see-through pass
/// lights a pane through the same vertex stage as the opaque pass lit the glass around it.
struct GlassSee {
    verts: wgpu::Buffer,
    split: Option<wgpu::Buffer>,
    n: u32,
}

fn glass_see_verts(device: &wgpu::Device, verts: &[Vertex], idx: &[u32], split: Option<wgpu::Buffer>) -> GlassSee {
    let v: Vec<Vertex> = idx.iter().map(|&i| verts[i as usize]).collect();
    GlassSee { verts: device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("see-through glass"), contents: bytemuck::cast_slice(&v), usage: wgpu::BufferUsages::VERTEX }), split, n: v.len() as u32 }
}

/// The world's see-through glass under the styles' rows `params` (`Scene::glass_params`, or the ones a re-tag just made).
fn glass_see_world(device: &wgpu::Device, s: &Scene, params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) -> Option<GlassSee> {
    let idx = crate::procgen::glass::see_indices(&s.tris, params);
    (!idx.is_empty()).then(|| glass_see_verts(device, &s.tris, &idx, split_buffer(device, s, Some(&idx), (&[], &[]))))
}

/// The world fill's see-through glass (`verts` with its shares, as `fill_split_buffer` takes them: a split stream only
/// when the whole fill draws with one).
fn glass_see_fill(device: &wgpu::Device, verts: &[Vertex], shares: &[crate::lightsplit::CopyLight], params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) -> Option<GlassSee> {
    let idx = crate::procgen::glass::see_indices(verts, params);
    if idx.is_empty() {
        return None;
    }
    let split = (shares.len() == verts.len() && shares.iter().any(|sh| sh[3] > 127)).then(|| {
        let normals = crate::lightsplit::normal_bytes(verts);
        let rows: Vec<SplitRow> = idx.iter().map(|&i| split_row(crate::lightsplit::copy_shares(&shares[i as usize]), normals[i as usize], crate::lightsplit::copy_lift(&shares[i as usize]))).collect();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("see-through glass light split"), contents: bytemuck::cast_slice(&rows), usage: wgpu::BufferUsages::VERTEX })
    });
    Some(glass_see_verts(device, verts, &idx, split))
}

/// REMASTER hide boxes (#699): the world's glass under the styles' rows `params` without the triangles `Scene::fill_hide`
/// hides (drawn with the world fill): the screen-space reflection triangles (`.0`) and the see-through panes (`.1`, their
/// corners re-baked as `Scene::corner` gives them). Each None when the hide leaves that glass as it is (the readers then
/// take the whole world's: no-hide output unchanged), Some(None) when none of it is left.
type GlassCuts = (Option<Option<(wgpu::Buffer, u32)>>, Option<Option<GlassSee>>);
fn glass_cuts(device: &wgpu::Device, s: &Scene, params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) -> GlassCuts {
    let (ssr, see) = glass_cut_parts(s, params);
    let ssr = ssr.map(|v| glass_buffer(device, &v, "glass without hidden objects"));
    let see = see.map(|(verts, rows)| {
        (!verts.is_empty()).then(|| {
            let split = rows.map(|r| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("see-through glass light split"), contents: bytemuck::cast_slice(&r), usage: wgpu::BufferUsages::VERTEX }));
            let all: Vec<u32> = (0..verts.len() as u32).collect();
            glass_see_verts(device, &verts, &all, split)
        })
    });
    (ssr, see)
}

/// `glass_cuts` on the CPU: the kept glass triangles, and the kept see-through corners (re-baked) with their light split
/// rows (None without a split); None where the hide touches none of that glass.
#[allow(clippy::type_complexity)]
fn glass_cut_parts(s: &Scene, params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) -> (Option<Vec<Vertex>>, Option<(Vec<Vertex>, Option<Vec<SplitRow>>)>) {
    use crate::procgen::glass::is_glass;
    if s.fill_hide.is_empty() && s.hide_bake.is_empty() {
        return (None, None);
    }
    let hidden = |t: usize| s.fill_hide.get(t).copied().unwrap_or(false);
    let tris = s.tris.as_chunks::<3>().0;
    let ssr = tris
        .iter()
        .enumerate()
        .any(|(t, v)| hidden(t) && is_glass(v[0].env))
        .then(|| tris.iter().enumerate().filter(|&(t, v)| !hidden(t) && is_glass(v[0].env)).flat_map(|(_, v)| *v).collect());
    let idx = crate::procgen::glass::see_indices(&s.tris, params);
    let see = idx.iter().any(|&i| hidden(i as usize / 3) || s.hide_bake.contains_key(&i)).then(|| {
        let kept: Vec<u32> = idx.into_iter().filter(|&i| !hidden(i as usize / 3)).collect();
        let verts = kept.iter().map(|&i| Vertex { color: s.corner(i as usize).0, ..s.tris[i as usize] }).collect();
        let rows = split_rows(s, Some(&kept), (&[], &[])).map(|mut rows| {
            for (r, i) in rows.iter_mut().zip(&kept) {
                if let Some((_, b)) = s.hide_bake.get(i) {
                    r[..8].copy_from_slice(b);
                    // (#691 phase B: the lift scaled with the colour)
                    r[12..].copy_from_slice(&s.lift(*i as usize));
                }
            }
            rows
        });
        (verts, rows)
    });
    (ssr, see)
}

fn fill_split_buffer(device: &wgpu::Device, shares: &[crate::lightsplit::CopyLight], verts: &[Vertex]) -> Option<wgpu::Buffer> {
    (!verts.is_empty() && shares.len() == verts.len() && shares.iter().any(|sh| sh[3] > 127)).then(|| {
        // (#691 phase B: with the lift of the corner each vertex copies)
        let rows: Vec<SplitRow> = shares.iter().zip(crate::lightsplit::normal_bytes(verts)).map(|(sh, n)| split_row(crate::lightsplit::copy_shares(sh), n, crate::lightsplit::copy_lift(sh))).collect();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("world fill light split"), contents: bytemuck::cast_slice(&rows), usage: SPLIT_USAGE })
    })
}

/// REMASTER light split (#444 phase 3): the grass's second stream (`Scene::grass_shares`, 12 bytes a vertex since #691 phase
/// B: the shares, then the lift), always there with the grass (all zeros = drawn as the bake without a split), a storage
/// buffer too (the Ultra blades read it at their roots).
fn grass_split_buffer(device: &wgpu::Device, shares: &[crate::lightsplit::CopyLight], n: usize) -> wgpu::Buffer {
    let zeros: Vec<crate::lightsplit::CopyLight>;
    let data = if shares.len() == n {
        shares
    } else {
        zeros = vec![crate::lightsplit::NO_COPY; n];
        &zeros[..]
    };
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("grass light split"), contents: bytemuck::cast_slice(data), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE })
}

/// The world without the triangles tagged as water (`hide`, `Scene::water_hide`) laid out as
/// `WorldVerts` with the tree cards (`trees_hide`, `Scene::tree_hide`) and models (`trees`), or None when
/// there is no water and no tree. The water's generated bed (`bed`) goes in place of its triangles
/// (and an area's bed, which hides nothing, is added to the whole world).
fn remaster_world(tris: &[Vertex], hide: &[bool], bed: &[Vertex], trees_hide: &[bool], trees: &[Vertex]) -> Option<WorldVerts> {
    if hide.is_empty() && bed.is_empty() && trees_hide.is_empty() {
        return None;
    }
    let flag = |m: &[bool], i: usize| m.get(i).copied().unwrap_or(false);
    let kept: Vec<usize> = (0..tris.len() / 3).filter(|&i| !flag(hide, i)).collect();
    let corners = |card: bool| kept.iter().filter(move |&&i| flag(trees_hide, i) == card).flat_map(|&i| (0..3).map(move |k| (3 * i + k) as u32));
    let mut src: Vec<u32> = corners(true).collect();
    let cards = src.len() as u32;
    src.extend(corners(false));
    src.extend(std::iter::repeat_n(u32::MAX, bed.len()));
    let world = src.len() as u32;
    src.extend(std::iter::repeat_n(u32::MAX, trees.len()));
    let end = src.len() as u32;
    let mut extra = bed.iter().chain(trees);
    let verts = src.iter().map(|&i| if i == u32::MAX { *extra.next().expect("one bed or tree vertex per extra index") } else { tris[i as usize] }).collect();
    Some(WorldVerts { verts, off: 0..world, on: cards..end, src, fix: Vec::new() })
}

/// REMASTER hide boxes (#687 phase 2): the world without the objects `Scene::fill_hide` hides (drawn with the world fill),
/// laid out as `remaster_world` does: with the water texture (`.0`, water off) and without the triangles the water
/// `water_hide` / `bed` replace (`.1`, water on; None without water). Both None when nothing is hidden.
fn cut_worlds(s: &Scene, water_hide: &[bool], bed: &[Vertex]) -> (Option<WorldVerts>, Option<WorldVerts>) {
    // #689: the corners a hidden lamp's pool reaches, re-baked without it (`Scene::hide_bake`), so it is gone past the
    // per-pixel hand-over too
    let unpool = &s.hide_bake;
    if s.fill_hide.is_empty() && unpool.is_empty() {
        return (None, None);
    }
    // (a box that hides a pool light but no triangle still re-bakes)
    let none;
    let fill_hide = if s.fill_hide.is_empty() {
        none = vec![false; s.tris.len() / 3];
        &none[..]
    } else {
        &s.fill_hide[..]
    };
    let rebake = |mut w: WorldVerts| {
        if !unpool.is_empty() {
            for (j, &i) in w.src.iter().enumerate() {
                if let Some(&(k, b)) = unpool.get(&i) {
                    let c = &mut w.verts[j].color;
                    (c[0], c[1], c[2]) = (c[0] * k[0], c[1] * k[1], c[2] * k[2]);
                    w.fix.push((j as u32, b));
                }
            }
        }
        w
    };
    let cut = remaster_world(&s.tris, fill_hide, &[], &s.tree_hide, &s.trees).map(rebake);
    let dry = (!water_hide.is_empty() || !bed.is_empty())
        .then(|| {
            let both: Vec<bool> = fill_hide.iter().enumerate().map(|(i, &h)| h || water_hide.get(i).copied().unwrap_or(false)).collect();
            remaster_world(&s.tris, &both, bed, &s.tree_hide, &s.trees)
        })
        .flatten()
        .map(rebake);
    (cut, dry)
}

/// The light split stream of a world variant `w` (`split_buffer`) with its re-baked rows (`WorldVerts::fix`, #689).
fn world_split(device: &wgpu::Device, s: &Scene, w: &WorldVerts, bed: Bed) -> Option<wgpu::Buffer> {
    if w.fix.is_empty() {
        return split_buffer(device, s, Some(&w.src), bed);
    }
    let mut rows = split_rows(s, Some(&w.src), bed)?;
    for &(j, b) in &w.fix {
        rows[j as usize][..8].copy_from_slice(&b);
        // (#691 phase B: the lift scaled with the colour, `Scene::lift`)
        rows[j as usize][12..].copy_from_slice(&s.lift(w.src[j as usize] as usize));
    }
    Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("world light split"), contents: bytemuck::cast_slice(&rows), usage: SPLIT_USAGE }))
}

/// REMASTER hide boxes (#687 phase 2): what of the original's street lamps the hide boxes take away with the world fill
/// (`fill::hide_point`: the halo's middle, the lamp's light point, the pool light inside a box grown by `HIDE_GROW`): the
/// world halos that stay (None: all of them), per original lamp whether it is off and per pool whether it is off (empty:
/// none is).
#[derive(Default)]
struct HideLights {
    halos: Option<Vec<HaloInst>>,
    lamp_off: Vec<bool>,
    pool_off: Vec<bool>,
    /// #689: per MYW point light (`PointLights::lights`) whether it is off: a positive light inside a box (the cars' and
    /// scene objects' light of a hidden lamp, `set_myw`); authored shade stays
    myw_off: Vec<bool>,
}

fn hide_lights(boxes: &[crate::procgen::fill::HideBox], halos: &[HaloInst], lamps: &[LampLight], pools: &[crate::lightsplit::Pool], myw: &[crate::scene::ViewLight]) -> HideLights {
    use crate::procgen::fill::hide_point;
    if boxes.is_empty() {
        return HideLights::default();
    }
    let mask = |v: Vec<bool>| if v.contains(&true) { v } else { Vec::new() };
    let keep: Vec<HaloInst> = halos.iter().filter(|h| !hide_point(boxes, (h.p0 + h.p1) * 0.5)).copied().collect();
    HideLights {
        halos: (keep.len() != halos.len()).then_some(keep),
        lamp_off: mask(lamps.iter().map(|l| hide_point(boxes, l.pos)).collect()),
        pool_off: crate::procgen::fill::pool_off(boxes, pools),
        myw_off: mask(myw.iter().map(|l| l.scale > 0.0 && hide_point(boxes, l.pos)).collect()),
    }
}

/// REMASTER Ultra grass blades: workgroups per grass triangle (grass.wgsl `BLADE_SLICES`, each
/// takes every n-th blade cell of the triangle, so a big meadow polygon spreads over the GPU)
/// and the widest dispatch row (the per-dimension limit)
const BLADE_SLICES: u32 = 16;
const BLADE_GROUP: u32 = 64;
const BLADE_DISPATCH_W: u32 = 65535;

/// REMASTER Ultra grass blades: the pipeline constants of grass.wgsl's blade entry points
fn blade_constants() -> [(&'static str, f64); 3] {
    [("BLADE_MAX", crate::procgen::grass::ULTRA_MAX_BLADES as f64), ("BLADE_SLICES", BLADE_SLICES as f64), ("BLADE_GROUP", BLADE_GROUP as f64)]
}

/// REMASTER sky dome (09-remaster 9.32): the texture of an HDRI (all its mips, RGBA16F; a 1x1 stand-in without one).
fn hdri_texture(d: &wgpu::Device, h: Option<&crate::sky::Hdri>) -> wgpu::Texture {
    let (hw, hh, hmips) = h.map_or((1, 1, 1), |h| (h.width, h.height, h.mip_levels));
    d.create_texture(&wgpu::TextureDescriptor {
        label: Some("sky hdri"),
        size: wgpu::Extent3d { width: hw, height: hh, depth_or_array_layers: 1 },
        mip_level_count: hmips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Upload mip `lvl` of `h` into `tex` (`hdri_texture`): all levels one after the other, mip 0 first, RGBA16F (8 bytes a texel).
fn write_hdri_mip(q: &wgpu::Queue, tex: &wgpu::Texture, h: Option<&crate::sky::Hdri>, lvl: u32) {
    let (hw, hh, data) = match h {
        Some(h) => (h.width, h.height, h.data.as_slice()),
        None => (1, 1, &[0u8; 8][..]),
    };
    let dims = |k: u32| ((hw >> k).max(1), (hh >> k).max(1));
    let offset: usize = (0..lvl).map(|k| { let (w, h) = dims(k); (w * h * 8) as usize }).sum();
    let (w, h) = dims(lvl);
    q.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: lvl, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &data[offset..offset + (w * h * 8) as usize],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

/// REMASTER grass: the shells' vertex buffer, a storage buffer too (the Ultra blade placement
/// walks its triangles)
/// REMASTER hide boxes (#699): the wet road's cut (`Scene::wet_cut`) as `GpuScene::wet_cut` holds it.
fn wet_buffer(device: &wgpu::Device, cut: Option<&[Vertex]>) -> Option<Option<(wgpu::Buffer, u32)>> {
    cut.map(|v| (!v.is_empty()).then(|| (device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("wet road without hidden objects"), contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::VERTEX }), v.len() as u32)))
}

fn grass_buffer(device: &wgpu::Device, verts: &[Vertex]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("grass"), contents: bytemuck::cast_slice(verts), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE })
}

/// REMASTER grass: a body's shell count at a level (0 = none drawn).
fn grass_shells(shells: f32, level: GrassLevel) -> u32 {
    if level == GrassLevel::Off {
        return 0;
    }
    ((shells * level.factor()).round() as u32).max(1)
}

/// REMASTER local lights (#444 phase 4) [design choice]: the white balance of the dynamic lights' surface colour (shader
/// `world_tint`): the corner colours hold the colour of the track's own ambient light (NeoCity's blue, Goldbridge's
/// lilac), so their mean over the corners with shares, each weighted by its ambient rest share (the shares' luma: stage B,
/// the fits' channels are not trusted), is taken as grey; per channel 1 / that mean, the largest 1. All 1 without shares.
fn tint_balance(tris: &[Vertex], shares: &[[u8; 8]]) -> [f32; 3] {
    let luma = |c: &[u8]| (0.3 * c[0] as f64 + 0.59 * c[1] as f64 + 0.11 * c[2] as f64) / 255.0;
    let mut sum = [0.0f64; 3];
    for (v, sh) in tris.iter().zip(shares).filter(|(_, sh)| sh[3] >= 128) {
        let rest = (1.0 - luma(&sh[0..3]) - luma(&sh[4..7])).max(0.0);
        for (s, c) in sum.iter_mut().zip(v.color) {
            *s += c as f64 * rest;
        }
    }
    if sum.iter().any(|&x| x <= 1e-6) {
        return [1.0; 3];
    }
    let inv = sum.map(|x| 1.0 / x);
    let top = inv.iter().copied().fold(0.0, f64::max);
    inv.map(|x| (x / top) as f32)
}

/// REMASTER light split (#444 phase 3 stage B): `GpuScene::split_mean` of the world's shares (`[u8; 8]` per corner, the
/// directional rgb + has-shares, the lamp rgb)
fn split_mean(shares: &[[u8; 8]]) -> [f32; 3] {
    let luma = |c: &[u8]| (0.3 * c[0] as f64 + 0.59 * c[1] as f64 + 0.11 * c[2] as f64) / 255.0;
    let mut sum = [0.0f64; 3];
    for c in shares.iter().filter(|c| c[3] >= 128) {
        sum[0] += luma(&c[0..3]);
        sum[1] += luma(&c[4..7]);
        sum[2] += 1.0;
    }
    let n = shares.len().max(1) as f64;
    sum.map(|x| (x / n) as f32)
}

/// REMASTER light split (#444 phase 2): the world's second stream, `SplitRow` per vertex (`split_row`): the directional
/// share rgb + has-shares, the lamp share rgb + the ambient part (`lightsplit::world_shares`), the smoothed normal (#444
/// phase 4, `lightsplit::smooth_normals`), the lift (#691, `lightsplit::Split::world_lift`) (shader.wgsl `vs_remaster_world`)
const SPLIT_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![6 => Unorm8x4, 7 => Unorm8x4, 8 => Snorm8x4, 9 => Unorm8x4];
/// The grass's second stream: the share bytes and (#691 phase B) the lift (`lightsplit::CopyLight`, `grass_split_buffer`,
/// `vs_grass`)
const GRASS_SPLIT_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![6 => Unorm8x4, 7 => Unorm8x4, 8 => Unorm8x4];

/// The usage of a mesh's vertex buffer (the world and its variants, the fill, the cars). REMASTER ray tracing (#625,
/// rt.rs) fills its vertex pool with GPU copies of them, so on a device with it (`rt`) they may be copied from; without
/// it they are `VERTEX` alone, as ever.
/// REMASTER light split streams (`split_buffer`, `world_split`, `fill_split_buffer`): drawn, and copied from by the ray
/// tracing's light split pool (#625 phase 3, rt.rs). [design choice] COPY_SRC on every device, not `mesh_usage`'s RT
/// devices only: the flag changes nothing drawn, and the streams are made in places that do not know the device's RT.
const SPLIT_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::VERTEX.union(wgpu::BufferUsages::COPY_SRC);

fn mesh_usage(rt: bool) -> wgpu::BufferUsages {
    wgpu::BufferUsages::VERTEX | if rt { wgpu::BufferUsages::COPY_SRC } else { wgpu::BufferUsages::empty() }
}

/// The `Vertex` attributes of the scene pipelines (shader.wgsl's vertex inputs).
const SCENE_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Float32x3, 5 => Float32];

/// What a scene pipeline is built from: `scene_pipes`' arguments.
#[derive(Clone, Copy)]
struct PipeCtx<'a> {
    device: &'a wgpu::Device,
    src: &'a PipeSrc,
    color_format: wgpu::TextureFormat,
    samples: u32,
    remaster: bool,
    water: Option<(&'a wgpu::ShaderModule, &'a wgpu::PipelineLayout)>,
    grass: Option<&'a wgpu::ShaderModule>,
    alpha_out: bool,
    shade: bool,
}

/// One pipeline of a `scene_pipes` set. (REMASTER ray tracing, #625: `Gpu::rt_pipes` builds its mesh pipelines here too,
/// the same state from the RT shader module and layout.)
fn scene_pipe(c: &PipeCtx, topology: wgpu::PrimitiveTopology, label: &str, kind: Pass, split: bool) -> wgpu::RenderPipeline {
    let PipeCtx { device, src, color_format, samples, remaster, water, grass, alpha_out, shade } = *c;
    let (shader, pl) = (&src.shader, if remaster { &src.remaster_layout } else { &src.layout });
    let vbuf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &SCENE_ATTRS };
    // REMASTER menu car preview (`alpha_out`): its offscreen frame's alpha is the premultiplied composite's coverage, so
    // the additive passes (halos, sparks, hologram) add light and leave it alone
    let additive_alpha = if alpha_out { wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add } } else { wgpu::BlendComponent::OVER };
    // REMASTER light split (#444 phase 2): `split` adds the world's second stream (`SPLIT_ATTRS`) and `vs_remaster_world`
    let split_buf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<SplitRow>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &SPLIT_ATTRS };
    let grass_split_buf = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<crate::lightsplit::CopyLight>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &GRASS_SPLIT_ATTRS };
    let both = [Some(vbuf.clone()), Some(if kind == Pass::Grass { grass_split_buf.clone() } else { split_buf.clone() })];
    let buffers = &both[..1 + split as usize];
    let sky = matches!(kind, Pass::Sky | Pass::SkyCube | Pass::SkyDome | Pass::SkyCubeDome | Pass::SkyDynamic | Pass::HellSky);
    let overlay = matches!(kind, Pass::Glenz(_) | Pass::Shadow | Pass::WheelDisc | Pass::Skid | Pass::SkidFlat | Pass::Halo | Pass::Smoke | Pass::Spark | Pass::LightWall | Pass::Xray | Pass::WireXray | Pass::Holo | Pass::HoloFill | Pass::Ghost | Pass::Water | Pass::Wet | Pass::GlassSsr | Pass::GlassSee);
    // (the menu car preview's set keeps the plain colour key: its alpha is the premultiplied composite's, not a coverage)
    let a2c = remaster && samples > 1 && !alpha_out && matches!(kind, Pass::Mesh(_) | Pass::Grass);
    let wire = matches!(kind, Pass::Wire | Pass::WireFill | Pass::WireXray);
    let modern = remaster && !sky && !wire && !matches!(kind, Pass::Halo | Pass::Smoke | Pass::Spark | Pass::LightWall | Pass::Holo | Pass::HoloFill | Pass::Water | Pass::Wet | Pass::GlassSsr | Pass::GlassSee | Pass::GlassDepth);
    let disc = kind == Pass::WheelDisc;
    let constants = [("ALPHA_TO_COVERAGE", a2c as u32 as f64), ("WHEEL_DISC", disc as u32 as f64)];
    // CLASSIC world fog (#461, shader.wgsl `D3D_WORLD`): the world pass 0x438f34 -> 0x43911c (draw mode 1) shares the
    // objects' D3D converter, so the pipelines that draw the world (and their silhouettes) mark it; shadows, lines
    // and skid marks have pipelines of their own
    let world_constants: &[(&str, f64)] = if !remaster && matches!(kind, Pass::Mesh(_) | Pass::Far(_) | Pass::Glenz(_)) { &[("D3D_WORLD", 1.0)] } else if disc { &[("WHEEL_DISC", 1.0)] } else { &[] };
    let (shader, pl) = match (water, grass) {
        (Some(w), _) if matches!(kind, Pass::Water | Pass::Wet | Pass::GlassSsr | Pass::GlassSee) => w,
        (_, Some(gs)) if kind == Pass::Grass => (gs, &src.grass_layout),
        // REMASTER Dynamic sky: the cloud map is its group 3
        _ if kind == Pass::SkyDynamic => (shader, &src.sky_layout),
        _ => (shader, pl),
    };
    let color = wgpu::ColorTargetState {
        format: color_format,
        blend: match kind {
            Pass::Shadow | Pass::WheelDisc | Pass::Skid | Pass::Water => Some(wgpu::BlendState::ALPHA_BLENDING),
            // CLASSIC marks multiply the frame by their colour (0x442911)
            Pass::SkidFlat => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Src, operation: wgpu::BlendOperation::Add },
                alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            }),
            // CLASSIC far silhouettes: CueColour (1 - a) + frame a (0x442170, 0x44217b); the target keeps its alpha
            Pass::Far(_) => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusSrcAlpha, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
                alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            }),
            // REMASTER wet road: its reflection plus the pixel under it times src_alpha; the alpha stays
            Pass::Wet => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
                alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            }),
            // REMASTER smoke: ordinary alpha blending, back to front
            Pass::Smoke => Some(wgpu::BlendState::ALPHA_BLENDING),
            // the hologram only adds light
            Pass::Holo | Pass::HoloFill => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                alpha: additive_alpha,
            }),
            // CLASSIC halos add light: textured ONE / ONE, flat, no fog, no z write (0x4427af..0x44283e) [O]; so do sparks [I]
            // and remote (ghost) cars: list 0x4ebe3c, untextured ONE / ONE, no fog, no z write (0x442c94..0x442ce2) [O, #253]
            // and Glenz's Phong pass: ONE / ONE, no fog (3.1 0x45ad4a) [O, #549]
            Pass::Halo | Pass::Spark | Pass::LightWall | Pass::Ghost | Pass::Glenz(_) => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                alpha: additive_alpha,
            }),
            _ => None,
        },
        // the coverage alpha is not a colour: the target keeps its cleared alpha
        write_mask: if a2c { wgpu::ColorWrites::COLOR } else { wgpu::ColorWrites::ALL },
    };
    // REMASTER velocity blur (#690): with `shade` every pipeline has the car shadows' factor as a second target (the main
    // pass draws into both up to its split); the world (`Mesh`) and the grass write it, the rest leave it as cleared
    let takes_shade = shade && modern && matches!(kind, Pass::Mesh(_) | Pass::Grass);
    let targets = [Some(color), Some(wgpu::ColorTargetState { format: SHADE, blend: None, write_mask: if takes_shade { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() } })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if kind == Pass::HellSky { "vs_hell_sky" } else if sky { "vs_sky" } else if wire { "vs_flat" } else if matches!(kind, Pass::Skid | Pass::SkidFlat | Pass::LightWall) { "vs_skid" } else if kind == Pass::Water { "vs_water" } else if kind == Pass::Grass { "vs_grass" } else if kind == Pass::Ghost { "vs_ghost" } else if split { "vs_remaster_world" } else if remaster { "vs_remaster" } else { "vs_main" }),
            compilation_options: wgpu::PipelineCompilationOptions { constants: world_constants, ..Default::default() },
            buffers: if sky { &[] } else { buffers },
        },
        primitive: match kind {
            Pass::Ghost => wgpu::PrimitiveState { topology, front_face: wgpu::FrontFace::Ccw, cull_mode: Some(wgpu::Face::Back), ..Default::default() },
            // REMASTER glass reflections (#626 phase 3): culled as the world's `Mesh(false)`, so a face the world pass
            // culled is not drawn over what lies behind it
            // (#694 phase 2: the see-through pass and its depth too)
            Pass::GlassSsr | Pass::GlassSee | Pass::GlassDepth => wgpu::PrimitiveState { topology, front_face: wgpu::FrontFace::Ccw, cull_mode: Some(wgpu::Face::Back), ..Default::default() },
            Pass::Mesh(mirror) | Pass::Far(mirror) | Pass::Glenz(mirror) => wgpu::PrimitiveState {
                topology,
                front_face: if mirror { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            _ => wgpu::PrimitiveState { topology, cull_mode: None, ..Default::default() },
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(!sky && !overlay),
            depth_compare: Some(if sky || matches!(kind, Pass::Xray | Pass::WireXray | Pass::Holo | Pass::HoloFill) { wgpu::CompareFunction::Always } else { wgpu::CompareFunction::LessEqual }),
            stencil: Default::default(),
            // shadows are drawn with a z bias (0x438308 swaps in 0x4ec080/84)
            bias: if matches!(kind, Pass::Shadow | Pass::Skid | Pass::SkidFlat | Pass::Wet) { wgpu::DepthBiasState { constant: -8, slope_scale: -1.0, clamp: 0.0 } } else if kind == Pass::WireFill { wgpu::DepthBiasState { constant: 2, slope_scale: 1.0, clamp: 0.0 } } else { Default::default() },
        }),
        multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: a2c },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(match kind {
                Pass::Sky => "fs_sky",
                Pass::SkyCube => "fs_sky_cube",
                Pass::SkyDome => "fs_sky_dome",
                Pass::SkyCubeDome => "fs_sky_cube_dome",
                Pass::SkyDynamic => "fs_sky_dynamic",
                Pass::HellSky => "fs_hell_sky",
                // REMASTER: the analytic halo shape (09-remaster 9.11)
                Pass::Halo if remaster => "fs_halo_remaster",
                Pass::Halo => "fs_halo",
                Pass::Smoke => "fs_smoke",
                Pass::Spark => "fs_spark",
                Pass::LightWall => "fs_light_wall",
                Pass::Holo => "fs_holo",
                Pass::Water => "fs_water",
                Pass::Wet => "fs_wet",
                Pass::GlassSsr => "fs_glass_ssr",
                Pass::GlassSee => "fs_glass_see",
                Pass::GlassDepth => "fs_glass_depth",
                Pass::Grass if takes_shade => "fs_grass_shade",
                Pass::Grass => "fs_grass",
                Pass::Skid => "fs_skid",
                Pass::SkidFlat => "fs_skid_flat",
                Pass::HoloFill => "fs_holo_fill",
                Pass::Wire | Pass::WireFill | Pass::WireXray => "fs_flat",
                Pass::Far(_) => "fs_far",
                Pass::Glenz(_) => "fs_glenz",
                Pass::Ghost => "fs_ghost",
                _ if takes_shade => "fs_remaster_shade",
                _ if modern => "fs_remaster",
                _ => "fs_main",
            }),
            compilation_options: wgpu::PipelineCompilationOptions { constants: if modern { &constants } else { &[] }, ..Default::default() },
            // (#694 phase 2: the see-through glass's depth pass has no colour target)
            targets: if kind == Pass::GlassDepth { &[] } else { &targets[..1 + shade as usize] },
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// `water`: REMASTER the water shader and layout for this sample count (the water pipeline's own).
/// `grass`: REMASTER the grass shader (the Remaster layout plus the edge map group).
#[allow(clippy::too_many_arguments)]
fn scene_pipes(device: &wgpu::Device, src: &PipeSrc, color_format: wgpu::TextureFormat, samples: u32, remaster: bool, water: Option<(&wgpu::ShaderModule, &wgpu::PipelineLayout)>, grass: Option<&wgpu::ShaderModule>, alpha_out: bool, shade: bool) -> Pipes {
    let c = PipeCtx { device, src, color_format, samples, remaster, water, grass, alpha_out, shade };
    let pipe_with = |topology, label, kind: Pass, split: bool| scene_pipe(&c, topology, label, kind, split);
    let pipe = |topology, label, kind: Pass| pipe_with(topology, label, kind, false);
    Pipes {
        water: water.map(|_| pipe(wgpu::PrimitiveTopology::TriangleList, "water", Pass::Water)),
        wet: water.filter(|_| remaster).map(|_| pipe(wgpu::PrimitiveTopology::TriangleList, "wet road", Pass::Wet)),
        glass_ssr: water.filter(|_| remaster).map(|_| pipe(wgpu::PrimitiveTopology::TriangleList, "glass reflections", Pass::GlassSsr)),
        glass_see: water.filter(|_| remaster && !shade).map(|_| [false, true].map(|split| pipe_with(wgpu::PrimitiveTopology::TriangleList, "see-through glass", Pass::GlassSee, split))),
        glass_depth: water.filter(|_| remaster && !shade).map(|_| pipe(wgpu::PrimitiveTopology::TriangleList, "see-through glass depth", Pass::GlassDepth)),
        // (#444 phase 3: the grass takes the light split stream, `vs_grass`)
        grass: grass.map(|_| pipe_with(wgpu::PrimitiveTopology::TriangleList, "grass", Pass::Grass, true)),
        tri: pipe(wgpu::PrimitiveTopology::TriangleList, "tris", Pass::Mesh(false)),
        tri_mirror: pipe(wgpu::PrimitiveTopology::TriangleList, "tris mirrored", Pass::Mesh(true)),
        tri_split: remaster.then(|| [false, true].map(|m| pipe_with(wgpu::PrimitiveTopology::TriangleList, "world with light split", Pass::Mesh(m), true))),
        line: pipe(wgpu::PrimitiveTopology::LineList, "lines", Pass::Opaque),
        sky: pipe(wgpu::PrimitiveTopology::TriangleList, "sky", Pass::Sky),
        hell_sky: pipe(wgpu::PrimitiveTopology::TriangleList, "hell sky", Pass::HellSky),
        sky_cube: pipe(wgpu::PrimitiveTopology::TriangleList, "sky cube", Pass::SkyCube),
        sky_dome: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "sky dome", Pass::SkyDome)),
        sky_cube_dome: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "sky cube dome", Pass::SkyCubeDome)),
        sky_dynamic: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "sky dynamic", Pass::SkyDynamic)),
        shadow: pipe(wgpu::PrimitiveTopology::TriangleList, "shadows", Pass::Shadow),
        skid_flat: pipe(wgpu::PrimitiveTopology::TriangleList, "skid marks flat", Pass::SkidFlat),
        skid: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "skid marks", Pass::Skid)),
        light_wall: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "light walls", Pass::LightWall)),
        wheel_disc: remaster.then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "wheel blur discs", Pass::WheelDisc)),
        halo: pipe(wgpu::PrimitiveTopology::TriangleList, "halos", Pass::Halo),
        smoke: pipe(wgpu::PrimitiveTopology::TriangleList, "smoke", Pass::Smoke),
        spark: pipe(wgpu::PrimitiveTopology::TriangleList, "sparks", Pass::Spark),
        xray: pipe(wgpu::PrimitiveTopology::LineList, "debug x-ray lines", Pass::Xray),
        xray_solid: pipe(wgpu::PrimitiveTopology::TriangleList, "debug x-ray solids", Pass::Xray),
        wire: pipe(wgpu::PrimitiveTopology::LineList, "wire edges", Pass::Wire),
        wire_fill: pipe(wgpu::PrimitiveTopology::TriangleList, "wire fill", Pass::WireFill),
        wire_xray: pipe(wgpu::PrimitiveTopology::LineList, "wire x-ray edges", Pass::WireXray),
        holo: pipe(wgpu::PrimitiveTopology::LineList, "hologram edges", Pass::Holo),
        holo_fill: pipe(wgpu::PrimitiveTopology::TriangleList, "hologram shell", Pass::HoloFill),
        // REMASTER draws the ghost as a hologram instead
        ghost: (!remaster).then(|| pipe(wgpu::PrimitiveTopology::TriangleList, "ghost car", Pass::Ghost)),
        far: (!remaster).then(|| [false, true].map(|m| pipe(wgpu::PrimitiveTopology::TriangleList, "far silhouettes", Pass::Far(m)))),
        glenz: (!remaster).then(|| [false, true].map(|m| pipe(wgpu::PrimitiveTopology::TriangleList, "glenz phong", Pass::Glenz(m)))),
        blur: blur_pipeline(device, src, color_format, samples),
    }
}

/// REMASTER car shadows: a depth map of the cars seen from the sun (09-remaster 9.15).
struct ShadowMap {
    view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    /// group 2 of the Remaster pipelines (reads the map)
    read: wgpu::BindGroup,
    /// group 2 of the caster pass (the uniform only: the map is its depth target)
    write: wgpu::BindGroup,
    pipe: wgpu::RenderPipeline,
    /// the comparison sampler of `read` (the velocity blur's shadow lookups too)
    sampler: wgpu::Sampler,
}

/// REMASTER lamp shadows: the depth atlas of the cars seen from the street lamps.
struct SpotShadows {
    uniform: wgpu::Buffer,
    /// group 2 of the Remaster pipelines: sun map + this atlas
    read: wgpu::BindGroup,
    /// per layer: depth target, its `ShadowU` buffer and bind group (group 2 of the caster pass)
    casters: Vec<(wgpu::TextureView, wgpu::Buffer, wgpu::BindGroup)>,
    pipe: wgpu::RenderPipeline,
}

/// shader.wgsl `SpotU`: per layer the world -> clip matrix, (lamp position, range) and
/// (fade, bias in metres, 1 / map size, cosine of the shadow cone's half angle) and (tan per texel, PCF radius);
/// `light.w` is the shadow range.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SpotU {
    vp: [[f32; 16]; SPOT_LAYERS],
    light: [[f32; 4]; SPOT_LAYERS],
    p: [[f32; 4]; SPOT_LAYERS],
    q: [[f32; 4]; SPOT_LAYERS],
}

/// REMASTER volumetric fog sun shafts [design choice, 17-fog-rework.md "Sun shafts"]: a depth map of the
/// world, the cars and the scene objects seen from the real sun, fitted to the view frustum. Not the cars'
/// map (`ShadowMap`): that one is small, fitted to the cars and looks straight down on dim tracks.
struct ShaftMap {
    view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    /// group 2 of the caster pass
    write: wgpu::BindGroup,
    pipe: wgpu::RenderPipeline,
    /// comparison sampler of the froxel injection
    sampler: wgpu::Sampler,
}

/// REMASTER world sun shadows (#444 phase 6, 09-remaster 9.15): the world, its fill and the scene objects seen from the
/// live sun in `CASCADES` layers of one depth array, each fitted round a slice of the main view's frustum (`cascade_fit`),
/// then the cars alone in `CAR_CASCADES` more layers at the first layers' matrices (stage B).
struct Cascades {
    /// the array (group 2 binding 5)
    view: wgpu::TextureView,
    /// shader.wgsl `CascadeU` (group 2 binding 6)
    uniform: wgpu::Buffer,
    /// per world layer: depth target, its caster `ShadowU` buffer and bind group (group 2 of the caster pass)
    casters: Vec<(wgpu::TextureView, wgpu::Buffer, wgpu::BindGroup)>,
    /// per car layer: its depth target (drawn with the caster group of the world layer it shares the matrix with)
    car_layers: Vec<wgpu::TextureView>,
    /// alpha-tested caster (`vs_shadow_uv` / `fs_shadow_alpha`): colour-keyed texels (fences, cards) cast nothing
    pipe: wgpu::RenderPipeline,
    /// the cars' caster (`vs_shadow`, as the car map's)
    car_pipe: wgpu::RenderPipeline,
}

/// shader.wgsl `CascadeU`: per layer the world -> light clip matrix and (texel m, depth m, bias in map units, 1 / size);
/// `p` (strength by the sun's elevation, fade start m, fade end m, `SUN_SHADOW_SHARE_K`), `c` the camera the fade is
/// measured from (w: the blend band between layers, in map uv), `q` (x: `CASCADE_CLOUDS`, y: the cars' layers drawn,
/// z / w: `CASCADE_OPEN_MIN` / `CASCADE_OPEN_FULL`), `r` the unshade step (#691: x `WORLD_UNSHADE`, 0 = off).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CascadeU {
    vp: [[f32; 16]; CASCADES],
    l: [[f32; 4]; CASCADES],
    p: [f32; 4],
    c: [f32; 4],
    q: [f32; 4],
    r: [f32; 4],
}

/// Edge of the fog shadow map (texels).
const SHAFT_SIZE: u32 = 1024;
// How far from the camera the shafts reach (m); further froxels are lit.
motor_tune::tunable! {
    /// How far from the camera the light shafts of the volumetric fog reach; further froxels are lit.
    /// range: 20..400
    /// unit: m
    /// area: Graphics/Shadows
    SHAFT_RANGE: f32 = 150.0;
}
// Depth bias of the fog shadow lookup (m).
motor_tune::tunable! {
    /// Depth bias of the fog shadow lookup.
    /// range: 0..3
    /// unit: m
    /// area: Graphics/Shadows
    SHAFT_BIAS: f32 = 0.6;
}
// The map's window grows in steps of this many metres, so it does not breathe as the camera turns.
motor_tune::tunable! {
    /// The fog shadow map's window grows in steps of this many metres, so it does not breathe as the camera turns.
    /// range: 1..40
    /// unit: m
    /// area: Graphics/Shadows
    SHAFT_STEP: f32 = 8.0;
}

/// The sun's orthographic view of the view frustum between `NEAR` and `range` (`corners`: its 8 points) and of the
/// casters up to `world` (min, max): world -> light clip space and the depth range in metres. `sun` points towards the sun.
/// The window snaps to whole texels in light space. `None` for a sun under the horizon.
fn shaft_matrix(corners: &[Vec3; 8], world: (Vec3, Vec3), sun: Vec3) -> Option<(Mat4, f32)> {
    if sun.y < 0.05 {
        return None;
    }
    let sun = sun.normalize();
    let up = if sun.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
    let v0 = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    let bounds = |pts: &mut dyn Iterator<Item = Vec3>| pts.map(|p| v0.transform_point3(p)).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let (lo, hi) = bounds(&mut corners.iter().copied());
    let (w_lo, w_hi) = world;
    let (_, box_hi) = bounds(&mut (0..8).map(|i| Vec3::new(if i & 1 == 0 { w_lo.x } else { w_hi.x }, if i & 2 == 0 { w_lo.y } else { w_hi.y }, if i & 4 == 0 { w_lo.z } else { w_hi.z })));
    // x, y: the frustum's box, a square of whole steps; z: from the casters nearest the sun to the frustum's far side
    let half = (((hi.x - lo.x).max(hi.y - lo.y) * 0.5 + 1.0) / SHAFT_STEP.get().max(0.1)).ceil() * SHAFT_STEP.get().max(0.1);
    let texel = 2.0 * half / SHAFT_SIZE as f32;
    let (cx, cy) = (((lo.x + hi.x) * 0.5 / texel).round() * texel, ((lo.y + hi.y) * 0.5 / texel).round() * texel);
    // view space looks down -z: a larger z is nearer the sun
    let near_z = box_hi.z.max(hi.z) + 1.0;
    let depth = near_z - lo.z + 1.0;
    let view = Mat4::from_translation(Vec3::new(-cx, -cy, -near_z)) * v0;
    let ortho = Mat4::from_cols(
        glam::Vec4::new(1.0 / half, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 1.0 / half, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, -1.0 / depth, 0.0),
        glam::Vec4::new(0.0, 0.0, 0.0, 1.0),
    );
    Some((ortho * view, depth))
}

/// The 8 corners of the view frustum between the view depths `near` and `far`: rays through the screen corners of
/// `inv_vp` from `cam`, `fwd` the view's forward axis (bit 0: right, bit 1: top, bit 2: far).
fn frustum_corners(inv_vp: Mat4, fwd: Vec3, cam: Vec3, near: f32, far: f32) -> [Vec3; 8] {
    let mut corners = [Vec3::ZERO; 8];
    for (i, c) in corners.iter_mut().enumerate() {
        let ndc = glam::Vec2::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 });
        let (a, b) = (inv_vp * ndc.extend(0.0).extend(1.0), inv_vp * ndc.extend(1.0).extend(1.0));
        let dir = (b.truncate() / b.w - a.truncate() / a.w).normalize();
        let z = if i & 4 == 0 { near } else { far };
        *c = cam + dir * (z / dir.dot(fwd).max(0.05));
    }
    corners
}

/// REMASTER world sun shadows (#444 phase 6): one cascade, the sun's orthographic view of a sphere round the frustum slice
/// `corners` and of the casters up to `world` (min, max). The sphere's radius depends only on the slice's shape (it keeps
/// its size as the camera turns), its centre snaps to whole texels in light space, so the edges do not crawl. Returns the
/// world -> light clip matrix, the depth range (m) and the texel (m); `None` with the sun under `CASCADE_SUN_START`.
fn cascade_fit(corners: &[Vec3; 8], world: (Vec3, Vec3), sun: Vec3) -> Option<(Mat4, f32, f32)> {
    let sun = sun.normalize();
    if sun.y < CASCADE_SUN_START.to_radians().sin() {
        return None;
    }
    let centre = corners.iter().copied().sum::<Vec3>() / 8.0;
    let r = corners.iter().map(|c| c.distance(centre)).fold(0.0f32, f32::max);
    // half-metre steps, so float noise in the corners cannot change the window's size
    let r = (r * 2.0).ceil() * 0.5 + 0.5;
    let up = if sun.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
    let v0 = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    let texel = 2.0 * r / CASCADE_SIZE as f32;
    let c = v0.transform_point3(centre);
    let (cx, cy) = ((c.x / texel).round() * texel, (c.y / texel).round() * texel);
    let (w_lo, w_hi) = world;
    let box_hi = (0..8).map(|i| v0.transform_point3(Vec3::new(if i & 1 == 0 { w_lo.x } else { w_hi.x }, if i & 2 == 0 { w_lo.y } else { w_hi.y }, if i & 4 == 0 { w_lo.z } else { w_hi.z })).z).fold(f32::MIN, f32::max);
    // view space looks down -z: a larger z is nearer the sun; from the casters nearest the sun to the sphere's far side,
    // in whole metres (the depth's scale stays put while the camera moves)
    let near_z = (box_hi.max(c.z + r) + 1.0).ceil();
    let depth = (near_z - (c.z - r) + 1.0).ceil();
    let view = Mat4::from_translation(Vec3::new(-cx, -cy, -near_z)) * v0;
    let ortho = Mat4::from_cols(
        glam::Vec4::new(1.0 / r, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 1.0 / r, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, -1.0 / depth, 0.0),
        glam::Vec4::new(0.0, 0.0, 0.0, 1.0),
    );
    Some((ortho * view, depth, texel))
}

/// REMASTER world sun shadows: the view depths where the cascades end (`CASCADE_NEAR`, `CASCADE_MID`, `CASCADE_FAR`, kept
/// rising and within the view's `far`).
fn cascade_ends(far: f32) -> [f32; CASCADES] {
    let end = CASCADE_FAR.get().min(far).max(2.0);
    let mid = CASCADE_MID.get().clamp(1.0, end - 0.5);
    [CASCADE_NEAR.get().clamp(0.5, mid - 0.25), mid, end]
}

/// REMASTER world sun shadows: how strongly the cascades darken at this sun (0 under `CASCADE_SUN_START`, 1 from
/// `CASCADE_SUN_FULL` up), so the shadows fade with a setting sun instead of popping.
fn cascade_sun_fade(sun: Vec3) -> f32 {
    let el = sun.normalize().y.clamp(-1.0, 1.0).asin().to_degrees();
    let (a, b) = (CASCADE_SUN_START, CASCADE_SUN_FULL.get().max(CASCADE_SUN_START + 0.1));
    let t = ((el - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The sun's orthographic view of the cars near the camera: world -> light clip space, the
/// depth range in metres. `None` without cars in range. The window is snapped to whole texels
/// in light space so the edges do not shimmer as the cars move.
fn shadow_matrix(cars: &[(usize, Mat4)], cam: Vec3, sun: Vec3) -> Option<(Mat4, f32)> {
    let pts: Vec<Vec3> = cars
        .iter()
        .filter(|(mesh, _)| mesh % CAR_MESHES == 0)
        .map(|(_, m)| m.w_axis.truncate())
        .filter(|p| p.distance(cam) < SHADOW_RANGE.get())
        .collect();
    if pts.is_empty() || sun.y < 0.05 {
        return None;
    }
    let (lo, hi) = pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let centre = (lo + hi) * 0.5;
    let r = ((hi - lo).length() * 0.5 + SHADOW_MARGIN.get()).max(SHADOW_MIN_RADIUS.get());
    let sun = sun.normalize();
    let up = if sun.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
    let v0 = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    let texel = 2.0 * r / SHADOW_SIZE as f32;
    let c = v0.transform_point3(centre);
    let depth = 2.0 * r + 16.0;
    // light space: x, y snapped to the texel grid, z = 0 at the light's near plane
    let offset = Vec3::new((c.x / texel).round() * texel, (c.y / texel).round() * texel, c.z + r + 8.0);
    let view = Mat4::from_translation(-offset) * v0;
    let ortho = Mat4::from_cols(
        glam::Vec4::new(1.0 / r, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 1.0 / r, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, -1.0 / depth, 0.0),
        glam::Vec4::new(0.0, 0.0, 0.0, 1.0),
    );
    Some((ortho * view, depth))
}

impl Gpu {
    /// REMASTER car shadows: the map, built on first use.
    fn shadow_map(&self) -> &ShadowMap {
        self.shadow.get_or_init(|| {
            let d = &self.device;
            let tex = d.create_texture(&wgpu::TextureDescriptor {
                label: Some("car shadow map"),
                size: wgpu::Extent3d { width: SHADOW_SIZE, height: SHADOW_SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            let uniform = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("car shadow uniform"),
                size: 80,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
            // the lamp atlas as the Remaster layouts see it until a lamp gets a map: 1 texel
            let (dummy, dummy_u) = self.spot_dummy();
            let read = self.shadow_read_group("car shadow map", &uniform, &view, &sampler, &dummy, &dummy_u);
            let write = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("car shadow caster"),
                layout: &self.shadow_layouts.1,
                entries: &[entry(0, uniform.as_entire_binding())],
            });
            let pipe = self.caster_pipe("car shadow caster", wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 });
            ShadowMap { view, uniform, read, write, pipe, sampler }
        })
    }

    /// REMASTER world sun shadows (#444 phase 6): the cascades, built with the first group 2 that reads them.
    fn cascades(&self) -> &Cascades {
        self.cascades.get_or_init(|| {
            let d = &self.device;
            let (tex, view) = self.depth_array("world sun shadow cascades", CASCADE_SIZE, (CASCADES + CAR_CASCADES) as u32);
            let uniform = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("world sun shadow cascades"),
                size: std::mem::size_of::<CascadeU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let casters = (0..CASCADES)
                .map(|n| {
                    let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: n as u32, array_layer_count: Some(1), ..Default::default() });
                    let buf = d.create_buffer(&wgpu::BufferDescriptor { label: Some("cascade caster"), size: 80, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("cascade caster"),
                        layout: &self.shadow_layouts.1,
                        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
                    });
                    (view, buf, bind)
                })
                .collect();
            let car_layers = (CASCADES..CASCADES + CAR_CASCADES)
                .map(|n| tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: n as u32, array_layer_count: Some(1), ..Default::default() }))
                .collect();
            let bias = wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 };
            let pipe = self.alpha_caster_pipe("cascade caster", bias);
            let car_pipe = self.caster_pipe("cascade car caster", bias);
            Cascades { view, uniform, casters, car_layers, pipe, car_pipe }
        })
    }

    /// REMASTER world sun shadows: the world (the Remaster buffer of this view: tree models, no faces under the water), its
    /// fill, the casting cover boxes (#649) and the scene objects into each cascade of this frame's main view, then the cars
    /// into their layers (stage B, `CASCADE_CARS`; `cars` is empty while the sun is traced, #625 phase 6). False without a sun
    /// high enough.
    #[allow(clippy::too_many_arguments)]
    fn draw_cascades(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, v: &View, (cars, generated): (&[(usize, Mat4)], bool), props: Option<(&wgpu::Buffer, u32)>, inv_vp: Mat4, fwd: Vec3, cam: Vec3, far: f32, sun: Vec3) -> bool {
        let fade = cascade_sun_fade(sun);
        if fade <= 0.0 {
            return false;
        }
        // REMASTER cover boxes (#649 phase 2): the casting ones are fill pieces (with the world fill); the depth range holds
        // them too, a box may stand outside the world's own box
        let casters = s.casters.as_ref().filter(|_| v.world_fill());
        // (#725) and the fill itself: a cliff's top may stand above the world's box, where its upper part would be
        // clipped out of the cascades and cast no shadow
        let world_box = box_union(s.world_box, s.fill_bounds.filter(|_| v.world_fill()));
        let world_box = casters.map_or(world_box, |c| (world_box.0.min(c.bounds.0), world_box.1.max(c.bounds.1)));
        let ends = cascade_ends(far);
        let mut u = <CascadeU as bytemuck::Zeroable>::zeroed();
        let mut fits = Vec::with_capacity(CASCADES);
        let mut start = 0.0;
        for (n, &end) in ends.iter().enumerate() {
            let Some((vp, depth, texel)) = cascade_fit(&frustum_corners(inv_vp, fwd, cam, start, end), world_box, sun) else { return false };
            u.vp[n] = vp.to_cols_array();
            u.l[n] = [texel, depth, CASCADE_BIAS.get() * texel / depth, 1.0 / CASCADE_SIZE as f32];
            fits.push(vp);
            start = end;
        }
        u.p = [fade, (ends[CASCADES - 1] - CASCADE_FADE.get()).max(0.0), ends[CASCADES - 1], SUN_SHADOW_SHARE_K.get()];
        u.c = [cam.x, cam.y, cam.z, 0.1];
        let car_layers = if CASCADE_CARS.get() > 0.5 && !cars.is_empty() { CAR_CASCADES } else { 0 };
        let open_min = CASCADE_OPEN_MIN.get().clamp(0.0, 1.0);
        u.q = [CASCADE_CLOUDS.get().clamp(0.0, 1.0), car_layers as f32, open_min, CASCADE_OPEN_FULL.get().max(open_min + 1e-3)];
        // REMASTER unshade (#691)
        u.r = [WORLD_UNSHADE.get().clamp(0.0, 1.0), 0.0, 0.0, 0.0];
        let c = self.cascades();
        self.queue.write_buffer(&c.uniform, 0, bytemuck::bytes_of(&u));
        let (world, range, _) = s.world(v);
        for (n, vp) in fits.iter().enumerate() {
            let (view, buf, bind) = &c.casters[n];
            let mut cu = [0.0f32; 20];
            cu[..16].copy_from_slice(&vp.to_cols_array());
            self.queue.write_buffer(buf, 0, bytemuck::cast_slice(&cu));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world sun shadow cascade"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&c.pipe);
            pass.set_bind_group(1, self.aniso_bind(1), &[]);
            pass.set_bind_group(2, bind, &[]);
            pass.set_bind_group(0, &s.bind, &[]);
            pass.set_vertex_buffer(0, world.slice(..));
            pass.draw(range.clone(), 0..1);
            if let Some((b, n)) = s.fill.as_ref().filter(|_| v.world_fill()) {
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..*n, 0..1);
            }
            // untextured, so the alpha test keeps every texel (the world's group 0: no model matrix)
            if let Some(c) = casters {
                pass.set_vertex_buffer(0, c.buf.slice(..));
                pass.draw(0..c.n, 0..1);
            }
            if let Some((b, n)) = props {
                pass.set_bind_group(0, &s.prop_bind, &[]);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..n, 0..1);
            }
        }
        // the cars alone, at the near layers' matrices (their caster groups hold them)
        for (n, view) in c.car_layers.iter().enumerate().take(car_layers) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("car sun shadow cascade"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&c.car_pipe);
            pass.set_bind_group(1, self.aniso_bind(1), &[]);
            pass.set_bind_group(2, &c.casters[n].2, &[]);
            for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
                let Some((vb, k)) = s.car_lod(mesh, generated, self.is_far(mesh)).filter(|_| !self.faded(mesh)) else { continue };
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*k, 0..1);
            }
        }
        true
    }

    /// REMASTER volumetric fog sun shafts: the map, built on first use.
    fn shaft_map(&self) -> &ShaftMap {
        self.shaft.get_or_init(|| {
            let d = &self.device;
            let tex = d.create_texture(&wgpu::TextureDescriptor {
                label: Some("fog shadow map"),
                size: wgpu::Extent3d { width: SHAFT_SIZE, height: SHAFT_SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            let uniform = d.create_buffer(&wgpu::BufferDescriptor { label: Some("fog shadow uniform"), size: 80, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fog shadow"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let write = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fog shadow caster"),
                layout: &self.shadow_layouts.1,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
            });
            let pipe = self.caster_pipe("fog shadow caster", wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 });
            ShaftMap { view, uniform, write, pipe, sampler }
        })
    }

    /// REMASTER volumetric fog sun shafts: render the world (with its fill), the scene objects and the cars into the fog
    /// shadow map. Returns the map's world -> clip matrix and depth range, or `None` with the sun under the horizon.
    #[allow(clippy::too_many_arguments)]
    fn draw_shaft_map(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, v: &View, cars: &[(usize, Mat4)], props: Option<(&wgpu::Buffer, u32)>, inv_vp: Mat4, fwd: Vec3, cam: Vec3, range: f32, sun: Vec3, generated: bool) -> Option<(Mat4, f32)> {
        // the frustum between the near plane and `range` (view depth): rays through the screen corners
        let corners = frustum_corners(inv_vp, fwd, cam, crate::volfog::NEAR, range);
        // (#725: the fill casts into this map too, so its box joins the depth range, as in `draw_cascades`)
        let (vp, depth) = shaft_matrix(&corners, box_union(s.world_box, s.fill_bounds.filter(|_| v.world_fill())), sun)?;
        let m = self.shaft_map();
        let mut u = [0.0f32; 20];
        u[..16].copy_from_slice(&vp.to_cols_array());
        u[16..].copy_from_slice(&[depth, 1.0 / SHAFT_SIZE as f32, 0.0, 0.0]);
        self.queue.write_buffer(&m.uniform, 0, bytemuck::cast_slice(&u));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fog shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &m.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&m.pipe);
        pass.set_bind_group(1, self.aniso_bind(1), &[]);
        pass.set_bind_group(2, &m.write, &[]);
        // the world whole (the water's ground too, the tree cards), then the fill pieces; REMASTER hide boxes (#689): with
        // the world fill, without the hidden objects (the cut world's `off` range: the same triangles, cards first)
        pass.set_bind_group(0, &s.bind, &[]);
        match s.tris_cut.as_ref().filter(|_| v.world_fill()) {
            Some(w) => {
                pass.set_vertex_buffer(0, w.0.slice(..));
                pass.draw(w.1.clone(), 0..1);
            }
            None => {
                pass.set_vertex_buffer(0, s.tris.slice(..));
                pass.draw(0..s.n_tris, 0..1);
            }
        }
        if let Some((b, n)) = s.fill.as_ref().filter(|_| v.world_fill()) {
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..*n, 0..1);
        }
        if let Some((b, n)) = props {
            pass.set_bind_group(0, &s.prop_bind, &[]);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..n, 0..1);
        }
        for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
            let Some((vb, n)) = s.car_lod(mesh, generated, self.is_far(mesh)).filter(|_| !self.faded(mesh)) else { continue };
            pass.set_bind_group(0, &s.car_binds[slot], &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..*n, 0..1);
        }
        Some((vp, depth))
    }

    /// The caster pipeline of the sun's map and the lamp atlas (`vs_shadow`, depth only).
    fn caster_pipe(&self, label: &str, bias: wgpu::DepthBiasState) -> wgpu::RenderPipeline {
        let vbuf = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Float32x3, 5 => Float32],
        };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&self.src.shadow_layout),
            vertex: wgpu::VertexState { module: &self.src.shader, entry_point: Some("vs_shadow"), compilation_options: Default::default(), buffers: &[Some(vbuf)] },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias,
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        })
    }

    /// The alpha-tested caster pipeline of the cascades (`vs_shadow_uv` / `fs_shadow_alpha`, depth only): a colour-keyed
    /// texel casts nothing.
    fn alpha_caster_pipe(&self, label: &str, bias: wgpu::DepthBiasState) -> wgpu::RenderPipeline {
        let vbuf = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Float32x3, 5 => Float32],
        };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&self.src.shadow_layout),
            vertex: wgpu::VertexState { module: &self.src.shader, entry_point: Some("vs_shadow_uv"), compilation_options: Default::default(), buffers: &[Some(vbuf)] },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias,
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &self.src.shader, entry_point: Some("fs_shadow_alpha"), compilation_options: Default::default(), targets: &[] }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Group 2 of the Remaster pipelines: the sun's map and uniform, the lamp atlas and its uniform, the cascades.
    fn shadow_read_group(&self, label: &str, uniform: &wgpu::Buffer, view: &wgpu::TextureView, sampler: &wgpu::Sampler, atlas: &wgpu::TextureView, spot_u: &wgpu::Buffer) -> wgpu::BindGroup {
        let cascades = self.cascades();
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.shadow_layouts.0,
            entries: &[
                entry(0, uniform.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(view)),
                entry(2, wgpu::BindingResource::Sampler(sampler)),
                entry(3, wgpu::BindingResource::TextureView(atlas)),
                entry(4, spot_u.as_entire_binding()),
                entry(5, wgpu::BindingResource::TextureView(&cascades.view)),
                entry(6, cascades.uniform.as_entire_binding()),
            ],
        })
    }

    /// A depth array texture of `layers` layers of `size`², and its array view.
    fn depth_array(&self, label: &str, size: u32, layers: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        (tex, view)
    }

    /// The 1-texel atlas and zeroed uniform that stand in until lamps get shadow maps.
    fn spot_dummy(&self) -> (wgpu::TextureView, wgpu::Buffer) {
        let (_, view) = self.depth_array("lamp shadow dummy", 1, 1);
        (view, self.spot_uniform())
    }

    fn spot_uniform(&self) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lamp shadow uniform"),
            size: std::mem::size_of::<SpotU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// REMASTER lamp shadows: the atlas, built on first use.
    fn spot_shadows(&self, size: usize) -> &SpotShadows {
        self.spot[size].get_or_init(|| {
            let d = &self.device;
            let (tex, atlas) = self.depth_array("lamp shadow atlas", SPOT_SIZES[size], SPOT_LAYERS as u32);
            let uniform = self.spot_uniform();
            let sun = self.shadow_map();
            let read = self.shadow_read_group("lamp shadows", &sun.uniform, &sun.view, &sun.sampler, &atlas, &uniform);
            let casters = (0..SPOT_LAYERS)
                .map(|n| {
                    let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: n as u32, array_layer_count: Some(1), ..Default::default() });
                    let buf = d.create_buffer(&wgpu::BufferDescriptor { label: Some("lamp shadow caster"), size: 80, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("lamp shadow caster"),
                        layout: &self.shadow_layouts.1,
                        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
                    });
                    (view, buf, bind)
                })
                .collect();
            // perspective depth is steep near the lamp: the bias is applied in metres by the receiver
            let pipe = self.caster_pipe("lamp shadow caster", wgpu::DepthBiasState { constant: 1, slope_scale: 1.5, clamp: 0.0 });
            SpotShadows { uniform, read, casters, pipe }
        })
    }

    /// Group 2 for the Remaster pass: the lamp atlas when this frame has valid maps.
    fn shadow_read(&self) -> &wgpu::BindGroup {
        match self.spot[self.spot_size.get()].get() {
            Some(s) if self.spot_ready.get() => &s.read,
            _ => &self.shadow_map().read,
        }
    }

    /// The headlight sources of this frame's cars and of the hidden ones (the player's car in the
    /// in-car views).
    fn head_sources(&self, s: &GpuScene, f: &Frame, generated: bool) -> Vec<HeadSrc> {
        f.cars.iter().take(MAX_CARS).chain(f.light_cars).filter_map(|(mesh, m)| headlight_source(s, *mesh, m, generated)).collect()
    }

    /// REMASTER light shadows: pick this frame's lamps (see `spot_select`) and cars (`head_select`)
    /// and fade the layers.
    fn spot_update(&self, s: &GpuScene, f: &Frame, cam: Vec3, v: &View) {
        let (generated, t, mode, fill) = (v.generated_cars(), &v.remaster.lamp_lights, v.remaster.light_shadows, v.world_fill());
        let bodies: Vec<(usize, Vec3)> = f.cars.iter().take(MAX_CARS).filter(|(m, _)| m.is_multiple_of(CAR_MESHES)).map(|(m, x)| (m / CAR_MESHES, x.w_axis.truncate())).collect();
        let centres: Vec<Vec3> = bodies.iter().map(|b| b.1).collect();
        let on = s.night.amount > 0.0 && mode != LightShadows::Off;
        let mut a = self.spot_alloc.borrow_mut();
        let mut h = self.head_alloc.borrow_mut();
        let wanted = if on && mode == LightShadows::All { spot_select(s.lamps(fill), s.lamp_off(fill), &a, &centres, cam, t) } else { Vec::new() };
        let heads = if on { head_select(&self.head_sources(s, f, generated), &bodies, &h, cam, t) } else { Vec::new() };
        // a pinned clock (headless shots and cine renders) steps the fades by sim time, so a render repeats exactly
        let dt = match self.clock_pin.get() {
            Some(t) => {
                let d = a.pinned.map_or(0.0, |p| (t - p).clamp(0.0, 0.1));
                a.pinned = Some(t);
                d
            }
            None => {
                let now = std::time::Instant::now();
                let d = a.at.map_or(0.0, |p| now.duration_since(p).as_secs_f32().min(0.1));
                a.at = Some(now);
                d
            }
        };
        a.step(&wanted, dt);
        h.step(&heads, dt);
    }

    /// REMASTER light shadows: render the cars into each held layer (the lamps', then the
    /// headlights', which leave out their own car). False without any layer.
    fn draw_spot_shadows(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, f: &Frame, generated: bool, t: &LampLightTune, quality: ShadowQuality) -> bool {
        let (alloc, head) = (self.spot_alloc.borrow(), self.head_alloc.borrow());
        // (atlas layer, fade, view and widest window, (position, range), car slot left out)
        type ShadowJob = (usize, f32, (Mat4, [f32; 4]), Vec4, Option<usize>);
        let mut jobs: Vec<ShadowJob> = Vec::new();
        for (n, slot) in alloc.layers.iter().enumerate() {
            let Some(l) = slot else { continue };
            // a lamp post the World Editor took away since the layer was given (#673)
            let Some(lamp) = s.lamps.get(l.key) else { continue };
            let range = t.shadow_range(lamp);
            jobs.push((n, l.fade, lamp_shadow_view(lamp.pos, lamp.dir, t.shadow_cone), lamp.pos.extend(range), None));
        }
        let sources = self.head_sources(s, f, generated);
        for (n, slot) in head.layers.iter().enumerate() {
            let Some(l) = slot else { continue };
            let Some(src) = sources.iter().find(|x| x.key == l.key) else { continue };
            jobs.push((LAMP_LAYERS + n, l.fade, head_shadow_view(src, t), src.pos.extend(t.head_reach), Some(src.key)));
        }
        if jobs.is_empty() {
            return false;
        }
        let size = quality.atlas();
        let edge = SPOT_SIZES[size];
        let sp = self.spot_shadows(size);
        let mut u = <SpotU as bytemuck::Zeroable>::zeroed();
        for (n, fade, (view, max), light, skip) in jobs {
            // REMASTER: the window follows the cars that can cast into this light
            let casters: Vec<Vec3> = f
                .cars
                .iter()
                .take(MAX_CARS)
                .filter(|(mesh, m)| mesh.is_multiple_of(CAR_MESHES) && !self.faded(*mesh) && skip != Some(mesh / CAR_MESHES) && m.w_axis.truncate().distance(light.truncate()) <= light.w + 6.0)
                .map(|(_, m)| m.w_axis.truncate())
                .collect();
            let (vp, texel) = fit_shadow(view, max, &casters, light.w, edge, quality.pcf());
            u.vp[n] = vp.to_cols_array();
            u.light[n] = light.into();
            u.p[n] = [fade, t.bias, 1.0 / edge as f32, t.shadow_cone.to_radians().cos()];
            u.q[n] = [texel, quality.pcf() as f32, 0.0, 0.0];
            let (view, buf, bind) = &sp.casters[n];
            let mut c = [0.0f32; 20];
            c[..16].copy_from_slice(&u.vp[n]);
            self.queue.write_buffer(buf, 0, bytemuck::cast_slice(&c));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("light shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&sp.pipe);
            pass.set_bind_group(1, self.aniso_bind(1), &[]);
            pass.set_bind_group(2, bind, &[]);
            for (slot, &(mesh, m)) in f.cars.iter().enumerate().take(MAX_CARS) {
                if skip == Some(mesh / CAR_MESHES) || m.w_axis.truncate().distance(light.truncate()) > light.w + 6.0 {
                    continue;
                }
                let Some((vb, n)) = s.car_lod(mesh, generated, self.is_far(mesh)).filter(|_| !self.faded(mesh)) else { continue };
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
        }
        self.queue.write_buffer(&sp.uniform, 0, bytemuck::bytes_of(&u));
        true
    }

    /// REMASTER car shadows: render the cars into the sun's depth map. False without cars in
    /// range or a sun above the horizon.
    /// REMASTER: decide which cars of `cars` take their original model in this view (`far_mask`). The main
    /// view keeps its choice for the next frame (the band); the mirror and the rest use the plain threshold.
    /// Nothing is far in Classic, the wireframe, overlays, holograms, the garage studio and sub-viewports.
    fn far_cars(&self, cars: &[(usize, Mat4)], cam: &Camera, v: &View, f: &Frame, width: f32) {
        let on = v.mode == RenderMode::Remaster && v.generated_cars() && f.wire == WireStyle::Off && !f.overlay && !f.hologram && !f.studio && f.viewport.is_none();
        let (mut mask, mut memory) = (0u64, self.far_memory.get());
        if on {
            let main = !f.mirror;
            let switch = gen_switch_distance(v.remaster.car_lod_distance, cam.zoom, width);
            for &(mesh, m) in cars.iter().take(MAX_CARS).filter(|(mesh, _)| mesh.is_multiple_of(CAR_MESHES)) {
                let bit = 1u64 << (mesh / CAR_MESHES % 64);
                let was = main.then_some(memory & bit != 0);
                let far = gen_far(cam.pos.distance(m.w_axis.truncate()), switch, was);
                if far {
                    mask |= bit;
                }
                if main {
                    memory = (memory & !bit) | (mask & bit);
                }
            }
        }
        self.far_mask.set(mask);
        if on && !f.mirror {
            self.far_memory.set(memory);
        }
    }

    /// REMASTER: car mesh `mesh` draws its original model in the view `far_cars` last decided
    fn is_far(&self, mesh: usize) -> bool {
        mesh < VEL_GHOST_KEY && self.far_mask.get() >> (mesh / CAR_MESHES % 64) & 1 != 0
    }

    /// #718 phase 2: car mesh `mesh` is mostly dithered away in the view being drawn (`Frame::car_fade` over
    /// `FADE_NO_CAST`): it casts no shadow and stays out of the velocity pass and the env cube
    fn faded(&self, mesh: usize) -> bool {
        mesh < VEL_GHOST_KEY && self.fade_mask.get() >> (mesh / CAR_MESHES % 64) & 1 != 0
    }

    fn draw_shadow_map(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, cars: &[(usize, Mat4)], cam: Vec3, (sun, overhead): (Vec3, bool), generated: bool) -> bool {
        let Some((vp, depth)) = shadow_matrix(cars, cam, sun) else { return false };
        let m = self.shadow_map();
        let mut u = [0.0f32; 20];
        u[..16].copy_from_slice(&vp.to_cols_array());
        // w: soft radius in map uv (overhead mode only; `shadow_matrix` sets depth = 2 r + 16)
        let soft = if overhead { OVERHEAD_SOFT.get() / (depth - 16.0) } else { 0.0 };
        u[16..].copy_from_slice(&[depth, 1.0 / SHADOW_SIZE as f32, SHADOW_BIAS.get() / depth, soft]);
        self.queue.write_buffer(&m.uniform, 0, bytemuck::cast_slice(&u));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("car shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &m.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&m.pipe);
        pass.set_bind_group(1, self.aniso_bind(1), &[]);
        pass.set_bind_group(2, &m.write, &[]);
        for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
            let Some((vb, n)) = s.car_lod(mesh, generated, self.is_far(mesh)).filter(|_| !self.faded(mesh)) else { continue };
            pass.set_bind_group(0, &s.car_binds[slot], &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..*n, 0..1);
        }
        true
    }

    /// Upload a scene at once (garage, menu drive, motorview, headless shots).
    pub fn load(&mut self, s: &Scene) {
        self.load_prepared(s, SceneUpload::new(s));
    }

    /// `load` with the CPU half already built (on the race loading worker, #335).
    pub fn load_prepared(&mut self, s: &Scene, up: SceneUpload) {
        let mut l = self.begin_load(s, up);
        while !self.load_step(&mut l, s, None) {}
    }

    /// #335 start uploading `s` (with its `SceneUpload`): the textures are created here, their
    /// layers and the vertex buffers are written by `load_step`. The current scene stays drawn
    /// until the last step swaps the new one in; dropping the `SceneLoad` cancels.
    pub fn begin_load(&self, s: &Scene, up: SceneUpload) -> SceneLoad {
        let d = &self.device;
        let up = if up.fits(s) {
            up
        } else {
            log::debug!(target: "render", "scene upload: half built for another scene, rebuilt");
            SceneUpload::new(s)
        };
        // layers past the device limit are dropped (they sample a clamped layer)
        let layers = (s.layers.len() as u32).min(d.limits().max_texture_array_layers);
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("textures"),
            size: wgpu::Extent3d { width: TEX, height: TEX, depth_or_array_layers: layers },
            mip_level_count: TEX.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // REMASTER texture pack (#211): the pack's layers as one array with a mip chain (a 1x1 dummy without a pack)
        let pack_layers = (s.pack.layers.len() as u32).min(d.limits().max_texture_array_layers).max(1);
        let pack_size = if s.pack.layers.is_empty() { 1 } else { s.pack.size };
        let pack_tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("texture pack"),
            size: wgpu::Extent3d { width: pack_size, height: pack_size, depth_or_array_layers: pack_layers },
            mip_level_count: pack_size.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // REMASTER #669 the night glow maps as an array of their own, smaller than the pack's (a 1x1 dummy without any)
        let glow_layers = (s.pack.glow.len() as u32).min(d.limits().max_texture_array_layers).max(1);
        let glow_size = if s.pack.glow.is_empty() { 1 } else { s.pack.glow_size };
        let glow_tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("night glow"),
            size: wgpu::Extent3d { width: glow_size, height: glow_size, depth_or_array_layers: glow_layers },
            mip_level_count: glow_size.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // REMASTER sky dome (09-remaster 9.32)
        let hmips = s.hdri.as_ref().map_or(1, |h| h.mip_levels);
        let hdri = hdri_texture(d, s.hdri.as_ref());
        let mut jobs: Vec<UploadStep> = (0..layers).map(UploadStep::Layer).collect();
        jobs.extend((0..pack_layers).map(UploadStep::PackLayer));
        jobs.extend((0..glow_layers).map(UploadStep::GlowLayer));
        jobs.push(UploadStep::Sky);
        jobs.extend((0..hmips).map(UploadStep::Hdri));
        let mut buf = |k: VSrc, keep: bool| {
            if keep {
                jobs.push(UploadStep::Buf(k));
            }
        };
        buf(VSrc::Tris, true);
        buf(VSrc::Fill, !s.fill.is_empty());
        buf(VSrc::Water, !s.water.is_empty());
        buf(VSrc::WetRoad, !s.wet_road.is_empty());
        buf(VSrc::Dry, up.dry.is_some());
        buf(VSrc::WetTrees, up.wet_trees.is_some());
        buf(VSrc::Cut, up.cut.is_some());
        buf(VSrc::DryCut, up.dry_cut.is_some());
        buf(VSrc::Grass, !s.grass.is_empty());
        buf(VSrc::GrassCut, s.grass_cut.as_ref().is_some_and(|c| !c.verts.is_empty()));
        buf(VSrc::Lines, true);
        for i in 0..s.cars.len() {
            buf(VSrc::Car(i), true);
            buf(VSrc::Holo(i), true);
        }
        for (i, c) in s.remaster_cars.iter().enumerate() {
            buf(VSrc::RemasterCar(i), !c.is_empty());
            buf(VSrc::HoloGen(i), up.holo_gen.get(i).is_some_and(|h| h.is_some()));
        }
        for (i, d) in s.wheel_discs.iter().enumerate() {
            buf(VSrc::WheelDisc(i), !d.is_empty());
        }
        for (i, l) in s.car_lods.iter().enumerate() {
            for (k, m) in l.iter().enumerate() {
                buf(VSrc::Lod(i, k), !m.is_empty());
            }
        }
        jobs.push(UploadStep::Finish);
        SceneLoad { up, tex, layers, pack_tex, pack_layers, pack_size, glow_tex, glow_layers, glow_size, sky: None, hdri, bufs: std::collections::HashMap::new(), partial: None, jobs, next: 0 }
    }

    /// #335 write the next steps of `l` (`s` = the scene `begin_load` was given) for about
    /// `budget` (at least one step; None: all of them). True once the scene is swapped in.
    pub fn load_step(&mut self, l: &mut SceneLoad, s: &Scene, budget: Option<std::time::Duration>) -> bool {
        let t0 = std::time::Instant::now();
        while let Some(&job) = l.jobs.get(l.next) {
            l.next += 1;
            match job {
                UploadStep::Layer(i) => {
                    let base = &s.layers[i as usize];
                    for (lvl, data) in std::iter::once(base).chain(&l.up.mips[i as usize]).enumerate() {
                        let size = (TEX >> lvl).max(1);
                        self.write_layer(&l.tex, lvl as u32, i, size, data);
                    }
                }
                UploadStep::PackLayer(i) => {
                    let dummy = vec![128u8, 128, 255, 255];
                    let base = s.pack.layers.get(i as usize).unwrap_or(&dummy);
                    for (lvl, data) in std::iter::once(base).chain(l.up.pack_mips.get(i as usize).into_iter().flatten()).enumerate() {
                        let edge = (l.pack_size >> lvl).max(1);
                        self.write_layer(&l.pack_tex, lvl as u32, i, edge, data);
                    }
                }
                UploadStep::GlowLayer(i) => {
                    let dummy = vec![0u8, 0, 0, 255];
                    let base = s.pack.glow.get(i as usize).unwrap_or(&dummy);
                    for (lvl, data) in std::iter::once(base).chain(l.up.glow_mips.get(i as usize).into_iter().flatten()).enumerate() {
                        let edge = (l.glow_size >> lvl).max(1);
                        self.write_layer(&l.glow_tex, lvl as u32, i, edge, data);
                    }
                }
                UploadStep::Sky => {
                    let (sw, sh, spix) = match &s.sky_image {
                        Some(i) => (i.width, i.height, i.rgba.as_slice()),
                        None => (1, 1, &[0u8, 0, 0, 255][..]),
                    };
                    l.sky = Some(self.device.create_texture_with_data(
                        &self.queue,
                        &wgpu::TextureDescriptor {
                            label: Some("sky"),
                            size: wgpu::Extent3d { width: sw, height: sh, depth_or_array_layers: 1 },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        },
                        wgpu::util::TextureDataOrder::LayerMajor,
                        spix,
                    ));
                }
                UploadStep::Hdri(lvl) => write_hdri_mip(&self.queue, &l.hdri, s.hdri.as_ref(), lvl),
                UploadStep::Buf(k) if std::mem::size_of_val(k.verts(s, &l.up)) > UPLOAD_CHUNK => {
                    // a big buffer (the generated cars and their hologram edges): a slice a step
                    let bytes: &[u8] = bytemuck::cast_slice(k.verts(s, &l.up));
                    let (b, at) = l.partial.take().unwrap_or_else(|| {
                        let usage = mesh_usage(self.rt.is_some()) | wgpu::BufferUsages::COPY_DST | if matches!(k, VSrc::Grass | VSrc::GrassCut) { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::empty() };
                        (self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(k.label()), size: bytes.len() as u64, usage, mapped_at_creation: false }), 0)
                    });
                    let end = (at + UPLOAD_CHUNK).min(bytes.len());
                    self.queue.write_buffer(&b, at as u64, &bytes[at..end]);
                    if end < bytes.len() {
                        l.partial = Some((b, end));
                        l.next -= 1;
                    } else {
                        l.bufs.insert(k, (b, (bytes.len() / std::mem::size_of::<Vertex>()) as u32));
                    }
                }
                UploadStep::Buf(k) => {
                    let v = k.verts(s, &l.up);
                    let b = if matches!(k, VSrc::Grass | VSrc::GrassCut) {
                        grass_buffer(&self.device, v)
                    } else {
                        let dummy = [Vertex { pos: [0.0; 3], uv: [0.0; 2], color: [0.0; 4], layer: -1.0, normal: [0.0; 3], env: 0.0 }];
                        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some(k.label()),
                            contents: bytemuck::cast_slice(if v.is_empty() { &dummy[..] } else { v }),
                            usage: mesh_usage(self.rt.is_some()),
                        })
                    };
                    l.bufs.insert(k, (b, v.len() as u32));
                }
                UploadStep::Finish => {
                    self.finish_load(l, s);
                    return true;
                }
            }
            if budget.is_some_and(|b| t0.elapsed() >= b) {
                return false;
            }
        }
        true
    }

/// One layer and level of a square RGBA8 texture array.
    fn write_layer(&self, tex: &wgpu::Texture, lvl: u32, layer: u32, edge: u32, data: &[u8]) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: lvl, origin: wgpu::Origin3d { x: 0, y: 0, z: layer }, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(edge * 4), rows_per_image: Some(edge) },
            wgpu::Extent3d { width: edge, height: edge, depth_or_array_layers: 1 },
        );
    }

    /// The last step of a `SceneLoad`: the bind groups and the `GpuScene`, swapped in for the old
    /// one, and the per-scene state of the old scene dropped.
    fn finish_load(&mut self, l: &mut SceneLoad, s: &Scene) {
        self.local_src = None;
        self.local_bake = None;
        self.local_sun = None;
        self.day_exposure = None;
        self.history = RefCell::new(None);
        self.prev_view = RefCell::new(None);
        self.sky_scroll.borrow_mut().clear();
        if let Some(vf) = self.volfog.get() {
            vf.reset();
        }
        if let Some(c) = self.cumulus.get() {
            c.cut();
        }
        // REMASTER light shadows: the held layers name the old track's lamps and cars
        self.spot_alloc = RefCell::new(SpotAlloc::default());
        self.head_alloc = RefCell::new(SpotAlloc::with_layers(HEAD_LAYERS));
        let array = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let sky_view = l.sky.take().expect("the sky step runs before the last").create_view(&Default::default());
        let views = [array(&l.tex), sky_view, l.hdri.create_view(&Default::default()), array(&l.pack_tex), array(&l.glow_tex)];
        let pack_map = self.pack_map(&s.pack, l.pack_layers, l.glow_layers, &s.layer_clamp);
        let local = self.local_textures(None);
        let GlobalBinds { bind, car_binds, prop_bind, probe_bind, probe_car_binds, probe_prop_bind } = self.global_binds(&views, &pack_map, &local);
        let (grass_bind, grass_trail) = self.grass_bind(s.grass_edge.as_ref());
        let mut take = |k: VSrc| l.bufs.remove(&k);
        let (tris, n_tris) = take(VSrc::Tris).expect("the world buffer is always uploaded");
        let (lines, n_lines) = take(VSrc::Lines).expect("the line buffer is always uploaded");
        let pools = s.split.as_ref().filter(|_| !s.world_shares.is_empty() && s.world_shares.len() == s.tris.len()).map_or((Vec::new(), 0), |sp| (sp.pools(), sp.pool_form()));
        let (glass_cut, glass_see_cut) = glass_cuts(&self.device, s, &s.glass_params);
        // REMASTER ray tracing (#625): the old scene's pool and acceleration structures go
        if let Some(rt) = &self.rt {
            rt.drop_scene();
        }
        self.scene = Some(GpuScene {
            tris,
            n_tris,
            world_box: l.up.world_box,
            fill: take(VSrc::Fill),
            fill_bounds: bounds_of(&s.fill),
            fill_split: fill_split_buffer(&self.device, &s.fill_shares, &s.fill),
            clouds: s.clouds.clone(),
            covers: s.covers.clone(),
            casters: caster_buffer(&self.device, &s.covers),
            water: take(VSrc::Water),
            wet_road: take(VSrc::WetRoad),
            wet_cut: wet_buffer(&self.device, s.wet_cut().as_deref()),
            wet_lap: s.wet_lap,
            tris_dry: take(VSrc::Dry).zip(l.up.dry.as_ref()).map(|((b, _), w)| (b, w.off.clone(), w.on.clone(), split_buffer(&self.device, s, Some(&w.src), (&s.water_bed, &s.water_bed_lift)))),
            tris_trees: take(VSrc::WetTrees).zip(l.up.wet_trees.as_ref()).map(|((b, _), w)| (b, w.off.clone(), w.on.clone(), split_buffer(&self.device, s, Some(&w.src), (&[], &[])))),
            tris_cut: take(VSrc::Cut).zip(l.up.cut.as_ref()).map(|((b, _), w)| (b, w.off.clone(), w.on.clone(), world_split(&self.device, s, w, (&[], &[])))),
            tris_dry_cut: take(VSrc::DryCut).zip(l.up.dry_cut.as_ref()).map(|((b, _), w)| (b, w.off.clone(), w.on.clone(), world_split(&self.device, s, w, (&s.water_bed, &s.water_bed_lift)))),
            water_src: if s.hide_boxes.is_empty() { Default::default() } else { (s.water_hide.clone(), s.water_bed.clone(), s.water_bed_lift.clone()) },
            tris_split: split_buffer(&self.device, s, None, (&[], &[])),
            split_mean: split_mean(&s.world_shares),
            tint_bal: tint_balance(&s.tris, &s.world_shares),
            hide: hide_lights(&s.hide_boxes, &s.world_halos, &s.lamps, &pools.0, &s.point_lights.lights),
            pools,
            water_params: s.water_params.clone(),
            glass_params: s.glass_params.clone(),
            glass_layer: s.glass_layer,
            glass_tris: glass_buffer(&self.device, &s.tris, "glass"),
            glass_fill: glass_buffer(&self.device, &s.fill, "fill glass"),
            glass_see: glass_see_world(&self.device, s, &s.glass_params),
            glass_see_fill: glass_see_fill(&self.device, &s.fill, &s.fill_shares, &s.glass_params),
            glass_cut,
            glass_see_cut,
            grass: take(VSrc::Grass),
            grass_split: (!s.grass.is_empty()).then(|| grass_split_buffer(&self.device, &s.grass_shares, s.grass.len())),
            grass_params: s.grass_params.clone(),
            grass_bind,
            grass_edge: s.grass_edge.as_ref().map(|e| (e.transform(), e.cap)),
            grass_trail,
            trail: RefCell::new(TrailState::default()),
            blade_bind: RefCell::new(None),
            grass_cut: s.grass_cut.as_ref().map(|c| GrassCut::new(&self.device, c, take(VSrc::GrassCut))),
            lines,
            n_lines,
            bind,
            cars: (0..s.cars.len()).filter_map(|i| take(VSrc::Car(i))).collect(),
            // small (a few thousand triangles per wheel), so uploaded with the scene: F9 then
            // switches without a stall
            remaster_cars: (0..s.remaster_cars.len()).map(|i| take(VSrc::RemasterCar(i))).collect(),
            wheel_discs: (0..s.wheel_discs.len()).map(|i| take(VSrc::WheelDisc(i))).collect(),
            remaster_drop: s.remaster_drop.clone(),
            car_lods: (0..s.car_lods.len()).map(|i| [take(VSrc::Lod(i, 0)), take(VSrc::Lod(i, 1)), take(VSrc::Lod(i, 2))]).collect(),
            car_binds,
            prop_bind,
            probe_bind,
            probe_car_binds,
            probe_prop_bind,
            views,
            pack_map,
            local,
            props: s.props.clone(),
            look: s.look,
            point_lights: s.point_lights.clone(),
            world_halos: s.world_halos.clone(),
            lamps: s.lamps.iter().chain(&s.fill_lamps.lights).copied().collect(),
            fill_from: s.lamps.len(),
            lamp_halos: s.fill_lamps.halos.clone(),
            beacons: s.beacons.clone(),
            car_halos: s.car_halos.clone(),
            remaster_car_halos: s.remaster_car_halos.clone(),
            prop_halos: s.prop_halos.clone(),
            prop_lamps: s.prop_lamps.clone(),
            prop_extra: s.prop_extra.clone(),
            prop_swap: s.prop_swap.clone(),
            fx: s.fx.clone(),
            sky_size: s.sky_image.as_ref().map_or((0, 0), |i| (i.width, i.height)),
            dome: s.hdri.as_ref().map(|h| h.dome()),
            hdri_tex: l.hdri.clone(),
            hdri_path: s.hdri.as_ref().map(|h| h.path.clone()),
            dome_bound: SkySource::Hdri,
            sky_dyn: None,
            sky_cloud: None,
            sky_moon: None,
            sky_star: None,
            sky_gain: None,
            day_gain: None,
            day_ref: None,
            night: Night::own(s.look.darkness),
            tron: s.tron,
            view_distance: s.view_distance,
            wire: None,
            wire_cut: None,
            car_wires: Vec::new(),
            car_wires_gen: Vec::new(),
            holo_wires_gen: (0..s.remaster_cars.len()).map(|i| take(VSrc::HoloGen(i))).collect(),
            holo_wires: (0..s.cars.len()).filter_map(|i| take(VSrc::Holo(i))).collect(),
            holo_done: l.up.holo_cars.clone().unwrap_or_else(|| vec![true; s.cars.len() / CAR_MESHES]),
            holo_road: None,
            car_swap: None,
            car_colours: s.car_colours.clone(),
            car_hubs: s.wheel_hubs.iter().map(|&(h, r)| ([(h.iter().map(|p| p.x.abs()).sum::<f32>()) / 4.0, 0.5 * (h[0].z + h[1].z), 0.5 * (h[2].z + h[3].z), h.iter().map(|p| p.y).sum::<f32>() / 4.0], r)).collect(),
            wheel_blur: s.wheel_blur.clone(),
            object_scale: s.object_scale,
        });
        // REMASTER cliff material (#725): its maps, when this track's fill has a cliff and they are not in yet
        self.ensure_fill_material(&s.fill);
    }

    /// The group 0 bind groups of the scene: the globals of the world, the cars and the props,
    /// with the env cube and (for drawing into the env probe) without it.
    fn global_binds(&self, views: &[wgpu::TextureView; 5], pack_map: &wgpu::Buffer, local: &LocalLightGpu) -> GlobalBinds {
        let group_env = |u: &wgpu::Buffer, env: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[0]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[1]) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(env) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&views[2]) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&local.index) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&local.atlas) },
                    wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&local.sun) },
                    wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&views[3]) },
                    wgpu::BindGroupEntry { binding: 10, resource: pack_map.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 11, resource: self.prop_lights.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 12, resource: self.prop_of.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::Sampler(&self.sampler_clamp) },
                    wgpu::BindGroupEntry { binding: 14, resource: wgpu::BindingResource::TextureView(&self.cloud_shade) },
                    wgpu::BindGroupEntry { binding: 15, resource: wgpu::BindingResource::TextureView(&views[4]) },
                ],
            })
        };
        let group = |u: &wgpu::Buffer| group_env(u, &self.probe.cube);
        let probe_group = |u: &wgpu::Buffer| group_env(u, &self.probe.dummy);
        GlobalBinds {
            bind: group(&self.uniforms),
            car_binds: self.car_uniforms.iter().map(group).collect(),
            prop_bind: group(&self.prop_uniform),
            probe_bind: probe_group(&self.uniforms),
            probe_car_binds: self.car_uniforms.iter().map(probe_group).collect(),
            probe_prop_bind: probe_group(&self.prop_uniform),
        }
    }

    /// REMASTER texture pack (#211): the uniform of pack layer ids per base layer, two to a
    /// `vec4<i32>` (-1: the original; `n` = the pack array's layers). Normal layers keep their
    /// plain box mips (`SceneUpload`): the averaged vectors get shorter, which flattens the bumps
    /// with distance (`map_normal` normalises the result).
    /// After the ids, the World mapping scales (#521): per base layer (u, v), two layers to a `vec4<f32>`
    /// (shader.wgsl `PackMap.world`; 0 = the layer's own UVs).
    /// Then (#528, both modes) one bit per base layer, set when it is sampled clamp-to-edge (`PackMap.clamp`,
    /// `Scene::layer_clamp`).
    /// Last (#663), the night glow layer of each base layer, four to a `vec4<i32>` (`PackMap.emit`, -1 = none), a layer of the
    /// glow array (#669, `glow_n` layers).
    fn pack_map(&self, pack: &crate::texpack::Pack, n: u32, glow_n: u32, clamp: &[bool]) -> wgpu::Buffer {
        let mut ids = vec![-1i32; crate::scene::MAX_LAYERS * 2];
        let mut emit = vec![-1i32; crate::scene::MAX_LAYERS];
        for (k, m) in pack.map.iter().enumerate().take(crate::scene::MAX_LAYERS) {
            let ok = |v: i32| if (v as u32) < n { v } else { -1 };
            ids[2 * k] = ok(m[0]);
            ids[2 * k + 1] = ok(m[1]);
            emit[k] = if (m[2] as u32) < glow_n { m[2] } else { -1 };
        }
        let mut world = vec![0f32; crate::scene::MAX_LAYERS * 2];
        for (k, w) in pack.world.iter().enumerate().take(crate::scene::MAX_LAYERS) {
            world[2 * k..2 * k + 2].copy_from_slice(w);
        }
        let mut bits = vec![0u32; crate::scene::MAX_LAYERS / 32];
        for (k, _) in clamp.iter().enumerate().take(crate::scene::MAX_LAYERS).filter(|(_, &c)| c) {
            bits[k / 32] |= 1 << (k % 32);
        }
        let mut bytes = bytemuck::cast_slice::<i32, u8>(&ids).to_vec();
        bytes.extend_from_slice(bytemuck::cast_slice(&world));
        bytes.extend_from_slice(bytemuck::cast_slice(&bits));
        bytes.extend_from_slice(bytemuck::cast_slice(&emit));
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("texture pack ids"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM })
    }

    /// REMASTER local light (#83): the volume's textures, or 1x1x1 dummies (`p` None).
    fn local_textures(&self, p: Option<&crate::probes::Packed>) -> LocalLightGpu {
        let tex3 = |label, size: [u32; 3], format, data: &[u8]| {
            let t = self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                data,
            );
            t.create_view(&Default::default())
        };
        match p {
            Some(p) => LocalLightGpu {
                index: tex3("local light index", p.index_size, wgpu::TextureFormat::R32Uint, bytemuck::cast_slice(&p.index)),
                atlas: tex3("local light atlas", p.atlas_size, wgpu::TextureFormat::Rgba16Float, bytemuck::cast_slice(&p.atlas)),
                sun: tex3("local light sun", [p.atlas_size[0], p.atlas_size[1], p.atlas_size[2] / 4], wgpu::TextureFormat::Rg8Unorm, &p.sun),
                origin: Some(p.origin),
                shown: None,
            },
            None => LocalLightGpu {
                index: tex3("local light index", [1; 3], wgpu::TextureFormat::R32Uint, &[0; 4]),
                atlas: tex3("local light atlas", [1; 3], wgpu::TextureFormat::Rgba16Float, &[0; 8]),
                sun: tex3("local light sun", [1; 3], wgpu::TextureFormat::Rg8Unorm, &[255, 255]),
                origin: None,
                shown: None,
            },
        }
    }

    /// REMASTER local light (#83): what the scene just loaded bakes its probe volume from (call
    /// after `load`, which drops the previous one; None: this scene has none).
    pub fn set_local_source(&mut self, src: Option<std::sync::Arc<crate::probes::BakeSource>>) {
        self.local_src = src;
        self.local_sun = None;
    }

    /// REMASTER local light (#83): bake on the calling thread instead of a worker, and show the
    /// volume at once (headless shots: the whole bake is in the picture).
    pub fn wait_local_light(&mut self, on: bool) {
        self.local_wait = on;
    }

    /// REMASTER local light: the first frame `v` wants it, takes the scene's probe volume from
    /// the disk cache (shown at once) or starts its bake on a worker thread; later frames upload
    /// the bake when it is done (it then fades in). Unbaked, lit objects keep the sky ambient.
    /// The probes' sun term is baked for the view's sun (`sky_look`): when that turns (the HDRI
    /// option, the F11 sky turn), the volume is taken or rebaked again for the new sun and
    /// replaces the shown one without a fade (#192).
    /// A wet Remaster race, and a view with the world's sun shadows, bake the volume with the option off too: only the
    /// shelter test (`Probe::open`, #641) and the shadows' cover gate (#668) use it then, the lighting stays off.
    pub fn update_local_light(&mut self, v: &View) {
        let (Some(g), Some(src)) = (&self.scene, &self.local_src) else { return };
        if !probes_wanted(v, g) {
            return;
        }
        let sun = sky_look(v, g).sun_dir;
        if self.local_want.0 != sun {
            self.local_want = (sun, std::time::Instant::now());
        }
        // #444 phase 7 stage B: in a running day the sun never settles: a rebake every `DAY_PROBE_TURN`, one at a time, on
        // a few threads and without the disk cache (each direction is seen once)
        let running = day_runs(v, &g.look, g.tron);
        let turn = if running { DAY_PROBE_TURN.get().to_radians().cos() } else { LOCAL_SUN_TURN.get() };
        let turned = self.local_sun.is_some_and(|b| Vec3::from(b).dot(Vec3::from(sun)) < turn);
        let settled = running || self.local_wait || self.local_want.1.elapsed().as_secs_f32() >= LOCAL_SUN_SETTLE.get();
        let busy = running && self.local_bake.is_some();
        if self.local_sun.is_none() || (turned && settled && !busy) {
            let (src, fade) = (src.clone(), g.local.origin.is_none());
            self.local_sun = Some(sun);
            self.local_bake = None;
            if self.local_wait {
                // headless: on this thread, the whole volume is in the picture
                let t0 = std::time::Instant::now();
                if let Some(p) = src.cached(Vec3::from(sun)).filter(|_| !running) {
                    self.upload_local_light(&p, false);
                    log::debug!(target: "render", "local light: from the cache in {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
                } else {
                    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
                    if let Some(p) = src.bake_packed(Vec3::from(sun), threads, &std::sync::atomic::AtomicBool::new(false), !running) {
                        self.upload_local_light(&p, false);
                    }
                }
            } else if running {
                self.local_bake = Some((crate::probes::Baking::moving(src, Vec3::from(sun), DAY_PROBE_THREADS.get().max(1)), fade));
            } else {
                // #575 the cache read and inflate (90 ms) run on the worker too, not in the frame of the scene swap
                self.local_bake = Some((crate::probes::Baking::start(src, Vec3::from(sun)), fade));
            }
        }
        if let Some((res, fade)) = self.local_bake.as_ref().and_then(|(b, fade)| b.poll().map(|r| (r, *fade))) {
            self.local_bake = None;
            if let Some(p) = res.packed {
                // a volume from the cache shows at once, a bake fades in
                self.upload_local_light(&p, fade && !res.from_cache);
            }
        }
    }

    /// REMASTER local light (#575): the volume is on its way from the disk cache (the loading screen holds READY
    /// for it); false while a bake runs, once it is shown, and when the option is off.
    pub fn local_light_pending(&self) -> bool {
        self.local_bake.as_ref().is_some_and(|(b, _)| b.from_cache_pending())
    }

    /// REMASTER local light: where the scene's probe volume is, for the F11 page.
    pub fn local_status(&self) -> &'static str {
        match (&self.scene, &self.local_src, &self.local_bake) {
            (_, _, Some((b, _))) if b.from_cache_pending() => "reading from the disk cache",
            (Some(g), _, Some(_)) if g.local.origin.is_some() => "on the GPU, rebaking for the new sun direction",
            (Some(g), _, _) if g.local.origin.is_some() => "on the GPU",
            (_, _, Some(_)) => "baking in the background",
            (_, Some(_), _) => "not baked yet: it bakes (or comes from the cache) when Local light, a wet race or the world sun shadows want it in Remaster",
            _ => "none: this scene has no road to bake around",
        }
    }

    fn upload_local_light(&mut self, p: &crate::probes::Packed, fade: bool) {
        let mut local = self.local_textures(Some(p));
        local.shown = fade.then(std::time::Instant::now);
        let Some(mut g) = self.scene.take() else { return };
        let b = self.global_binds(&g.views, &g.pack_map, &local);
        (g.bind, g.car_binds, g.prop_bind, g.probe_bind, g.probe_car_binds, g.probe_prop_bind) = (b.bind, b.car_binds, b.prop_bind, b.probe_bind, b.probe_car_binds, b.probe_prop_bind);
        g.local = local;
        self.scene = Some(g);
    }

    /// REMASTER Dynamic sky (#439): call once a frame before drawing `v` (next to `update_local_light`). When `v` wants
    /// the Dynamic sky, builds the atmosphere for the scene's recipe (`RemasterView::sky_recipe` or the track's
    /// `Look::sky`) and sun if the capture holds another (a few ms, on the calling thread, read back at once), and binds the
    /// capture in place of the HDRI; else binds the HDRI back. The tron cheat's scene keeps its HDRI. The clouds over it
    /// are marched in `draw` (`Cumulus::step`), from the `Params` set here.
    pub fn update_sky(&mut self, v: &View) {
        let Some(g) = &self.scene else { return };
        let dynamic = v.mode == RenderMode::Remaster && v.remaster.sky == SkySource::Dynamic && !g.tron;
        if dynamic {
            // the capture is built from the air alone: the clouds (#439 phase 2) are marched over it every frame
            let own_recipe = v.remaster.sky_recipe.unwrap_or(g.look.sky);
            // #444 phase 7 stage C: a night track by day blends its sky to the day's, in `DAY_LIFT_STEP`s
            let by_day = night_by_day(v, &g.look, g.tron);
            let lift = if by_day {
                let step = DAY_LIFT_STEP.get().clamp(0.01, 1.0);
                ((night_of(v, &g.look, g.tron).lift / step).round() * step).min(1.0)
            } else {
                0.0
            };
            let recipe = own_recipe.day(lift, g.look.sky_day);
            // #444 phase 7 stage B: in a running day the sky's own sun steps along the arc (`day_sky_sun`)
            let running = day_runs(v, &g.look, g.tron);
            // #722: a night track's sky turns from the race's own sun (no time) to the time's (`night_sky_sun`)
            let time_sun = if running { day_sky_sun(v, &g.look) } else { placed_sun(v, g.look, g.tron).sun_dir };
            let sky_sun = night_sky_sun(v, &g.look, g.tron, time_sun);
            let key = (recipe.air(), sky_sun);
            // #636: with a placed sun, a build at the track's own sun first (it overwrites the capture, so the placed one is
            // built again after it); dragging the sun rebuilds only the placed one
            let own = (own_recipe.air(), g.look.sun_dir);
            let placed = sun_place_of(v, &g.look, g.tron).is_some();
            if placed && self.sky_ref.as_ref().map(|b| b.0) != Some(own) {
                let baked = self.atmosphere().build(&self.device, &self.queue, &own.0, own.1);
                self.sky_ref = Some((own, baked));
                (self.sky_built, self.sky_pending) = (None, None);
            }
            // #444 phase 7: a time of day is measured against the race's look without it, the recipe's own sun when it has one
            // (#722: a night track's too, not its twilight on the day arc: its sky is built there at its own hour)
            let timed = placed && v.remaster.time_of_day.is_some();
            let anchor_place = own_recipe.sun_place.filter(|_| timed);
            let anchor = anchor_place.map(|p| (own_recipe.air(), crate::sky_dyn::sun_dir(p)));
            if let Some(k) = anchor.filter(|k| self.sky_anchor.as_ref().map(|b| b.0) != Some(*k)) {
                let baked = self.atmosphere().build(&self.device, &self.queue, &k.0, k.1);
                self.sky_anchor = Some((k, baked));
                (self.sky_built, self.sky_pending) = (None, None);
            }
            // #444 phase 7 stage C: a night track's day light is measured against the clear Earth sky at `DAY_REF_ELEVATION`
            let day_ref_key = by_day.then(|| (crate::sky_dyn::Recipe::BASE.air(), crate::sky_dyn::sun_dir([0.0, DAY_REF_ELEVATION.get()])));
            if let Some(k) = day_ref_key.filter(|k| self.sky_day_ref.as_ref().map(|b| b.0) != Some(*k)) {
                let baked = self.atmosphere().build(&self.device, &self.queue, &k.0, k.1);
                self.sky_day_ref = Some((k, baked));
                (self.sky_built, self.sky_pending) = (None, None);
            }
            // a running day's step: the build in flight lands (its texels are in the capture since its frame), the next is
            // started without waiting; the clouds take it from their next layer on (no cut). Its first build, another air
            // and headless shots wait for theirs as before.
            if let Some(b) = self.atmosphere().poll(&self.device) {
                if let Some(k) = self.sky_pending.take() {
                    self.sky_built = Some((k, b));
                }
            }
            // (#444 phase 7 stage C: a night track's day changes the air too, step by step, `DAY_LIFT_STEP`)
            let step = running && !self.local_wait && self.sky_built.as_ref().is_some_and(|b| b.0 .0 == key.0 || by_day);
            if step && self.sky_built.as_ref().map(|b| b.0) != Some(key) {
                if self.sky_pending.is_none() && self.atmosphere().submit(&self.device, &self.queue, &key.0, key.1, false) {
                    self.sky_pending = Some(key);
                    self.day_trace.1 += 1;
                }
            } else if self.sky_built.as_ref().map(|b| b.0) != Some(key) {
                self.sky_pending = None;
                let t0 = std::time::Instant::now();
                let baked = self.atmosphere().build(&self.device, &self.queue, &key.0, key.1);
                if self.sky_built.is_none() {
                    log::debug!(target: "render", "dynamic sky: built in {:.1} ms", t0.elapsed().as_secs_f32() * 1000.0);
                }
                self.sky_built = Some((key, baked));
                // the clear capture under the cloud map changed
                if let Some(c) = self.cumulus.get() {
                    c.cut();
                }
            }
            let ((r, sun_dir), b) = self.sky_built.expect("built above");
            let sky_dyn = dynamic_dome(&r, sun_dir, &b);
            // REMASTER rain (#201): a wet race's clouds (`WeatherLook::sky`: more cover, darker, lower)
            let weather = rain_look(v, g).map_or_else(|| crate::cumulus::SkyWeather::of(&recipe), |w| w.sky(&recipe));
            let sky_cloud = crate::cumulus::Params::new(&recipe, &weather, sun_dir, &b, v.remaster.cloud_quality).running(running);
            let el = |d: [f32; 3]| crate::sky_dyn::sun_place(d)[1];
            // the cars' gain: against the track's own sun (#722: a night track by day too, as without a time)
            let gain = self.sky_ref.as_ref().filter(|_| placed).map(|(o, ob)| placed_gain(ob, el(o.1), &b, el(sun_dir)));
            let base = if anchor.is_some() { self.sky_anchor.as_ref() } else { self.sky_ref.as_ref() };
            let day_gain = base.filter(|_| timed).map(|(o, ob)| placed_gain(ob, el(o.1), &b, el(sun_dir)));
            let day_ref = self.sky_day_ref.as_ref().filter(|_| by_day).map(|(o, ob)| placed_gain(ob, el(o.1), &b, el(sun_dir)));
            if let Some(g) = self.scene.as_mut() {
                if g.sky_gain != gain {
                    log::debug!(target: "render", "dynamic sky: placed sun gain {gain:?}");
                }
                // REMASTER night versions (#444 phase 5 stage B): a night darker than the track's own has a moon and stars
                let mut drawn = recipe.night(night_of(v, &g.look, g.tron).excess, night_sky_parts());
                // #444 phase 7: the stars turn with the time of day
                if let Some(t) = v.remaster.time_of_day.filter(|t| t.cycles() || !t.hour.is_nan() || t.preset.is_some()) {
                    let arc = day_arc(v, &g.look);
                    drawn.star_turn = arc.star_turn(drawn.star_turn, t.hour_on(&arc));
                }
                (g.sky_dyn, g.sky_cloud, g.sky_moon, g.sky_star, g.sky_gain, g.day_gain, g.day_ref) = (Some(sky_dyn), Some(sky_cloud), moon_rows(&drawn), star_rows(&drawn), gain, day_gain, day_ref);
            }
        }
        // REMASTER night versions (#444 phase 5): the view's night, from where its sun stands
        if let Some(g) = self.scene.as_mut() {
            g.night = night_of(v, &g.look, g.tron);
        }
        // REMASTER time of day (#444 phase 7 stage B): the exposure the light asks for, eased over wall time (headless shots
        // and the first frame take it at once); none without a time of day
        self.day_exposure = match (self.scene.as_ref().map(|g| day_exposure(v, g)), self.day_exposure) {
            (Some(target), Some((x, t))) if v.remaster.time_of_day.is_some() && !self.local_wait => {
                let a = 1.0 - (-t.elapsed().as_secs_f32() / DAY_EXPOSURE_TIME.get().max(0.01)).exp();
                Some((x + (target - x) * a, std::time::Instant::now()))
            }
            (Some(target), _) if v.remaster.time_of_day.is_some() => Some((target, std::time::Instant::now())),
            _ => None,
        };
        if let (Some(g), Some(t), Some((x, _))) = (self.scene.as_ref(), v.remaster.time_of_day, self.day_exposure) {
            if self.day_trace.0.is_none_or(|at| at.elapsed().as_secs_f32() >= 1.0) {
                let arc = day_arc(v, &g.look);
                let [az, el] = arc.sun(t.hour_on(&arc));
                let day = g.day_ref.map_or(String::new(), |d| format!(", lift {:.2}, day sun {:.3} sky {:.3}", g.night.lift, luma709(d.sun), d.ambient));
                log::debug!(target: "render", "time of day: {:.2} h (sun az {az:.1} el {el:.1}), night {:.2}{day}, exposure {x:.3} (target {:.3}), {} sky steps", t.hour_on(&arc), g.night.amount, day_exposure(v, g), self.day_trace.1);
                self.day_trace = (Some(std::time::Instant::now()), 0);
            }
        }
        let want = if dynamic { SkySource::Dynamic } else { SkySource::Hdri };
        if self.scene.as_ref().is_some_and(|g| g.dome_bound != want) {
            self.bind_dome(want);
        }
    }

    /// REMASTER: put the HDRI (`Hdri`) or the Dynamic capture (`Dynamic`) into group 0 binding 5 of the scene's bind groups.
    fn bind_dome(&mut self, src: SkySource) {
        let Some(mut g) = self.scene.take() else { return };
        g.views[2] = match src {
            SkySource::Dynamic => self.atmosphere().view(),
            _ => g.hdri_tex.create_view(&Default::default()),
        };
        let b = self.global_binds(&g.views, &g.pack_map, &g.local);
        (g.bind, g.car_binds, g.prop_bind, g.probe_bind, g.probe_car_binds, g.probe_prop_bind) = (b.bind, b.car_binds, b.prop_bind, b.probe_bind, b.probe_car_binds, b.probe_prop_bind);
        g.dome_bound = if src == SkySource::Dynamic { SkySource::Dynamic } else { SkySource::Hdri };
        self.scene = Some(g);
    }

    /// REMASTER rain (#201): the scene's weather changed after `load` (motorview's Rain switch, `Scene::set_weather`): take its
    /// look and its wet road. The sky, haze and light read the look every frame.
    pub fn set_weather(&mut self, s: &Scene) {
        self.set_weather_parts(s.look.weather, &s.wet_road, s.wet_cut().as_deref(), s.wet_lap);
        // #639: and its sky photo (`Scene::set_weather` picked it)
        if let Some(h) = &s.hdri {
            self.set_hdri(h);
        }
    }

    /// `set_weather` from its parts (the game keeps no `Scene`: `Scene::wet_kit`). An empty `road` is a dry race; `cut` the
    /// road without a hide box's hidden objects (`Scene::wet_cut`, None: no cut).
    pub fn set_weather_parts(&mut self, look: Option<crate::weather::WeatherLook>, road: &[Vertex], cut: Option<&[Vertex]>, lap: f32) {
        let Some(g) = &mut self.scene else { return };
        g.look.weather = look;
        g.wet_lap = lap;
        g.wet_road = (!road.is_empty()).then(|| {
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("wet road"), contents: bytemuck::cast_slice(road), usage: wgpu::BufferUsages::VERTEX }), road.len() as u32)
        });
        g.wet_cut = wet_buffer(&self.device, cut.filter(|_| !road.is_empty()));
    }

    /// REMASTER: replace the water bodies (after `load`; the fill editor's live edits). `s` is
    /// the world the mesh `m` was built from.
    pub fn set_water(&mut self, s: &Scene, m: &crate::procgen::water::Mesh) {
        let usage = mesh_usage(self.rt.is_some());
        let Some(g) = &mut self.scene else { return };
        let mk = |d: &Vec<Vertex>, label| (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(d), usage }), d.len() as u32);
        g.water = (!m.verts.is_empty()).then(|| mk(&m.verts, "water"));
        g.tris_dry = remaster_world(&s.tris, &m.hide, &m.bed, &s.tree_hide, &s.trees).map(|w| (mk(&w.verts, "world without water").0, w.off, w.on, split_buffer(&self.device, s, Some(&w.src), (&m.bed, &m.bed_lift))));
        g.water_params = m.params.clone();
        // REMASTER hide boxes (#687 phase 2): the water variant without the hidden objects too
        g.water_src = (m.hide.clone(), m.bed.clone(), m.bed_lift.clone());
        g.tris_dry_cut = cut_worlds(s, &m.hide, &m.bed).1.map(|w| (mk(&w.verts, "world without water and hidden objects").0, w.off.clone(), w.on.clone(), world_split(&self.device, s, &w, (&m.bed, &m.bed_lift))));
    }

    /// REMASTER hide boxes (#687 phase 2): the World Editor changed the shown hide boxes (`Scene::hide_boxes`,
    /// `Scene::fill_hide`): the world without them (water off and on) and the original's lamp halos, lights and pools they
    /// take away, again.
    pub fn set_fill_hide(&mut self, s: &Scene) {
        let usage = mesh_usage(self.rt.is_some());
        let Some(g) = &mut self.scene else { return };
        let up = |w: WorldVerts, label, bed: Bed| (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(&w.verts), usage }), w.off.clone(), w.on.clone(), world_split(&self.device, s, &w, bed));
        let (cut, dry) = cut_worlds(s, &g.water_src.0, &g.water_src.1);
        g.tris_cut = cut.map(|w| up(w, "world without hidden objects", (&[], &[])));
        g.tris_dry_cut = dry.map(|w| up(w, "world without water and hidden objects", (&g.water_src.1, &g.water_src.2)));
        g.hide = hide_lights(&s.hide_boxes, &g.world_halos, &g.lamps[..g.fill_from.min(g.lamps.len())], &g.pools.0, &g.point_lights.lights);
        // #699: the glass, the wet road and (when loaded) the wireframe without them
        (g.glass_cut, g.glass_see_cut) = glass_cuts(&self.device, s, &g.glass_params);
        g.wet_cut = wet_buffer(&self.device, s.wet_cut().as_deref().filter(|_| g.wet_road.is_some()));
        if g.wire.is_some() {
            g.wire_cut = wire_cut(&self.device, s);
        }
    }

    /// REMASTER glass curtain walls (#626 phase 2): the World Editor re-tagged the world (`procgen::glass::retag`), so the
    /// world and its tree variant are uploaded again from `s.tris` (same order: `n_tris` and the split stream hold); the
    /// water variant is the caller's `set_water`. The styles are `set_glass`; `params` are the rows the re-tag returned
    /// (#694 phase 2: they tell which triangles are see-through glass).
    pub fn set_world_env(&mut self, s: &Scene, params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) {
        let usage = mesh_usage(self.rt.is_some());
        let Some(g) = &mut self.scene else { return };
        let mk = |d: &[Vertex], label| self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytemuck::cast_slice(d), usage });
        g.tris = mk(&s.tris, "world");
        g.glass_tris = glass_buffer(&self.device, &s.tris, "glass");
        g.glass_see = glass_see_world(&self.device, s, params);
        (g.glass_cut, g.glass_see_cut) = glass_cuts(&self.device, s, params);
        g.tris_trees = remaster_world(&s.tris, &[], &[], &s.tree_hide, &s.trees)
            .filter(|_| !s.tree_hide.is_empty())
            .map(|w| (mk(&w.verts, "world with trees"), w.off, w.on, split_buffer(&self.device, s, Some(&w.src), (&[], &[]))));
        // REMASTER hide boxes (#687 phase 2): the variant without the hidden objects (its water twin is `set_water`'s)
        g.tris_cut = cut_worlds(s, &[], &[]).0.map(|w| (mk(&w.verts, "world without hidden objects"), w.off.clone(), w.on.clone(), world_split(&self.device, s, &w, (&[], &[]))));
    }

    /// REMASTER glass curtain walls (#626 phase 2): the styles' rows (`procgen::glass::tag`), read into the globals
    /// every frame, so a style's values change live without touching the world.
    pub fn set_glass(&mut self, params: &[[[f32; 4]; crate::procgen::glass::ROWS]]) {
        if let Some(g) = &mut self.scene {
            g.glass_params = params.to_vec();
        }
    }

    /// REMASTER: replace the water surface only (`procgen::water::preview`, the World Editor while a drag is held): the
    /// world without the hidden polygons and the bed stay as the last `set_water` left them.
    pub fn set_water_surface(&mut self, m: &crate::procgen::water::Mesh) {
        let Some(g) = &mut self.scene else { return };
        g.water = (!m.verts.is_empty()).then(|| (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("water"), contents: bytemuck::cast_slice(&m.verts), usage: wgpu::BufferUsages::VERTEX }), m.verts.len() as u32));
        g.water_params = m.params.clone();
    }

    /// REMASTER: replace the grass bodies (after `load`; the World Editor's live edits), and the grass without the hide
    /// boxes' hidden objects (`cut`, `grass::Mesh::cut`; #699).
    pub fn set_grass(&mut self, m: &crate::procgen::grass::Mesh, cut: Option<&crate::procgen::grass::Cut>) {
        self.set_grass_cut(cut);
        let (bind, trail) = self.grass_bind(m.edge.as_ref());
        let Some(g) = &mut self.scene else { return };
        g.grass_trail = trail;
        g.trail = RefCell::new(TrailState::default());
        g.grass = (!m.verts.is_empty()).then(|| (grass_buffer(&self.device, &m.verts), m.verts.len() as u32));
        g.grass_split = (!m.verts.is_empty()).then(|| grass_split_buffer(&self.device, &m.shares, m.verts.len()));
        g.grass_params = m.params.clone();
        g.grass_bind = bind;
        g.blade_bind = RefCell::new(None);
        g.grass_edge = m.edge.as_ref().map(|e| (e.transform(), e.cap));
    }

    /// REMASTER hide boxes (#699): replace the grass without the hidden objects (`Scene::grass_cut`, None: no cut) of the
    /// grass the GPU holds.
    pub fn set_grass_cut(&mut self, cut: Option<&crate::procgen::grass::Cut>) {
        let Some(g) = &mut self.scene else { return };
        g.grass_cut = cut.map(|c| GrassCut::new(&self.device, c, None));
    }

    /// REMASTER grass: group 3 of the grass pipeline, the edge map (`EdgeMap`, R8, bilinear,
    /// clamped) or a 1x1 zero texture when the scene has none, and the trail texture (#158,
    /// binding 2): R8 over the same rectangle at `TRAIL_TEXEL_DIV` times the map's resolution,
    /// `TRAIL_MAX` texels a side at most, cleared (a 1x1 zero without a map, and no trail).
    fn grass_bind(&self, map: Option<&crate::procgen::grass::EdgeMap>) -> (wgpu::BindGroup, Option<(wgpu::Texture, wgpu::TextureView)>) {
        let d = &self.device;
        let trail = map.map(|m| {
            let size = m.size.map(|n| (n * TRAIL_TEXEL_DIV).clamp(1, TRAIL_MAX));
            let tex = d.create_texture(&wgpu::TextureDescriptor {
                label: Some("grass trail"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        });
        let (w, h, data): (u32, u32, &[u8]) = map.map_or((1, 1, &[0u8]), |m| (m.size[0], m.size[1], &m.data));
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("grass edge"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // rows padded to the 256-byte copy alignment
        let stride = (w as usize).div_ceil(256) * 256;
        let mut padded = vec![0u8; stride * h as usize];
        for (row, src) in padded.chunks_exact_mut(stride).zip(data.chunks_exact(w as usize)) {
            row[..w as usize].copy_from_slice(src);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &padded,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride as u32), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let view = tex.create_view(&Default::default());
        let sampler = clamp_sampler(d, "grass edge");
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grass edge"),
            layout: &self.src.grass_group,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(trail.as_ref().map_or(&view, |t| &t.1)) },
            ],
        });
        (bind, trail)
    }

    /// REMASTER: replace the world fill (after `load`; the fill editor's live edits), with its light split shares
    /// (`FillMesh::shares`, 1:1).
    pub fn set_fill(&mut self, v: &[Vertex], shares: &[crate::lightsplit::CopyLight]) {
        let usage = mesh_usage(self.rt.is_some());
        let Some(g) = &mut self.scene else { return };
        let b = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("world fill"), contents: bytemuck::cast_slice(v), usage });
        g.fill = (!v.is_empty()).then_some((b, v.len() as u32));
        g.fill_bounds = bounds_of(v);
        g.fill_split = fill_split_buffer(&self.device, shares, v);
        g.glass_fill = glass_buffer(&self.device, v, "fill glass");
        g.glass_see_fill = glass_see_fill(&self.device, v, shares, &g.glass_params);
        self.ensure_fill_material(v);
    }

    /// REMASTER cliff material (#725, re-notes/09-remaster.md "Cliff material"): the embedded rock's and gravel's maps
    /// (`scene::fill_material`, 1024² each) into `tex_mat` (group 1 binding 5), once per run, when a fill first carries
    /// the material's tag (`fill::is_cliff_env`). Until then the binding is a 1x1 dummy that no fragment reads, so a
    /// track without the material neither decodes nor holds the maps. Kept for the rest of the run (F9 never reloads).
    fn ensure_fill_material(&mut self, fill: &[Vertex]) {
        const SIZE: u32 = 1024;
        if self.fill_mat_ready || !fill.iter().any(|v| crate::procgen::fill::is_cliff_env(v.env)) {
            return;
        }
        self.fill_mat_ready = true;
        let maps: Option<Vec<Vec<u8>>> = crate::scene::fill_material().iter().map(|b| crate::ui::decode_rgba_png(b).filter(|(w, h, _)| (*w, *h) == (SIZE, SIZE)).map(|(_, _, px)| px)).collect();
        let Some(maps) = maps else {
            log::warn!(target: "render", "cliff material: a map does not decode to {SIZE}x{SIZE}; the cliffs are drawn without it");
            return;
        };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fill material"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: maps.len() as u32 },
            mip_level_count: SIZE.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (layer, px) in maps.iter().enumerate() {
            for (lvl, data) in mips_of(px, SIZE).iter().enumerate() {
                self.write_layer(&tex, lvl as u32, layer as u32, (SIZE >> lvl).max(1), data);
            }
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        self.aniso = aniso_groups(&self.device, &self.aniso_layout, &self.aniso_samplers, &view);
    }

    /// REMASTER planted lamp posts (#673): the World Editor's live edits (after `load`).
    pub fn set_fill_lamps(&mut self, l: &crate::scene::FillLamps) {
        if let Some(g) = &mut self.scene {
            g.lamps.truncate(g.fill_from);
            g.lamps.extend_from_slice(&l.lights);
            g.lamp_halos = l.halos.clone();
        }
    }

    /// REMASTER clouds (#470): the World Editor's live edits (after `load`).
    pub fn set_clouds(&mut self, c: &[crate::procgen::fill::Cloud]) {
        if let Some(g) = &mut self.scene {
            g.clouds = c.to_vec();
        }
    }

    /// REMASTER cover boxes (#649): the World Editor's live edits (after `load`).
    pub fn set_covers(&mut self, c: &[crate::procgen::fill::Cover]) {
        if let Some(g) = &mut self.scene {
            g.covers = c.to_vec();
            g.casters = caster_buffer(&self.device, c);
        }
    }

    /// REMASTER: the line list `Frame::holo_road` draws as hologram (after `load`).
    pub fn load_holo_road(&mut self, lines: &[Vertex]) {
        let Some(g) = &mut self.scene else { return };
        let b = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("hologram road"), contents: bytemuck::cast_slice(lines), usage: wgpu::BufferUsages::VERTEX });
        g.holo_road = (!lines.is_empty()).then_some((b, lines.len() as u32));
    }

    /// REMASTER: the loaded scene has its hologram road (`load_holo_road`; every scene swap drops it, #571).
    pub fn holo_road_loaded(&self) -> bool {
        self.scene.as_ref().is_some_and(|g| g.holo_road.is_some())
    }

    /// REMASTER (#666): car `car`'s hologram edges, built and uploaded when the loaded scene (`s`, the one `load` was
    /// given) has none of them yet (`SceneUpload::with_holo`); one car's take a few ms.
    pub fn ensure_holo_car(&mut self, s: &Scene, car: usize) {
        let Some(g) = &mut self.scene else { return };
        if g.holo_done.get(car) != Some(&false) || g.holo_wires.len() != s.cars.len() {
            return;
        }
        let t0 = std::time::Instant::now();
        let buf = |v: &[Vertex]| {
            let dummy = [Vertex { pos: [0.0; 3], uv: [0.0; 2], color: [0.0; 4], layer: -1.0, normal: [0.0; 3], env: 0.0 }];
            let contents = bytemuck::cast_slice(if v.is_empty() { &dummy[..] } else { v });
            (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("hologram edges"), contents, usage: wgpu::BufferUsages::VERTEX }), v.len() as u32)
        };
        for m in car * CAR_MESHES..((car + 1) * CAR_MESHES).min(s.cars.len()) {
            g.holo_wires[m] = buf(&edges(&s.cars[m], HOLO_LINE));
            if let (Some(c), Some(slot)) = (s.remaster_cars.get(m).filter(|c| !c.is_empty()), g.holo_wires_gen.get_mut(m)) {
                *slot = Some(buf(&edges(c, HOLO_LINE_GEN)));
            }
        }
        g.holo_done[car] = true;
        log::debug!(target: "render", "hologram edges of car {car}: built in {:.1} ms", t0.elapsed().as_secs_f32() * 1000.0);
    }

    /// DEBUG (motorview Swap mesh): draw car slot `slot` with the other model, original <->
    /// generated (`GpuScene::gen_for`); None = as the view says. Kept until the next `load`.
    pub fn set_car_swap(&mut self, slot: Option<usize>) {
        if let Some(sc) = &mut self.scene {
            sc.car_swap = slot;
        }
    }

    /// Build the wireframe line buffers for the loaded scene (after `load`; debug viewer only).
    pub fn load_wireframe(&mut self, s: &Scene) {
        let d = &self.device;
        let wire_cut = wire_cut(d, s);
        let Some(g) = &mut self.scene else { return };
        g.wire = Some(gpu_wire(d, &s.tris, WIRE_WORLD, false));
        g.wire_cut = wire_cut;
        g.car_wires = s.cars.iter().map(|c| gpu_wire(d, c, WIRE_CAR, true)).collect();
        g.car_wires_gen = s.remaster_cars.iter().map(|c| (!c.is_empty()).then(|| gpu_wire(d, c, WIRE_CAR, true))).collect();
    }

    /// DEBUG: the mesh check counts of car mesh `mesh` as the view draws it (`generated` = the view's
    /// generated cars); None before `load_wireframe`.
    pub fn wire_stats(&self, mesh: usize, generated: bool) -> Option<WireStats> {
        self.scene.as_ref()?.car_wire(mesh, generated).map(|w| w.stats)
    }

    /// Upload the UI atlas (once; call again only if it changes).
    pub fn load_ui(&mut self, atlas: &Atlas) {
        let tex = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("ui atlas"),
                size: wgpu::Extent3d { width: ATLAS, height: ATLAS, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &atlas.rgba,
        );
        let view = tex.create_view(&Default::default());
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        self.ui_bind = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout: &self.ui_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.ui_uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        }));
        self.ui_atlas = Some((view, sampler));
        self.ui_tex = Some(tex);
        self.ui_sharp = OnceCell::new();
    }

    /// REMASTER: change the rev meter's look constants (the game keeps the defaults; the Rev
    /// meter workshop edits them live).
    pub fn set_rev_look(&self, look: &crate::revmeter::RevLook) {
        self.queue.write_buffer(&self.rev_look, 0, bytemuck::cast_slice(&look.pack()));
    }

    /// REMASTER: the loaded track's sky.cfg values changed (the Sky page saved them).
    /// REMASTER rain sky (#639): the scene's sky photo is now `h` (another weather's, `sky::pick`). Another file goes up as a
    /// new texture (rebound when the HDRI is the shown dome; the Dynamic sky binds it when switched back); the same file
    /// only takes the turn, exposure and sun. The light probes follow the new sun by themselves (`LOCAL_SUN_TURN`).
    pub fn set_hdri(&mut self, h: &crate::sky::Hdri) {
        let Some(g) = &mut self.scene else { return };
        g.dome = Some(h.dome());
        if g.hdri_path.as_ref() == Some(&h.path) {
            return;
        }
        let tex = hdri_texture(&self.device, Some(h));
        for lvl in 0..h.mip_levels {
            write_hdri_mip(&self.queue, &tex, Some(h), lvl);
        }
        (g.hdri_tex, g.hdri_path) = (tex, Some(h.path.clone()));
        let rebind = g.dome_bound == SkySource::Hdri;
        if rebind {
            self.bind_dome(SkySource::Hdri);
        }
    }

    /// REMASTER rain sky (#639): the race on `track` turned to weather `w` and no `Scene` is kept (the game): its photo
    /// (`sky::pick`), decoded only when it is another file than the one on the GPU. The Tron grid keeps its photo.
    pub fn set_sky_weather(&mut self, root: &std::path::Path, track: u32, w: motor_sim::Weather) {
        let Some(g) = &mut self.scene else { return };
        let Some(p) = crate::sky::pick(root, track, w).filter(|_| !g.tron) else { return };
        if g.hdri_path.as_ref() == Some(&p.path) {
            if let Some(d) = &mut g.dome {
                (d.yaw, d.exposure, d.follow_sun) = (p.yaw, p.exposure + p.lift, p.follow_sun);
            }
            return;
        }
        let t0 = std::time::Instant::now();
        if let Some(h) = crate::sky::load_pick(&p).or_else(|| crate::sky::load(root, track)) {
            self.set_hdri(&h);
            log::info!(target: "render", "sky: {} for the {} race in {:.0} ms", h.path.display(), w.name(), t0.elapsed().as_secs_f32() * 1000.0);
        }
    }

    pub fn set_dome_cfg(&mut self, yaw: f32, exposure: f32, follow_sun: bool) {
        if let Some(d) = self.scene.as_mut().and_then(|s| s.dome.as_mut()) {
            (d.yaw, d.exposure, d.follow_sun) = (yaw, exposure, follow_sun);
        }
    }

    /// Upload one rect of the UI atlas again (REMASTER: the close minimap's slot).
    pub fn update_ui(&self, atlas: &Atlas, r: Rect) {
        let Some(tex) = &self.ui_tex else { return };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: r.x, y: r.y, z: 0 }, aspect: wgpu::TextureAspect::All },
            &atlas.rgba[((r.y * ATLAS + r.x) * 4) as usize..],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ATLAS * 4), rows_per_image: None },
            wgpu::Extent3d { width: r.w, height: r.h, depth_or_array_layers: 1 },
        );
    }

    /// REMASTER: the sharp HUD's pipeline and bind group (UI atlas + field atlas)
    fn ui_sharp(&self, sdf: &SdfAtlas) -> Option<&UiSharp> {
        let (view, sampler) = self.ui_atlas.as_ref()?;
        Some(self.ui_sharp.get_or_init(|| {
            let tex = self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("ui fields"),
                    size: wgpu::Extent3d { width: sdf.width, height: sdf.height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rg8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &sdf.data,
            );
            let fields = tex.create_view(&Default::default());
            let (pipe, layout) = ui_pipeline(&self.device, self.color_format, true);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ui sharp"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.ui_uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&fields) },
                    wgpu::BindGroupEntry { binding: 4, resource: self.rev_look.as_entire_binding() },
                ],
            });
            let (glow_pipe, _) = ui_pipeline_for(&self.device, HDR, true, Some(&layout));
            UiSharp { pipe, bind, glow_pipe, fields }
        }))
    }

    /// Draw a UI batch over the target (or over `clear` colour). `sdf`: the batch is a
    /// REMASTER sharp one (`Batch::sharp`) and has quads from this field atlas.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_ui(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: &[UiVertex], clear: Option<[f64; 3]>, sdf: Option<&SdfAtlas>) {
        self.draw_ui_in(enc, target, size, canvas, verts, clear, sdf, None);
    }

    /// `draw_ui` from the vertex buffer of layer slot `slot`, kept across frames: uploaded again only when `verts`
    /// differ from last time (#571 phase 4). The slot keeps `verts` to compare the next frame with and gives back the
    /// vector it held (cleared), for the caller to build the next frame in. A slot is drawn once per submit (its write
    /// lands at the submit).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_ui_slot(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: Vec<UiVertex>, clear: Option<[f64; 3]>, sdf: Option<&SdfAtlas>, slot: usize) -> Vec<UiVertex> {
        let n = verts.len();
        if n == 0 {
            self.draw_ui_in(enc, target, size, canvas, &[], clear, sdf, None);
            return verts;
        }
        let (buf, spare) = self.slot_buffer(slot, 0, verts);
        self.draw_ui_in(enc, target, size, canvas, &[], clear, sdf, Some((&buf, n)));
        spare
    }

    /// The vertex buffer of `slot` (`kind` 0 = the batch, 1 = its glow sources) holding `verts`: written only when
    /// they differ from what it holds, grown (to a power of two) when they do not fit. Returns the buffer and a spare
    /// vector (cleared): the one held before, or `verts` when nothing changed.
    fn slot_buffer(&self, slot: usize, kind: usize, verts: Vec<UiVertex>) -> (wgpu::Buffer, Vec<UiVertex>) {
        let mut slots = self.ui_slots.borrow_mut();
        if slots.len() <= slot {
            slots.resize_with(slot + 1, || [None, None]);
        }
        let s = &mut slots[slot][kind];
        let bytes: &[u8] = bytemuck::cast_slice(&verts);
        let mut spare = match s {
            Some(u) if bytemuck::cast_slice::<UiVertex, u8>(&u.verts) == bytes => verts,
            Some(u) if u.buf.size() >= bytes.len() as u64 => {
                self.queue.write_buffer(&u.buf, 0, bytes);
                std::mem::replace(&mut u.verts, verts)
            }
            _ => {
                let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ui slot verts"),
                    size: bytes.len().next_power_of_two().max(1 << 16) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.queue.write_buffer(&buf, 0, bytes);
                s.replace(UiSlot { buf, verts }).map_or_else(Vec::new, |u| u.verts)
            }
        };
        spare.clear();
        (s.as_ref().expect("filled above").buf.clone(), spare)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_ui_in(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: &[UiVertex], clear: Option<[f64; 3]>, sdf: Option<&SdfAtlas>, kept: Option<(&wgpu::Buffer, usize)>) {
        let (pipe, bind) = match sdf {
            Some(sdf) => match self.ui_sharp(sdf) {
                Some(u) => (&u.pipe, &u.bind),
                None => return,
            },
            None => match &self.ui_bind {
                Some(b) => (&self.ui_pipe, b),
                None => return,
            },
        };
        let (sx, sy, ox, oy) = canvas.axes(size);
        let g: [f32; 8] = [sx, ox, oy, sy, size.0 as f32, size.1 as f32, 0.0, 0.0];
        self.queue.write_buffer(&self.ui_uniform, 0, bytemuck::cast_slice(&g));
        let vb = match kept {
            Some((b, n)) => Some((b.clone(), n)),
            None => (!verts.is_empty()).then(|| {
                let b = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("ui verts"),
                    contents: bytemuck::cast_slice(verts),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (b, verts.len())
            }),
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match clear {
                        Some(c) => wgpu::LoadOp::Clear(wgpu::Color { r: c[0], g: c[1], b: c[2], a: 1.0 }),
                        None => wgpu::LoadOp::Load,
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some((vb, n)) = &vb {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.set_vertex_buffer(0, vb.slice(..(n * std::mem::size_of::<UiVertex>()) as u64));
            pass.draw(0..*n as u32, 0..1);
        }
    }

    /// REMASTER frosted scene (#300): the scene drawn once into a sharp copy, that copy blurred
    /// with the glow's gaussian (`SceneFrost::blur`), and `target` written with the sharp scene
    /// outside the cards and the blurred one inside them (scenefrost.wgsl) [design choice].
    #[allow(clippy::too_many_arguments)]
    fn draw_scene_frosted(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, depth: &wgpu::TextureView, size: (u32, u32), cam: &Camera, v: &View, f: &Frame, fr: SceneFrost) {
        let g = self.glow();
        let sf = self.scene_frost.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("scene frost"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("scenefrost.wgsl")) });
            let tex = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            };
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("scene frost"),
                entries: &[
                    tex(0),
                    tex(1),
                    wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("scene frost"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene frost"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_frost"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_frost"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            SceneFrostGpu { pipe, layout, targets: RefCell::new(None) }
        });
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let mut targets = sf.targets.borrow_mut();
        if targets.as_ref().is_none_or(|t| t.0 != size) {
            let sharp = self
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("scene frost sharp"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.color_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            *targets = Some((size, sharp, [self.half_hdr("scene frost", half), self.half_hdr("scene frost", half)]));
        }
        let (_, sharp, blur) = targets.as_ref().unwrap();
        // the scene itself, once, into the sharp copy
        self.frosting.set(true);
        self.draw(enc, sharp, depth, size, cam, v, f);
        self.frosting.set(false);
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let sigma = fr.blur.max(0.5);
        self.glow_fullscreen(enc, &g.blur, sharp, [1.0 / size.0 as f32, 0.0, (sigma / 4.0).max(0.25), sigma], &blur[0], clear);
        let sigma = (fr.blur * 0.5).max(0.5);
        self.glow_fullscreen(enc, &g.blur, &blur[0], [0.0, 1.0 / half.1 as f32, (sigma / 4.0).max(0.25), sigma], &blur[1], clear);
        // the rects, the (count, radius) entry, then the rects' fades four to a vector
        let mut data = [[0.0f32; 4]; SCENE_FROST_RECTS + 1 + SCENE_FROST_RECTS / 4];
        for (d, (c, h)) in data.iter_mut().zip(fr.rects.iter().take(fr.n.min(SCENE_FROST_RECTS))) {
            *d = [c[0], c[1], h[0], h[1]];
        }
        data[SCENE_FROST_RECTS] = [fr.n.min(SCENE_FROST_RECTS) as f32, fr.radius, 0.0, 0.0];
        for (k, &a) in fr.fade.iter().enumerate() {
            data[SCENE_FROST_RECTS + 1 + k / 4][k % 4] = a;
        }
        let u = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("scene frost"), contents: bytemuck::cast_slice(&data), usage: wgpu::BufferUsages::UNIFORM });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene frost"),
            layout: &sf.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(sharp) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&blur[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&g.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: u.as_entire_binding() },
            ],
        });
        let mut p = fullscreen_target_pass(enc, "scene frost", target, clear);
        p.set_pipeline(&sf.pipe);
        p.set_bind_group(0, &bind, &[]);
        p.draw(0..3, 0..1);
    }

    /// CHEAT ramlosa / h2o "Underwater" (#317, `0x4419b4`, both modes): the scene drawn once into a copy, then one
    /// full-screen pass (underwater.wgsl) writes `target` zoomed 1.15 to 1.25 times around the centre with a sideways
    /// ripple, phase `phi` [design choice: one image pass, not per vertex; the original anchors the zoom at the corner].
    #[allow(clippy::too_many_arguments)]
    fn draw_underwater(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, depth: &wgpu::TextureView, size: (u32, u32), cam: &Camera, v: &View, f: &Frame, phi: f32) {
        use motor_sim::cheats::{WOBBLE_AMP_PX, WOBBLE_BREATH, WOBBLE_WAVES, WOBBLE_ZOOM};
        let uw = self.underwater.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("underwater"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("underwater.wgsl")) });
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("underwater"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("underwater"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("underwater"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_warp"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_warp"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            UnderwaterGpu { pipe, layout, sampler: clamp_sampler(&self.device, "underwater"), copy: RefCell::new(None) }
        });
        let mut copy = uw.copy.borrow_mut();
        if copy.as_ref().is_none_or(|c| c.0 != size) {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("underwater copy"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            *copy = Some((size, tex.create_view(&Default::default())));
        }
        let (_, view) = copy.as_ref().unwrap();
        // the scene itself, once, into the copy
        self.warping.set(true);
        self.draw(enc, view, depth, size, cam, v, f);
        self.warping.set(false);
        // the amplitude is 10 px at 480 lines (`WOBBLE_AMP_PX`), scaled with the window height
        let h = size.1 as f32;
        let data: [f32; 8] = [phi, WOBBLE_ZOOM + WOBBLE_BREATH * phi.cos(), WOBBLE_AMP_PX * h / 480.0, WOBBLE_WAVES, size.0 as f32, h, 0.0, 0.0];
        let u = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("underwater"), contents: bytemuck::cast_slice(&data), usage: wgpu::BufferUsages::UNIFORM });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("underwater"),
            layout: &uw.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&uw.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: u.as_entire_binding() },
            ],
        });
        let mut p = fullscreen_target_pass(enc, "underwater", target, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        p.set_pipeline(&uw.pipe);
        p.set_bind_group(0, &bind, &[]);
        p.draw(0..3, 0..1);
    }

    /// REMASTER the frosted hologram's pipeline (holofrost.wgsl) and bind group layout, made on first use (or by `warm_menu`).
    fn holo_frost(&self) -> &HoloFrost {
        self.holo_frost.get_or_init(|| {
            let src = format!("{}\n{}", crate::shaders::scene(), crate::shaders::src("holofrost.wgsl"));
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("hologram frost"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            let tex = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            };
            let group = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("hologram frost"),
                entries: &[tex(0), tex(1), wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("hologram frost"), bind_group_layouts: &[Some(&self.layout), None, None, Some(&group)], immediate_size: 0 });
            // adds light like the hologram's own passes (`Pass::Holo`)
            let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("hologram frost"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_sky"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_holo_frost"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.color_format, blend: Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent::OVER }), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            HoloFrost { pipe, group, targets: RefCell::new(None) }
        })
    }

    /// REMASTER frosted hologram (#296): the hologram drawn once without its clip into a sharp
    /// copy, that copy blurred with the glow's gaussian (`HoloClip::blur` = sigma in window px, x
    /// at half size, then y), and both added over `target`: sharp outside the clip, blurred inside
    /// (holofrost.wgsl). Replaces the ring of turned cameras, one full hologram pass per tap
    /// (17 of them behind the glass cards) [design choice].
    #[allow(clippy::too_many_arguments)]
    fn draw_hologram_frosted(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, depth: &wgpu::TextureView, size: (u32, u32), cam: &Camera, v: &View, f: &Frame) {
        let (Some(s), Some(clip)) = (&self.scene, f.holo_clip) else { return };
        let g = self.glow();
        let fr = self.holo_frost();
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let mut targets = fr.targets.borrow_mut();
        if targets.as_ref().is_none_or(|t| t.0 != size) {
            let sharp = self
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("hologram frost sharp"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.color_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let blur = [self.half_hdr("hologram frost", half), self.half_hdr("hologram frost", half)];
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hologram frost"),
                layout: &fr.group,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&sharp) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&blur[1]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&g.sampler) },
                ],
            });
            *targets = Some((size, sharp, blur, bind));
        }
        let (_, sharp, blur, bind) = targets.as_ref().unwrap();
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        // the hologram (the overlay pass loads its target), unclipped: `HoloClip::mode` 3
        drop(fullscreen_target_pass(enc, "hologram frost clear", sharp, clear));
        self.frosting.set(true);
        self.draw(enc, sharp, depth, size, cam, v, f);
        self.frosting.set(false);
        // sigma in source texels: window px along x, half of them along y (glow.wgsl, taps sigma / 4 apart)
        let sigma = clip.blur.max(0.5);
        self.glow_fullscreen(enc, &g.blur, sharp, [1.0 / size.0 as f32, 0.0, (sigma / 4.0).max(0.25), sigma], &blur[0], clear);
        let sigma = (clip.blur * 0.5).max(0.5);
        self.glow_fullscreen(enc, &g.blur, &blur[0], [0.0, 1.0 / half.1 as f32, (sigma / 4.0).max(0.25), sigma], &blur[1], clear);
        // the clip's mask from the globals the hologram pass has just written
        let mut p = fullscreen_target_pass(enc, "hologram frost", target, wgpu::LoadOp::Load);
        p.set_pipeline(&fr.pipe);
        p.set_bind_group(0, &s.bind, &[]);
        p.set_bind_group(3, bind, &[]);
        p.draw(0..3, 0..1);
    }

    /// REMASTER the smooth glow's pipelines and sampler (glow.wgsl), made on first use; the frosted
    /// hologram (`draw_hologram_frosted`) blurs with the same gaussian.
    fn glow(&self) -> &Glow {
        self.glow.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("glow"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("glow.wgsl")) });
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glow"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("glow"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipe = |entry: &str, format, blend| {
                self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("glow"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_glow"), compilation_options: Default::default(), buffers: &[] },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
            let over = wgpu::BlendState { color: wgpu::BlendComponent::OVER, alpha: wgpu::BlendComponent::OVER };
            Glow {
                blur: pipe("fs_glow_blur", HDR, None),
                comp: pipe("fs_glow_comp", self.color_format, Some(over)),
                layout,
                sampler: self.device.create_sampler(&wgpu::SamplerDescriptor {
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    address_mode_u: wgpu::AddressMode::ClampToEdge,
                    address_mode_v: wgpu::AddressMode::ClampToEdge,
                    ..Default::default()
                }),
                targets: RefCell::new(None),
            }
        })
    }

    /// REMASTER: the smooth glow of a sharp UI batch (`Batch::glow`) added over `target`: the
    /// sources at half size, blurred, composited. Call it before the batch itself.
    pub fn draw_glow(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: &[UiVertex], sdf: &SdfAtlas) {
        self.draw_glow_in(enc, target, size, canvas, verts, sdf, None);
    }

    /// `draw_glow` with the glow sources in layer slot `slot`'s retained buffer (`draw_ui_slot`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glow_slot(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: Vec<UiVertex>, sdf: &SdfAtlas, slot: usize) -> Vec<UiVertex> {
        if verts.is_empty() {
            return verts;
        }
        let n = verts.len();
        let (buf, spare) = self.slot_buffer(slot, 1, verts);
        self.draw_glow_in(enc, target, size, canvas, &[], sdf, Some((&buf, n)));
        spare
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_glow_in(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), canvas: Canvas, verts: &[UiVertex], sdf: &SdfAtlas, kept: Option<(&wgpu::Buffer, usize)>) {
        let Some(sharp) = self.ui_sharp(sdf) else { return };
        let Some((atlas, atlas_sampler)) = self.ui_atlas.as_ref() else { return };
        if verts.is_empty() && kept.is_none() {
            return;
        }
        let g = self.glow();
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let mut targets = g.targets.borrow_mut();
        if targets.as_ref().is_none_or(|(s, _)| *s != half) {
            *targets = Some((half, [self.half_hdr("glow", half), self.half_hdr("glow", half)]));
        }
        let views = &targets.as_ref().unwrap().1;
        // its own uniforms: the shared UI one may be rewritten before this encoder is submitted
        let (sx, sy, ox, oy) = canvas.axes(size);
        let globals = [sx * 0.5, ox * 0.5, oy * 0.5, sy * 0.5, half.0 as f32, half.1 as f32, 0.0, 0.0];
        let src_uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("glow"), contents: bytemuck::cast_slice(&globals), usage: wgpu::BufferUsages::UNIFORM });
        let src_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow sources"),
            layout: &sharp.glow_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: src_uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(atlas) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(atlas_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&sharp.fields) },
                wgpu::BindGroupEntry { binding: 4, resource: self.rev_look.as_entire_binding() },
            ],
        });
        let (vb, n) = match kept {
            Some((b, n)) => (b.clone(), n),
            None => (self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("glow verts"), contents: bytemuck::cast_slice(verts), usage: wgpu::BufferUsages::VERTEX }), verts.len()),
        };
        {
            let mut p = fullscreen_target_pass(enc, "glow", &views[0], wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
            p.set_pipeline(&sharp.glow_pipe);
            p.set_bind_group(0, &src_bind, &[]);
            p.set_vertex_buffer(0, vb.slice(..(n * std::mem::size_of::<UiVertex>()) as u64));
            p.draw(0..n as u32, 0..1);
        }
        // sigma in half-size texels; taps are sigma / 4 apart (glow.wgsl)
        let sigma = (GLOW_SIGMA.get() * sx.min(sy) * 0.5).max(0.5);
        let step = (sigma / 4.0).max(0.25);
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        self.glow_fullscreen(enc, &g.blur, &views[0], [1.0 / half.0 as f32, 0.0, step, sigma], &views[1], clear);
        self.glow_fullscreen(enc, &g.blur, &views[1], [0.0, 1.0 / half.1 as f32, step, sigma], &views[0], clear);
        self.glow_fullscreen(enc, &g.comp, &views[0], [0.0, 0.0, 0.0, GLOW_COMPOSITE.get()], target, wgpu::LoadOp::Load);
    }

    /// A half-size `HDR` render target the glow passes read and write.
    fn half_hdr(&self, label: &str, half: (u32, u32)) -> wgpu::TextureView {
        self.device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: half.0, height: half.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default())
    }

    /// One glow.wgsl full-screen pass (`Glow::blur` or `Glow::comp`): `src` through its uniform
    /// `data` (its own buffer: the shared ones may be rewritten before the encoder is submitted).
    fn glow_fullscreen(&self, enc: &mut wgpu::CommandEncoder, pipe: &wgpu::RenderPipeline, src: &wgpu::TextureView, data: [f32; 4], dst: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) {
        let g = self.glow();
        let u = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("glow"), contents: bytemuck::cast_slice(&data), usage: wgpu::BufferUsages::UNIFORM });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow"),
            layout: &g.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&g.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: u.as_entire_binding() },
            ],
        });
        let mut p = fullscreen_target_pass(enc, "glow", dst, load);
        p.set_pipeline(pipe);
        p.set_bind_group(0, &bind, &[]);
        p.draw(0..3, 0..1);
    }

    pub fn depth_view(&self, w: u32, h: u32) -> wgpu::TextureView {
        self.device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                // (the lens flares read it: `flare_vis_pass`)
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default())
    }

    /// REMASTER: the lights that cast a computed flare: world halos, scene-object halos, car lights.
    fn flare_sources(&self, s: &GpuScene, f: &Frame, cam: &Camera, v: &View) -> Vec<FlareSource> {
        let mid = |h: &HaloInst, m: Mat4| m.transform_point3((h.p0 + h.p1) * 0.5);
        // car and prop halos carry their colour in `rgb` as well as the texture's tint
        let tint = |h: &HaloInst| [0, 1, 2].map(|c| h.tint[c] * h.rgb[c]);
        let range = |p: Vec3| {
            let d = cam.pos.distance(p);
            let (a, b, c, e) = FLARE_RANGE;
            ((d - a) / (b - a)).clamp(0.0, 1.0) * ((e - d) / (e - c)).clamp(0.0, 1.0)
        };
        // (#745: the street lamps' flares go out by day on a night track)
        let lit = lamps_lit(v, s);
        let mut out: Vec<FlareSource> = s.world_halos(v.world_fill()).iter().map(|h| FlareSource { p: mid(h, Mat4::IDENTITY), tint: h.tint, strength: range(mid(h, Mat4::IDENTITY)) * lit }).collect();
        for (i, &(mesh, m)) in f.props.iter().enumerate() {
            let Some(h) = s.prop_halos.get(mesh) else { continue };
            let glow = f.prop_glow.get(i).copied().unwrap_or(Vec3::ONE).max_element().min(1.0);
            out.extend(h.iter().map(|h| FlareSource { p: mid(h, m), tint: tint(h), strength: glow * range(mid(h, m)) }));
        }
        let night = if v.dynamic_lights() { s.night.amount } else { 0.0 };
        for &(mesh, m) in f.cars.iter().take(MAX_CARS) {
            // #718 phase 2: no flares from a car mostly dithered away
            let Some(h) = s.halos(mesh, v.generated_cars()).filter(|_| !self.faded(mesh)) else { continue };
            let brake = v.remaster.car_lights.brake(f, mesh);
            let fwd = m.transform_vector3(Vec3::NEG_Z).normalize_or_zero();
            for h in h.iter().filter(|h| !matches!(h.strip, HaloStrip::Strip { .. })) {
                let p = mid(h, m);
                let to_eye = (cam.pos - p).normalize_or_zero();
                // the car the camera follows must not flare over itself: ramp in with distance
                let near = ((cam.pos.distance(p) - CAR_FLARE_NEAR_MIN.get()) / (CAR_FLARE_NEAR_MAX.get() - CAR_FLARE_NEAR_MIN.get()).max(1e-3)).clamp(0.0, 1.0);
                let front = h.p0.z + h.p1.z <= 0.0;
                // headlights flare into the lens they face, tail lights the ones behind them
                let (lt, axis) = if front { (&v.remaster.car_lights.head, fwd) } else { (&v.remaster.car_lights.tail, -fwd) };
                let strength = range(p) * near * axis.dot(to_eye).max(0.0).powi(2) * lt.flare_strength(night, brake);
                out.push(FlareSource { p, tint: tint(h), strength });
            }
        }
        // scene-object headlamps flare into the lens they face, like a car's headlights
        for &(mesh, m) in f.props {
            let Some(pl) = s.prop_lamps.get(mesh) else { continue };
            let fwd = m.transform_vector3(pl.forward).normalize_or_zero();
            for h in &pl.lamps {
                let p = mid(h, m);
                let to_eye = (cam.pos - p).normalize_or_zero();
                let strength = range(p) * fwd.dot(to_eye).max(0.0).powi(2) * v.remaster.car_lights.head.flare_strength(night, 0.0);
                out.push(FlareSource { p, tint: tint(h), strength });
            }
        }
        out
    }

    /// REMASTER menu car preview: the composite of `draw_studio_aa`, built on first use (or by `warm_studio`).
    fn studio_composite(&self) -> &StudioAa {
        self.studio.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("studio aa"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("studioaa.wgsl")) });
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("studio aa"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                }],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("studio aa"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("studio aa"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_studio"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_studio"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.color_format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            StudioAa { pipe, layout, frame: RefCell::new(None) }
        })
    }

    /// #543 build the menu car preview's pipelines now (start-up), not on the Car screen's first frame (about
    /// 0.2 s of shader work). Remaster only does it; the sample count is fixed per device (`STUDIO_MSAA`).
    pub fn warm_studio(&self) {
        let samples = self.msaa_samples(STUDIO_MSAA);
        if samples < 2 {
            return; // `draw_studio_aa` draws no offscreen frame then
        }
        self.studio_pipes(samples);
        self.studio_composite();
    }

    /// #597 REMASTER: the sharp HUD's pipeline and field texture built ahead (a loading frame, the fields done), not in
    /// the race's first frame.
    pub fn warm_ui_sharp(&self, sdf: &SdfAtlas) {
        self.ui_sharp(sdf);
    }

    /// REMASTER Dynamic sky clouds (#439 phase 2): march this view's share of the cloud map for the camera at `cam`
    /// (`Cumulus::step`; `main`: the main view, which moves the map on and marches the cloud shadow map) at the scene clock
    /// `clock` (s; `View::sky_time` holds it). The clouds and the cloud time, or None when `v` / `s` draw no Dynamic sky.
    fn sky_step(&self, s: &GpuScene, v: &View, cam: Vec3, clock: f32, main: bool) -> Option<(&crate::cumulus::Cumulus, f32)> {
        let p = s.sky_cloud.as_ref().filter(|_| dynamic_sun(v, s).is_some())?;
        let time = v.remaster.sky_time.unwrap_or(clock);
        let cu = self.cumulus();
        cu.step(&self.device, &self.queue, self.atmosphere(), p, cam, time, CUT_DISTANCE.get(), main);
        Some((cu, time))
    }

    /// REMASTER which of the post effects a view draws, and so the render targets it needs (`targets`): `draw`'s, and
    /// `warm_race_targets` for the race's main view (#653), from the same rules. `size` / `format`: the target's.
    fn view_fx(&self, v: &View, s: &GpuScene, x: FxIn, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> ViewFx {
        let FxIn { main, wire, taa, .. } = x;
        let remaster = v.mode == RenderMode::Remaster;
        // REMASTER velocity blur reads the resolved scene, so it needs the post pass's target
        let vblur = main && v.velocity_blur() && !wire;
        // REMASTER ambient occlusion splits the main pass after the opaque meshes
        let ssao = main && v.ssao() && !wire && !x.hologram;
        // REMASTER SSAA draws the scene bigger and filters it into the post pass's scene
        let scaled = remaster && main && v.remaster.render_scale() > 1.0;
        // REMASTER water reads a copy of the opaque scene and its depth (16-water)
        let water_fx = remaster && main && !wire && !x.hologram && v.water() && s.water.is_some();
        // REMASTER rain (#201 phase 2): the wet road, read from the same scene copy (wet.wgsl); its look, None when dry
        let rain = rain_look(v, s).filter(|_| remaster && !wire && !x.hologram && !s.tron && !v.debug.hide_wet && s.wet_road.is_some());
        let wet_fx = main && rain.is_some();
        // REMASTER glass reflections (#626 phase 3): the painted glass reads the same scene copy (glass_ssr.wgsl)
        // (#694 phase 2: and the see-through panes, at Glass = Reflective too)
        let glass_view = remaster && main && !wire && !x.hologram && !s.tron && v.glass() && s.glass_layer.is_some();
        let glass_see = glass_view && (s.glass_see_of(v.world_fill()).is_some() || (s.glass_see_fill.is_some() && v.world_fill()));
        // (#625 phase 3: not with RT reflections, which trace the opaque panes in `fs_remaster`)
        let glass_rt = self.rt_reflects(v, main, wire, x.hologram);
        let glass_fx = (glass_view && v.glass_ssr() && !glass_rt && (s.glass_world(v.world_fill()).is_some() || (s.glass_fill.is_some() && v.world_fill()))) || glass_see;
        // REMASTER cine depth of field (#421): reads the resolved scene and its depth like the velocity blur
        let dof = main && !wire && !x.hologram && x.dof;
        // REMASTER rain camera droplets (#201 phases 6, 6c): drops on the lens, drawn over the main view's scene before its post
        // pass (never the mirror, a viewport or the menus' previews); #638: the Camera droplets option turns them off
        let lens_fx = main && remaster && !wire && !x.hologram && !s.tron && x.lens && v.remaster.camera_drops;
        let post = remaster && main && (v.remaster.post_pass() || vblur || ssao || scaled || water_fx || wet_fx || glass_fx || dof || lens_fx) && format == self.color_format;
        let render = if post && scaled { self.render_size(size, v.remaster.render_scale()) } else { size };
        let vblur = vblur && post;
        let ssao = ssao && post;
        let dof = dof && post;
        let lens_fx = lens_fx && post;
        // REMASTER the velocity pass also feeds TAA (its history reprojection)
        let motion = vblur || taa;
        // REMASTER the post passes that read the main pass's depth afterwards (velocity, TAA, cine depth of field) need
        // it stored; without this the depth is discarded and `fs_coc` reads a cleared 1.0 (#440)
        let keep_depth = motion || dof;
        let hdr = post && v.remaster.hdr;
        // REMASTER volumetric fog: applied to the opaque scene's depth in linear light
        let fogvol = main && v.fog_volume() && !wire && !x.hologram && hdr;
        let water_fx = water_fx && post;
        let wet_fx = wet_fx && post;
        let glass_fx = glass_fx && post;
        let glass_see = glass_see && post;
        // REMASTER FXAA runs on the tonemapped image, so the post pass writes a texture first
        let post_aa = if post { v.remaster.post_aa.kind } else { PostAaKind::Off };
        ViewFx { vblur, ssao, water_fx, wet_fx, glass_fx, glass_see, rain, dof, lens_fx, post, render, motion, keep_depth, hdr, fogvol, post_aa }
    }

    /// #653 REMASTER: the loaded race's main-view render targets (`targets`: the multisampled colour and depth, the post
    /// pass's, history and effect images, a few hundred MB at 2560x1440 and 8 samples) made behind the loading screen for an
    /// output of `size` px, not in the race's first frame (about 20 ms there). The race's start frame: the main view, no
    /// wireframe, hologram, cine depth of field or lens drops. Nothing when they are made already, in Classic or without
    /// a scene. Call it once the `warm_race` worker is done (`targets` takes its pipelines).
    pub fn warm_race_targets(&self, v: &View, size: (u32, u32)) {
        let Some(s) = self.scene.as_ref().filter(|_| v.mode == RenderMode::Remaster) else { return };
        let size = wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 };
        // `draw`'s TAA for the main view
        let taa = v.remaster.post_aa.kind == PostAaKind::Taa;
        let fx = self.view_fx(v, s, FxIn { main: true, wire: false, hologram: false, dof: false, lens: false, taa }, size, self.color_format);
        let samples = self.msaa_samples(v.remaster.msaa());
        if samples > 1 || fx.post {
            drop(self.targets(size, fx.render, samples, fx.post, fx.hdr, fx.motion, fx.ssao, fx.fogvol, fx.post_aa, fx.water_fx || fx.wet_fx || fx.glass_fx, fx.dof));
        }
        // and the ambient occlusion's apply pipeline for these samples and output (built in the first frame otherwise)
        if fx.ssao {
            self.ssao_apply(samples, fx.hdr);
        }
    }

    /// #653 REMASTER: the loaded race's clouds marched behind the loading screen, as a main view at `cam` (the race's
    /// start camera) a frame: the first call marches the whole layer the race's first frame would (10 to 20 ms of GPU
    /// at Cloud quality high), later ones a slice, so the first race frame finds the map going (a camera within
    /// `CUT_DISTANCE`, a clock a frame on) and marches a slice. Call it after `update_sky`. Nothing in Classic, without a
    /// scene or without the Dynamic sky.
    pub fn step_race_sky(&self, v: &View, cam: Vec3) {
        let Some(s) = self.scene.as_ref() else { return };
        let clock = self.clock_pin.get().unwrap_or_else(|| self.water_clock.elapsed().as_secs_f32());
        self.sky_step(s, v, cam, clock, true);
    }

    /// How many pieces `warm_menu` has.
    pub const WARM_MENU_PIECES: u32 = 4;

    /// #571 REMASTER: the modern menu's first-use GPU work, built ahead one piece per call (`piece` 0 to `WARM_MENU_PIECES - 1`)
    /// where the intro and the window opening hide it, not in the first menu frames (about 0.1 s of shader work): the scene
    /// pipelines the hologram draws with, the frosted hologram's, the glow's, and the sharp UI's (which takes the distance
    /// fields, `sdf`, asked for only by that last piece). Whatever is skipped is made on first use as before. Returns true when `piece` was the last.
    pub fn warm_menu<'a>(&self, piece: u32, sdf: impl FnOnce() -> &'a SdfAtlas) -> bool {
        match piece {
            0 => {
                self.remaster_pipes(1, false);
            }
            1 => {
                self.holo_frost();
            }
            2 => {
                self.glow();
            }
            _ => {
                self.ui_sharp(sdf());
            }
        }
        piece + 1 >= Self::WARM_MENU_PIECES
    }

    /// #571 / #596 REMASTER: the scene pipelines a race's first frame builds for `v`'s options, built ahead on a worker
    /// behind the loading screen: the main view's set, then the 1-sample HDR set that Enhanced paint's env probe draws its
    /// cube faces with (`draw_probe`; each set is 50 to 80 ms), and the water and grass modules first if they are not
    /// built yet. #597 also the Dynamic sky's clouds (moon and star textures, the noise volumes, the cloud shader) and the
    /// post and ambient occlusion pipelines when `v` uses them. Nothing in Classic, nothing while a worker runs or when
    /// everything is built. `race_warm_pending` adopts the result; a first use before that waits for it (`adopt_race_warm`).
    pub fn warm_race(&self, v: &View) {
        let Some((msaa, hdr)) = v.main_pipes() else { return };
        if self.race_warm.borrow().is_some() {
            return;
        }
        let mut sets = vec![(hdr, self.msaa_samples(msaa), false)];
        // REMASTER velocity blur (#690): the main pass's set with the car shadows' factor target too
        if v.velocity_blur() && v.car_shadows() {
            sets.push((hdr, self.msaa_samples(msaa), true));
        }
        if v.enhanced() && !sets.contains(&(true, 1, false)) {
            sets.push((true, 1, false));
        }
        sets.retain(|&(hdr, samples, shade)| if shade { &self.remaster_shade } else { &self.remaster }[hdr as usize][samples.ilog2() as usize].get().is_none());
        // #597 the clouds (about 50 ms) when the view draws the Dynamic sky: the atmosphere is made here (its views go along)
        let clouds = (v.remaster.sky == SkySource::Dynamic && self.cumulus.get().is_none()).then(|| {
            let atm = self.atmosphere();
            (atm.clear_view(), atm.composed_target(), self.cloud_shade.clone())
        });
        let post = v.remaster.post_pass() && self.post.get().is_none();
        let ssao = v.ssao() && self.ssao.get().is_none();
        let flare_ms = self.msaa_samples(msaa) > 1;
        let flare = self.flare_vis[flare_ms as usize].get().is_none().then_some(flare_ms);
        // #597 the lamp shadow atlas and its caster pipeline (a few ms; they read the renderer's shadow state, so here)
        if v.dynamic_lights() {
            self.spot_shadows(v.remaster.shadow_quality.atlas());
        }
        if sets.is_empty() && self.water.get().is_some() && self.grass.get().is_some() && clouds.is_none() && !post && !ssao && flare.is_none() {
            return;
        }
        let (device, queue, src, color_format) = (self.device.clone(), self.queue.clone(), self.src.clone(), self.color_format);
        // the shader texts on this thread (they read the tune overrides); the modules already built go along
        let water = self.water.get().map(|w| w.modules.clone()).ok_or_else(water_texts);
        let grass = self.grass.get().cloned().ok_or_else(grass_text);
        let spawned = std::thread::Builder::new().name("race-warm".into()).spawn(move || {
            let t0 = std::time::Instant::now();
            let (water_modules, water) = match water {
                Ok(m) => (m, None),
                Err(texts) => {
                    let w = water_build(&device, &queue, &src.water_groups[0], texts);
                    (w.modules.clone(), Some(w))
                }
            };
            let (grass_module, grass) = match grass {
                Ok(m) => (m, None),
                Err(text) => {
                    let m = grass_module(&device, text);
                    (m.clone(), Some(m))
                }
            };
            let sets = sets
                .into_iter()
                .map(|(hdr, samples, shade)| {
                    // as `remaster_set` builds them
                    let format = if hdr { HDR } else { color_format };
                    let ms = (samples > 1) as usize;
                    (hdr, samples, shade, scene_pipes(&device, &src, format, samples, true, Some((&water_modules[ms], &src.water_layouts[ms])), Some(&grass_module), false, shade))
                })
                .collect();
            let cumulus = clouds.map(|(clear, target, shade)| cumulus_build(&device, &queue, clear, target, &src.sky_group, &shade));
            let post = post.then(|| post_pipeline(&device, color_format));
            let ssao = ssao.then(|| ssao_pipeline(&device));
            let flare = flare.map(|ms| (ms, flare_vis_build(&device, ms)));
            RaceWarmed { water, grass, cumulus, post, ssao, flare, sets, ms: t0.elapsed().as_secs_f32() * 1000.0 }
        });
        match spawned {
            Ok(h) => *self.race_warm.borrow_mut() = Some(h),
            Err(e) => log::warn!(target: "render", "race pipelines: no worker ({e}), built on first use"),
        }
    }

    /// #596 REMASTER: a `warm_race` worker is still running; a finished one is adopted here (never waits).
    pub fn race_warm_pending(&self) -> bool {
        if self.race_warm.borrow().as_ref().is_some_and(|h| h.is_finished()) {
            self.adopt_race_warm(false);
        }
        self.race_warm.borrow().is_some()
    }

    /// #596 REMASTER: take the `warm_race` worker's result into the cells (a cell already filled keeps its own); `wait`
    /// joins a worker still running, else only a finished one is taken.
    fn adopt_race_warm(&self, wait: bool) {
        let handle = {
            let mut slot = self.race_warm.borrow_mut();
            if !slot.as_ref().is_some_and(|h| wait || h.is_finished()) {
                return;
            }
            slot.take().unwrap()
        };
        let t0 = std::time::Instant::now();
        match handle.join() {
            Ok(r) => {
                let n = r.sets.len();
                if let Some(w) = r.water {
                    let _ = self.water.set(w);
                }
                if let Some(g) = r.grass {
                    let _ = self.grass.set(g);
                }
                if let Some(c) = r.cumulus {
                    let _ = self.cumulus.set(c);
                }
                if let Some(p) = r.post {
                    let _ = self.post.set(p);
                }
                if let Some(p) = r.ssao {
                    let _ = self.ssao.set(p);
                }
                if let Some((ms, p)) = r.flare {
                    let _ = self.flare_vis[ms as usize].set(p);
                }
                for (hdr, samples, shade, p) in r.sets {
                    let _ = if shade { &self.remaster_shade } else { &self.remaster }[hdr as usize][samples.ilog2() as usize].set(p);
                }
                let waited = t0.elapsed().as_secs_f32() * 1000.0;
                log::debug!(target: "render", "race pipelines: {n} sets on a worker in {:.0} ms{}", r.ms, if waited >= 1.0 { format!(" (waited {waited:.0} ms for it)") } else { String::new() });
            }
            Err(_) => log::warn!(target: "render", "race pipelines: the worker failed, built on first use"),
        }
    }

    /// REMASTER menu car preview (#325): the studio frame drawn 4x multisampled into its own transparent offscreen
    /// target, then laid over `target` with premultiplied blending (the main view's MSAA does not reach the overlay
    /// frames). `APPROX`: a cut-out texel's partial alpha-to-coverage edge blends slightly off; invisible at preview
    /// size. Returns false when it cannot (no MSAA, another target format): the caller draws the frame plainly.
    #[allow(clippy::too_many_arguments)]
    fn draw_studio_aa(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, depth: &wgpu::TextureView, size: (u32, u32), cam: &Camera, v: &View, f: &Frame) -> bool {
        let Some(vp) = f.viewport else { return false };
        if v.mode != RenderMode::Remaster || self.scene.is_none() || target.texture().format() != self.color_format || self.msaa_samples(STUDIO_MSAA) < 2 {
            return false;
        }
        // the view's rectangle in whole window pixels (as the main pass clamps it, grown to the pixels it touches)
        let (x, y) = (vp[0].clamp(0.0, size.0 as f32), vp[1].clamp(0.0, size.1 as f32));
        let (x1, y1) = ((x + vp[2]).min(size.0 as f32).ceil(), (y + vp[3]).min(size.1 as f32).ceil());
        let (x0, y0) = (x.floor(), y.floor());
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        if w < 1 || h < 1 {
            return true;
        }
        let sa = self.studio_composite();
        let mut frame = sa.frame.borrow_mut();
        if frame.as_ref().is_none_or(|t| t.0 != (w, h)) {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("studio aa"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("studio aa"),
                layout: &sa.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
            });
            *frame = Some(((w, h), view, bind));
        }
        let (_, view, bind) = frame.as_ref().unwrap();
        // the same frame, in a rectangle at the texture's origin (the offscreen target is that rectangle)
        let mut inner = f.clone();
        inner.viewport = Some([0.0, 0.0, w as f32, h as f32]);
        self.studio_aa.set(true);
        self.draw(enc, view, depth, (w, h), cam, v, &inner);
        self.studio_aa.set(false);
        let mut pass = fullscreen_target_pass(enc, "studio aa composite", target, wgpu::LoadOp::Load);
        pass.set_viewport(x0, y0, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x0 as u32, y0 as u32, w, h);
        pass.set_pipeline(&sa.pipe);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, depth: &wgpu::TextureView, size: (u32, u32), cam: &Camera, v: &View, f: &Frame) {
        // REMASTER frosted glass: one hologram pass, blurred and composited (#296)
        if f.hologram && !self.frosting.get() && f.holo_clip.is_some_and(|c| c.blur > 0.0) {
            return self.draw_hologram_frosted(enc, target, depth, size, cam, v, f);
        }
        // REMASTER frosted scene: the Glass pause menu's cards (#300)
        if let Some(fr) = f.frost.filter(|_| !self.frosting.get()) {
            return self.draw_scene_frosted(enc, target, depth, size, cam, v, f, fr);
        }
        // CHEAT ramlosa / h2o (#317): the main 3D view goes through the wobble pass (`0x4419b4`), in both modes. After the
        // frost, so the pause menu's cards blur the warped picture; the mirror, overlays and the HUD are not warped.
        if let Some(phi) = f.underwater.filter(|_| !self.warping.get() && !f.overlay && !f.mirror && f.viewport.is_none() && !f.hologram) {
            return self.draw_underwater(enc, target, depth, size, cam, v, f, phi);
        }
        // REMASTER menu car preview: multisampled offscreen, composited over the window
        if f.studio && !self.studio_aa.get() && self.draw_studio_aa(enc, target, depth, size, cam, v, f) {
            return;
        }
        let Some(s) = &self.scene else { return };
        // REMASTER (#530): the generated cars drawn lower (`GpuScene::lowered`), once per drawn view (the
        // frosted, warped and studio paths above come back here); CLASSIC keeps the list as it is
        let lowered;
        let f = if (v.generated_cars() || s.car_swap.is_some()) && s.remaster_drop.iter().any(|&d| d > 0.0) {
            let g = v.generated_cars();
            let (cars, light, ghost) = (s.lowered(f.cars, g), s.lowered(f.light_cars, g), s.lowered(f.ghost_cars, g));
            lowered = (cars, light, ghost);
            &Frame { cars: &lowered.0, light_cars: &lowered.1, ghost_cars: &lowered.2, ..f.clone() }
        } else {
            f
        };
        // REMASTER (#719): the podium emblem is the hologram numeral (`emblem_pass`) in the main view: its CLASSIC `.myo`
        // leaves `props`, so no pass (main, env probe, shadows, shafts, velocity) sees it
        let holo_emblem = f.emblem.filter(|_| v.mode == RenderMode::Remaster && !f.overlay && !f.mirror && f.viewport.is_none() && !f.hologram && !f.studio);
        #[allow(clippy::type_complexity)]
        let unemblem: (Vec<(usize, Mat4)>, Vec<Vec3>, Vec<[f32; 3]>);
        let f = if let Some(e) = holo_emblem {
            let keep = |k: usize| f.props.get(k).is_some_and(|p| p.0 != e.prop);
            unemblem = (
                f.props.iter().copied().filter(|p| p.0 != e.prop).collect(),
                f.prop_glow.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &g)| g).collect(),
                f.prop_tint.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &t)| t).collect(),
            );
            &Frame { props: &unemblem.0, prop_glow: &unemblem.1, prop_tint: &unemblem.2, ..f.clone() }
        } else {
            f
        };
        // REMASTER (#756): the objects of the track's added scene (the borrowed trains) leave `props` unless the World fill
        // is on, so no pass sees them; CLASSIC never draws them
        let is_extra = |p: &(usize, Mat4)| s.prop_extra.get(p.0).copied().unwrap_or(false);
        #[allow(clippy::type_complexity)]
        let unextra: (Vec<(usize, Mat4)>, Vec<Vec3>, Vec<[f32; 3]>);
        let f = if !v.world_fill() && f.props.iter().any(is_extra) {
            let keep = |k: usize| f.props.get(k).is_some_and(|p| !is_extra(p));
            unextra = (
                f.props.iter().copied().filter(|p| !is_extra(p)).collect(),
                f.prop_glow.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &g)| g).collect(),
                f.prop_tint.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &t)| t).collect(),
            );
            &Frame { props: &unextra.0, prop_glow: &unextra.1, prop_tint: &unextra.2, ..f.clone() }
        } else {
            f
        };
        // REMASTER (#757): a shipped rigged model's parts (`Session::prop_models`) stand in for the mesh it replaces; CLASSIC
        // draws the original mesh and never the parts
        let swap = |p: &(usize, Mat4)| s.prop_swap.get(p.0).copied().unwrap_or_default();
        let remaster = v.mode == RenderMode::Remaster;
        let swapped_out = |p: &(usize, Mat4)| match swap(p) {
            crate::scene::PropSwap::Kept => false,
            crate::scene::PropSwap::Replaced => remaster,
            crate::scene::PropSwap::Part => !remaster,
        };
        #[allow(clippy::type_complexity)]
        let unswapped: (Vec<(usize, Mat4)>, Vec<Vec3>, Vec<[f32; 3]>);
        let f = if f.props.iter().any(swapped_out) {
            let keep = |k: usize| f.props.get(k).is_some_and(|p| !swapped_out(p));
            unswapped = (
                f.props.iter().copied().filter(|p| !swapped_out(p)).collect(),
                f.prop_glow.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &g)| g).collect(),
                f.prop_tint.iter().enumerate().filter(|&(k, _)| keep(k)).map(|(_, &t)| t).collect(),
            );
            &Frame { props: &unswapped.0, prop_glow: &unswapped.1, prop_tint: &unswapped.2, ..f.clone() }
        } else {
            f
        };
        let cars = f.cars;
        // CHEAT lemmy / ace (#316), ramlosa / h2o (#317): the cloud ceiling replaces the sky in both modes, so no HDRI dome (its
        // sky ambient, reflections and fog colour go with it)
        let v_hell;
        let ceiling = Ceiling::of(f);
        let v = if ceiling.is_some() {
            v_hell = View { remaster: RemasterView { sky: SkySource::Classic, ..v.remaster }, ..*v };
            &v_hell
        } else {
            v
        };
        // CHEAT tribute to tron (#320, 0x48e964): the original clears the shadow, skid, halo and sprite lists unseen and
        // skips the flares; its fog is always on (black). CLASSIC draws the Glide look (`tron_shade`). REMASTER keeps its
        // own path for the "Neon grid" (`neon_shade`, HDR and bloom, light walls, Goldbridge's dome graded cyan) with
        // everything off that has no Tron codes (water, grass, world fill, generated cars) or would light the black
        // (shadows, SSAO, haze)
        let (v_tron, f_tron);
        let (v, f) = if f.tron {
            let remaster = RemasterView {
                ssao: 0,
                car_shadows: false,
                fog_style: FogStyle::Classic,
                water: false,
                grass: GrassLevel::Off,
                world_fill: false,
                tree_models: false,
                generated_cars: false,
                retro_signs: false,
                local_light: false,
                dynamic_lights: false,
                ..v.remaster
            };
            v_tron = View { shadows: false, halos: false, lens_flares: false, smoke: false, sparks: false, fog: true, remaster, ..*v };
            f_tron = Frame { shadows: &[], skids: &[], sprites: &[], prop_glow: &[], ..f.clone() };
            (&v_tron, &f_tron)
        } else {
            (v, f)
        };
        let aspect = match f.viewport {
            Some(vp) => vp[2] / vp[3].max(1.0),
            None => size.0 as f32 / size.1.max(1) as f32,
        };
        let far = far_distance(s.view_distance, v, cam);
        // DEBUG: the clip distance (fog, halos and lights keep `far`)
        let clip_far = if v.debug.unlimited { UNLIMITED_FAR.max(far) } else { far };
        // the TV camera's zoom (0x40b498) narrows the 90 degree field: tan(fov_x / 2) = 1 / zoom
        // CLASSIC and REMASTER Vert+ (#446, #479, `field_aspect`): the main view only; the mirror, the other viewports, the
        // overlays (the Remaster menus' car previews) and the Cine cameras keep `FOV_X` across
        let field = field_aspect(f.viewport.is_none() && !f.mirror && !f.overlay && !cam.lens_across, aspect);
        let fov = 2.0 * ((v.fov_x.to_radians() / 2.0).tan() / cam.zoom / field).atan();
        let mut proj = if cam.ortho > 0.0 {
            // motorview --ortho-views (#513): parallel rays, `cam.ortho` metres up from the centre (the perspective-only
            // passes are off in its view, `View::for_ortho`)
            let (h, w) = (cam.ortho, cam.ortho * aspect);
            glam::camera::rh::proj::directx::orthographic(-w, w, -h, h, NEAR, clip_far)
        } else {
            glam::camera::rh::proj::directx::perspective(fov, aspect, NEAR, clip_far)
        };
        if f.mirror {
            // flipping x reverses the winding: drawn with `tri_pipe_mirror`
            proj = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * proj;
        }
        // motorview Cine preview (#441, design choice): the lens shifted so the view axis lands on the frame beside the dock,
        // a clip-space translate (x and y by `shift` times w). In `proj_still` too: the passes that read the view by position
        // follow it; the ones with a field of their own add `cam.shift` (sky band, SSAO, volumetric fog). Zero elsewhere.
        if cam.shift != glam::Vec2::ZERO {
            proj = Mat4::from_translation(cam.shift.extend(0.0)) * proj;
        }
        // REMASTER TAA (13-antialiasing 13.4 phase 5): the main view gets a sub-pixel jitter of
        // the output pixel grid, as a clip-space shift (x and y by `jitter` times w). `proj_still`
        // is the unshifted one for everything that reads the view by position.
        let taa = v.mode == RenderMode::Remaster
            && v.remaster.post_aa.kind == PostAaKind::Taa
            && !f.overlay
            && !f.mirror
            && f.viewport.is_none()
            && !(f.wire.on() && s.wire.is_some())
            && target.texture().format() == self.color_format;
        let proj_still = proj;
        let jitter = if taa {
            let n = self.taa_frame.get();
            self.taa_frame.set(n.wrapping_add(1));
            let j = TAA_JITTER[n as usize % TAA_JITTER.len()];
            let o = target.texture().size();
            Mat4::from_translation(Vec3::new(2.0 * j[0] / o.width as f32, -2.0 * j[1] / o.height as f32, 0.0))
        } else {
            Mat4::IDENTITY
        };
        proj = jitter * proj;
        let view = glam::camera::rh::view::look_to_mat4(cam.pos, cam.forward(), cam.up());
        let mut look = sky_look(v, s);
        if f.studio {
            studio_look(&mut look, cam);
        }
        if let Some(c) = ceiling {
            ceiling_look(&mut look, c);
        }
        if f.tron {
            // CHEAT tribute to tron: black sky band and fog (grFogColorValue(0) in 0x48e964)
            (look.sky_top, look.sky_bottom, look.fog_colour, look.horizon_band) = ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]);
        }
        let l = &look;
        // REMASTER fog constants: the F11 / `--fog-tune` override or the track's own (`fog.rs`)
        let mut fog_tune = v.remaster.fog_tune.unwrap_or(l.fog);
        // REMASTER rain (#201): the wet race's haze over the track's (denser, darker, further up the sky)
        if let Some(w) = rain_look(v, s) {
            w.fog(&mut fog_tune);
        }
        // REMASTER time of day, a night track by day (#444 phase 8, `sky_dyn::TimeTune`): its night fog thins out
        if s.night.lift > 0.0 {
            let (tt, w) = (l.time_tune, s.night.lift.clamp(0.0, 1.0));
            let far = 1.0 + (tt.day_fog_far - 1.0) * w;
            (fog_tune.start, fog_tune.full) = (fog_tune.start * far, fog_tune.full * far);
            fog_tune.brightness *= 1.0 + (tt.day_fog_bright - 1.0) * w;
            fog_tune.density *= 1.0 + (tt.day_fog_density - 1.0) * w;
        }
        // REMASTER fog strength option: s x the haze, the distance ramp s times closer (s = 1 is exact)
        let fog_s = v.remaster.fog_strength as f32 / 100.0;
        fog_tune.density *= fog_s;
        fog_tune.start /= fog_s;
        fog_tune.full /= fog_s;
        let v4 = |c: [f32; 3], w: f32| [c[0], c[1], c[2], w];
        // Sky band (0x443a68): when level its top is at h*Horizon - image_height/2
        // (0x6fc304 = trunc(h*Horizon) - h/2, set by 0x443528); it moves with the horizon line
        // as the camera pitches. CLASSIC: the image spans one screen width at 4:3, and the U offset
        // is accumulated per frame, 1 image per 100 degrees of turn (`SKY_U_PER_RAD`), the step
        // taken modulo 180 degrees (0x443d93..0x443e43, 05-formats "Sky") [O]
        // (the lens shift moves the screen's centre by half the shift: y down, the band's U with x)
        let horizon_y = 0.5 + cam.pitch.tan() / (2.0 * (fov / 2.0).tan()) - cam.shift.y * 0.5;
        let fov_x = 2.0 * ((fov / 2.0).tan() * aspect).atan();
        let sky_u = {
            let mut scroll = self.sky_scroll.borrow_mut();
            let k = self.view_now.get();
            if scroll.len() <= k {
                scroll.resize(k + 1, None);
            }
            let u = match scroll[k] {
                // the first frame starts from the camera heading (design choice: the original keeps the offset across races)
                None => (cam.yaw * SKY_U_PER_RAD).rem_euclid(1.0),
                Some((u, heading)) => {
                    let step = (cam.yaw - heading + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::PI) - std::f32::consts::FRAC_PI_2;
                    (u + step * SKY_U_PER_RAD).rem_euclid(1.0)
                }
            };
            // the mirror and overlays share the offset and don't advance it
            if !f.overlay && !f.mirror && f.viewport.is_none() {
                scroll[k] = Some((u, cam.yaw));
            }
            u
        };
        // design choice: the image keeps its shape on wider screens (one image per screen at 4:3)
        // CLASSIC #448 previews (`--sky-lines`, `--sky-stretch`): another line count, or one image per screen width
        let sky_dbg = v.mode == RenderMode::Classic && (v.debug.sky_lines > 0.0 || v.debug.sky_stretch);
        let sky_lines = if v.mode == RenderMode::Classic && v.debug.sky_lines > 0.0 { v.debug.sky_lines } else { SKY_REF_LINES.get() };
        let u_per_screen = match (sky_dbg, v.debug.sky_stretch) {
            (false, _) => aspect * 0.75,
            (true, true) => 1.0,
            (true, false) => aspect * sky_lines / (s.sky_size.0.max(1) as f32),
        };
        let band = s.sky_size.1 as f32 / sky_lines;
        let u_per_screen = if f.mirror { -u_per_screen } else { u_per_screen };
        let sky_geom = [horizon_y - 0.5 + l.horizon - band / 2.0, band, sky_u - cam.shift.x * 0.5 * u_per_screen, u_per_screen];
        let mut g = Globals {
            view_proj: (proj * view).to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            model: Mat4::IDENTITY.to_cols_array_2d(),
            // REMASTER sky dome and sky fog: the directions of the screen pixels
            sky_inv: (proj * view).inverse().to_cols_array_2d(),
            cam_pos: [cam.pos.x, cam.pos.y, cam.pos.z, 1.0 / aspect.max(1e-3)],
            // fog runs from CueStart * view distance to the view distance (0x439e84): CLASSIC shadows and debug lines
            // (`fog_at`); the world and the objects take the D3D depth ramp (#460, #461), the halos fade from 0x4ebf9c
            params: [far * l.fog_start, far, v.brightness, if v.fog { 1.0 } else { 0.0 }],
            fog: v4(l.fog_colour, 1.0),
            ambient: v4(l.object_ambient, 0.0),
            sun: v4(l.sun, l.specular),
            sun_dir: v4(l.sun_dir, 0.0),
            // hologram clip rectangle (shader holo_gain): sky_top.w = corner radius, sky_bottom.w = 1
            sky_top: v4(l.sky_top, f.holo_clip.and_then(|c| c.rect).map_or(1.0, |r| r.1)),
            sky_bottom: v4(l.sky_bottom, f.holo_clip.is_some_and(|c| c.rect.is_some()) as u32 as f32),
            sky_geom: match f.holo_clip {
                Some(c) => match c.rect {
                    Some((h, _)) => [c.centre[0], c.centre[1], h[0], h[1]],
                    None => [c.centre[0], c.centre[1], c.radius, c.chord_y],
                },
                None if s.sky_size.1 == 0 || !v.sky_image => [horizon_y, 0.0, 0.0, 1.0],
                None => sky_geom,
            },
            // REMASTER: w = the per-pixel / clear coat flags. CLASSIC Flat car shading sets nothing: the original's D3D
            // renderer never reads 0x4ebfd8 (#458, #459), so Flat draws as Gouraud
            env: [0.0, 0.0, 0.0, if v.mode == RenderMode::Remaster { v.remaster.shader_flags() } else { 0.0 }],
            // y: DEBUG shading view (`DebugShade`, 0 = off)
            spot_n: [0.0, v.debug.shade as u32 as f32, 0.0, f.holo_road],
            lights: [[0.0; 4]; 2 * MAX_LIGHTS],
            spots: [[0.0; 4]; 4 * MAX_SPOTS],
            myw: [[0.0; 4]; 2 * MAX_MYW],
            lamps: [[0.0; 4]; 2 * MAX_LAMPS],
            lamp_n: [0.0; 4],
            lamp_aim: [[0.0; 4]; MAX_LAMPS],
            water: [[0.0; 4]; WATER_ROWS * MAX_WATER],
            grass: [[0.0; 4]; GRASS_ROWS * MAX_GRASS],
            grass_cars: [[0.0; 4]; 3 * MAX_GRASS_CARS],
            // z: REMASTER Ultra, the shells hand over to the blades near the camera; w: pixels per
            // metre at 1 m depth (the blades' pixel floor, grass.wgsl `BLADE_MIN_PX`)
            grass_n: [0.0, s.grass_edge.map_or(0.0, |e| e.1), v.grass_blades() as u32 as f32, proj_still.y_axis.y * f.viewport.map_or(size.1 as f32, |vp| vp[3]) * 0.5],
            grass_map: s.grass_edge.map_or([0.0; 4], |e| e.0),
            sky_sh: sky_sh(v, s, l),
            // x: the lighting of lit objects (Local light); w: the probe volume for the rain's shelter, the car shadow on
            // the world, lightning and particle light (#641), also in a wet race or with the world's sun shadows (#668) with the option off; 0 = off, both fade in
            local: if s.local.origin.is_some() && probes_wanted(v, s) {
                let fade = local_fade(v, s);
                if v.local_light() { [fade, v.remaster.local_tune.bounce, v.remaster.local_tune.occlusion, fade] } else { [0.0, 0.0, 0.0, fade] }
            } else {
                [0.0; 4]
            },
            local_box: s.local.origin.map_or([0.0; 4], |o| [o[0] as f32, o[1] as f32, o[2] as f32, 0.0]),
            holo_rects: f.holo_clip.map_or([[0.0; 4]; HOLO_RECTS], |c| c.rects.map(|(c, h)| [c[0], c[1], h[0], h[1]])),
            holo_n: f.holo_clip.map_or([0.0; 4], |c| [c.rects_r, c.rects_n.min(HOLO_RECTS) as f32, 0.0, 0.0]),
            paint: [[0.0; 4]; 6],
            gain: [v.brightness, v.brightness, v.brightness, 0.0],
            hell: [[0.0; 4]; 16],
            tron: [0.0; 4],
            flash: [0.0; 4],
            flash_col: [0.0; 4],
            obj_bright: [s.object_scale[0], s.object_scale[1], s.object_scale[2], 0.0],
            water_t: [self.clock_pin.get().unwrap_or_else(|| self.water_clock.elapsed().as_secs_f32()), 0.0, 0.0, 0.0],
            // hologram clip (shader holo_gain): z = 1 keep inside, 2 keep outside, 3 frosted; w = gain
            myw_n: f.holo_clip.map_or([0.0; 4], |c| [0.0, 0.0, c.mode(), c.gain]),
            // REMASTER fog: density per metre from the optical depth per 100 m
            fog2: [fog_tune.density / 100.0, l.ground_y, 1.0 / fog_tune.height.max(1.0), fog_tune.glow * (1.0 - s.night.amount)],
            // y/z: sky dome turn (rad), exposure (scale; 0 = no dome in this view)
            fog3: [
                fog_tune.anisotropy.clamp(0.0, 0.95),
                dome_sun(v, s).map_or(0.0, |d| dome_turn_scale(v, s, &d).0),
                dome_sun(v, s).map_or(0.0, |d| dome_turn_scale(v, s, &d).1),
                0.0,
            ],
            fog4: v4(fog_colour(v, s, l, &fog_tune), fog_tune.sky_haze),
            fog5: [fog_tune.start, fog_tune.full.max(fog_tune.start + 1.0), fog_tune.opacity.clamp(0.0, 1.0), fog_tune.curve.max(0.1)],
            clouds: [[0.0; 4]; CLOUD_ROWS * MAX_CLOUDS],
            cloud_n: [0.0; 4],
            wheel_tex: NO_WHEEL_TEX,
            holo_tint: [0.0; 4],
            glenz: [0.0; 4],
            glenz_eye: [0.0; 4],
            sky_sun: dynamic_sun(v, s).unwrap_or([0.0; 4]),
            sky_cu: [[0.0; 4]; 3],
            sky_shade: [[0.0; 4]; 2],
            sky_moon: [[0.0; 4]; 4],
            sky_star: [[0.0; 4]; 5],
            weather: [0.0; 4],
            rain: [[0.0; 4]; 2],
            film: [0.0; 4],
            car_fx: [0.0; 4],
            car_frame: [0.0; 4],
            wet_look: [0.0; 4],
            car_bead: [0.0; 4],
            split: [WORLD_GAIN_SKY.get(), WORLD_GAIN_SUN.get(), WORLD_GAIN_LAMP.get(), 0.0],
            storm: [0.0; 4],
            // (on only for a world with shares: the Ultra blades cannot tell, `fs_blade`)
            wlight: [if s.tris_split.is_some() { WORLD_LIGHT_LINEAR.get().round().clamp(0.0, 1.0) } else { 0.0 }, WORLD_TINT.get().clamp(0.0, 1.0), LAMP_SHADOW_SHARE.get().max(0.0), WORLD_LIGHT_GAIN.get().max(0.0)],
            wbal: [s.tint_bal[0], s.tint_bal[1], s.tint_bal[2], WORLD_PROP_GAIN.get().max(0.0)],
            pools: [[0.0; 4]; 2 * MAX_POOLS],
            pool_n: [0.0; 4],
            pool_c: [0.0; 4],
            night: [0.0; 4],
            night_sky: night_sky(v, s).unwrap_or([0.0; 4]),
            day: [0.0; 4],
            day_sun: [0.0; 4],
            day_sky: [0.0; 4],
            glass: [[0.0; 4]; GLASS_ROWS * MAX_GLASS],
            glass_n: [0.0; 4],
            glass_probe: [0.0; 4],
            covers: [[0.0; 4]; COVER_ROWS * MAX_COVERS],
            cover_n: [0.0; 4],
            fade: [0.0; 4],
            rt_cars: [[0.0; 4]; RT_CARS],
            rt_car_n: [0.0; 4],
            rt_tune: [v.remaster.rt_softness as f32 / 100.0, v.remaster.rt_refl_distance as f32 / 400.0, 0.0, 0.0],
        };
        // REMASTER cover boxes (#649): fill pieces, so only with the world fill; none = the automatic shelter test as before
        if v.world_fill() && !s.covers.is_empty() {
            let (rows, n) = pack_covers(&s.covers, cam.pos, far);
            (g.covers, g.cover_n) = (rows, [n as f32, crate::procgen::fill::COVER_EDGE.get().max(0.0), 0.0, 0.0]);
        }
        // REMASTER clouds (#470): only the Remaster fog reads them (shader `cloud_tau`); the fog strength scales them
        if v.mode == RenderMode::Remaster && !s.clouds.is_empty() {
            let (rows, n) = pack_clouds(&s.clouds, cam.pos, far, fog_s);
            (g.clouds, g.cloud_n[0]) = (rows, n as f32);
        }
        if let Some(c) = ceiling {
            ceiling_globals(&mut g, c, cam, v, f.mirror, aspect / field);
        }
        if f.tron {
            g.env[3] = (g.env[3] as u32 | TRON_FLAG) as f32;
            // REMASTER Neon grid: the graded dome is a backdrop only, it lights nothing
            if v.mode == RenderMode::Remaster {
                g.sky_sh = [[0.0; 4]; 9];
            }
        }
        // REMASTER menu car preview: no sky ambient, probes or fog of the garage track, only the studio's light
        if f.studio {
            (g.sky_sh, g.local, g.params[3], g.fog2[0], g.cloud_n[0]) = ([[0.0; 4]; 9], [0.0; 4], 0.0, 0.0, 0.0);
        }
        // REMASTER glass curtain walls (#626): the styles, and on only with the atlas loaded
        if let (true, Some(layer)) = (v.glass(), s.glass_layer) {
            for (k, p) in s.glass_params.iter().enumerate().take(MAX_GLASS) {
                g.glass[GLASS_ROWS * k..GLASS_ROWS * (k + 1)].copy_from_slice(p);
            }
            g.glass_n = [1.0, layer as f32, 0.0, 0.0];
            // the probe the cube is drawn at below (the same filter)
            if let Some((c, _)) = f.env_probe.as_ref().filter(|_| v.enhanced() && !(f.wire.on() && s.wire.is_some())) {
                g.glass_probe = [c.x, c.y, c.z, 1.0];
            }
        }
        for (b, p) in s.water_params.iter().enumerate().take(MAX_WATER) {
            g.water[WATER_ROWS * b..WATER_ROWS * (b + 1)].copy_from_slice(p);
            // REMASTER FFT waves (#682): row 6 z = 1 / the body's FFT tile (water.wgsl `water_eval`)
            if let Some(w) = crate::ocean_fft::Waves::of(p) {
                g.water[WATER_ROWS * b + 6][2] = 1.0 / w.tile();
            }
        }
        // REMASTER grass: the level scales each body's shells and reach, the range option the
        // shells' and the blades' reach (the blade hand-off and LOD follow from these rows)
        let range = v.remaster.grass_range as f32 / 100.0;
        for (b, p) in s.grass_params.iter().enumerate().take(MAX_GRASS) {
            let mut p = *p;
            p[0][3] = grass_shells(p[0][3], v.grass()) as f32;
            p[1][0] *= v.grass().factor() * range;
            p[4][2] *= range;
            g.grass[GRASS_ROWS * b..GRASS_ROWS * (b + 1)].copy_from_slice(&p);
        }
        // REMASTER grass: the car bodies in view (and the hidden followed car) press the blades
        // (grass.wgsl `grass_press`); the nearest first when more than fit
        if !s.grass_params.is_empty() && v.grass() != GrassLevel::Off {
            let mut bodies: Vec<&(usize, Mat4)> = f.cars.iter().chain(f.light_cars).filter(|(m, _)| m.is_multiple_of(CAR_MESHES)).collect();
            bodies.sort_by(|a, b| a.1.w_axis.truncate().distance(cam.pos).total_cmp(&b.1.w_axis.truncate().distance(cam.pos)));
            for (k, (mesh, m)) in bodies.iter().take(MAX_GRASS_CARS).enumerate() {
                let motion = f.car_motion.get(mesh / CAR_MESHES).copied().unwrap_or(CarMotion { vel: Vec3::ZERO, half: GRASS_CAR_HALF });
                let pos = m.w_axis.truncate();
                let fwd = -m.z_axis.truncate().normalize_or_zero();
                g.grass_cars[3 * k] = [pos.x, pos.y, pos.z, motion.half[0]];
                g.grass_cars[3 * k + 1] = [fwd.x, fwd.z, motion.half[1], 0.0];
                g.grass_cars[3 * k + 2] = [motion.vel.x, motion.vel.z, 0.0, 0.0];
                g.grass_n[0] = (k + 1) as f32;
            }
        }
        // MYW point lights of the scene objects: the lists of the cells they stand in, the
        // lights nearest the camera first. APPROX: one list for all of them, the origin is the
        // vertex (the original takes each object's own cell and origin, 0x439134).
        if !f.overlay {
            let pl = &s.point_lights;
            let mut idx: Vec<u16> = f.props.iter().filter(|(_, m)| (m.w_axis.truncate() - cam.pos).length() <= clip_far + 50.0).flat_map(|(_, m)| pl.at(m.w_axis.truncate()).iter().copied()).collect();
            idx.sort_by(|&a, &b| pl.lights[a as usize].pos.distance(cam.pos).total_cmp(&pl.lights[b as usize].pos.distance(cam.pos)));
            idx.dedup();
            set_myw(&mut g, pl, &idx, false, s.myw_off(v.world_fill()));
        }
        // REMASTER: dynamic lights
        if v.dynamic_lights() {
            if !f.overlay && !f.mirror && f.viewport.is_none() {
                self.spot_update(s, f, cam.pos, v);
            }
            dynamic_lights(&mut g, s, f, cam.pos, far, v.generated_cars(), &v.remaster.car_lights, &self.head_alloc.borrow());
            street_lamps(&mut g, s, v.world_fill(), cam.pos, far, &v.remaster.lamp_lights, &self.spot_alloc.borrow());
        }
        // REMASTER street-lamp pools (#444 phase 4 stage C): the world's baked lamp pools per pixel near this view's camera
        if v.mode == RenderMode::Remaster && !f.overlay {
            let t = g.water_t[0];
            world_pools(&mut g, s, v.world_fill(), cam.pos, t);
        }
        // the flashlight: a torch at the camera, for dark tracks (not in the mirror, the overlay or a viewport)
        if v.debug.flashlight && !f.overlay && !f.mirror && f.viewport.is_none() {
            let fw = cam.forward();
            g.flash = [fw.x, fw.y, fw.z, FLASH_COS_OUTER.get()];
            g.flash_col = [FLASH_COLOUR[0], FLASH_COLOUR[1], FLASH_COLOUR[2], FLASH_RANGE.get()];
        }
        let wire = f.wire.on() && s.wire.is_some();
        // CLASSIC Glenz (#549, 3.1 flag 0x749f30): the Reflection and Phong map layers when it draws (not the menu car,
        // whose studio look has no env layer, nor the wireframe or the Tron look)
        let glenz = (v.mode != RenderMode::Remaster && v.car_shading == CarShading::Glenz && !wire && !f.studio && !f.tron).then_some(s.look.glenz_layers).flatten();
        // scene objects: one lit, world-space buffer (they are small: under 1000 vertices per
        // mesh, a few hundred instances)
        let mut prop_v = Vec::new();
        // CLASSIC: each object's own light record (origin and the lights of its cell, 0x439134) and
        // the record of every vertex
        let own_lights = v.mode != RenderMode::Remaster && !wire && !f.overlay;
        let (mut prop_rec, mut prop_rec_of): (Vec<[f32; 4]>, Vec<u32>) = (Vec::new(), Vec::new());
        for (pi, &(mesh, m)) in f.props.iter().enumerate() {
            let Some(src) = s.props.get(mesh) else { continue };
            if (m.w_axis.truncate() - cam.pos).length() > clip_far + 50.0 {
                continue;
            }
            if own_lights {
                let origin = m.w_axis.truncate();
                let cell = s.point_lights.at(origin);
                let cell = &cell[..cell.len().min(PROP_REC_LIGHTS)];
                prop_rec_of.extend(std::iter::repeat_n((prop_rec.len() / PROP_REC) as u32, src.len()));
                prop_rec.push([origin.x, origin.y, origin.z, cell.len() as f32]);
                for k in 0..PROP_REC_LIGHTS {
                    prop_rec.extend(cell.get(k).map_or([[0.0; 4]; 2], |&i| myw_rows(&s.point_lights.lights[i as usize])));
                }
                // CLASSIC the centreline tint of the object (0x425ae0 -> obj +0xb8, applied by 0x439134)
                let t = f.prop_tint.get(pi).copied().unwrap_or([1.0; 3]);
                prop_rec.push([t[0], t[1], t[2], 0.0]);
            }
            // CLASSIC Glenz: the env polygons' Reflection map UV, traced in the object's own frame (`glenz_uv`, odometer
            // 0: 3.1 updates it for cars only); the camera there is the eye
            let eye = glenz.map(|_| m.inverse().transform_point3(cam.pos) * MYO_AXES);
            prop_v.extend(src.iter().map(|v| Vertex {
                pos: m.transform_point3(Vec3::from(v.pos)).into(),
                normal: m.transform_vector3(Vec3::from(v.normal)).normalize_or_zero().into(),
                uv: match eye {
                    Some(e) if v.env > 8.5 && v.env < 9.5 => glenz_uv(Vec3::from(v.pos) * MYO_AXES, Vec3::from(v.normal) * MYO_AXES, e, 0.0),
                    _ => v.uv,
                },
                ..*v
            }));
        }
        let prop_v = if wire { wire::flat_edges(&prop_v, WIRE_PROP) } else { prop_v };
        let own_lights = own_lights && prop_rec.len() <= PROP_RECS * PROP_REC && prop_rec_of.len() <= PROP_VERTS && !prop_rec_of.is_empty();
        if own_lights {
            self.queue.write_buffer(&self.prop_lights, 0, bytemuck::cast_slice(&prop_rec));
            self.queue.write_buffer(&self.prop_of, 0, bytemuck::cast_slice(&prop_rec_of));
        }
        let debug_buf = |v: &[Vertex]| {
            (!v.is_empty()).then(|| self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("debug lines"), contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::VERTEX }))
        };
        let (debug_lines, debug_xray, debug_tris) = (debug_buf(f.debug_lines), debug_buf(f.debug_xray), debug_buf(f.debug_xray_tris));
        let props = (!prop_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("props"),
                contents: bytemuck::cast_slice(&prop_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // REMASTER: which generated cars are far enough for their original model; every pass below reads it. #703: a window
        // wider than 16:9 switches where a 16:9 one of its height does (its pixels per metre; Vert+ only widens the field)
        self.far_cars(cars, cam, v, f, (size.0 as f32).min(size.1 as f32 * 16.0 / 9.0));
        // #718 phase 2: the cars mostly dithered away (every caster and the velocity pass below read it)
        self.fade_mask.set(f.car_fade.iter().take(64).enumerate().filter(|&(_, &a)| a > FADE_NO_CAST).fold(0, |m, (k, _)| m | 1 << k));
        // REMASTER Dynamic sky clouds (#439 phase 2): march this frame's share of the cloud map (a whole layer on a cut
        // or the first frame) and compose a finished layer into the capture, before the probe below samples it. Only a
        // main view moves the map on; the mirror and the viewports read it with their own camera's parallax.
        if let Some((cu, time)) = self.sky_step(s, v, cam.pos, g.water_t[0], !f.overlay && !f.mirror && f.viewport.is_none() && !f.hologram) {
            g.sky_cu = cu.dome_rows(cam.pos, time);
            // phase 3: the clouds' shadow on the scene's light (marched by a main view in `step`)
            g.sky_shade = cu.shade_rows();
            // #630: the moon's size on this view's pixels (the vertical field of view over the target's height)
            let px_per_rad = proj_still.y_axis.y * 0.5 * target.texture().size().height as f32;
            if let Some(mut rows) = s.sky_moon {
                rows[1][3] = 2.0 * rows[0][3].asin() * px_per_rad;
                g.sky_moon = rows;
            }
            // #630 phase 3: the stars' twinkle clock and this view's pixels
            if let Some(mut rows) = s.sky_star {
                let size = target.texture().size();
                (rows[4][0], rows[4][2], rows[4][3]) = (time, size.width as f32 * 0.5, size.height as f32 * 0.5);
                g.sky_star = rows;
            }
        }
        // the probe is drawn (and submitted) before this view's uniforms are written
        let probe = f.env_probe.as_ref().filter(|_| v.enhanced() && !wire);
        if let Some((centre, skip)) = probe {
            self.draw_probe(s, g, v, f, *centre, skip, props.as_ref().map(|b| (b, prop_v.len() as u32)), far);
        }
        // REMASTER: the full view in linear light into the HDR target (the probe, mirror and
        // overlays stay in gamma space: they draw into 8-bit targets)
        let tex = target.texture();
        let main = !f.overlay && !f.mirror && f.viewport.is_none();
        let remaster = v.mode == RenderMode::Remaster;
        // CLASSIC car detail levels of the main list and the ghost's (one screen width for every view, the
        // mirror's too: the original's `0x4ec18c`); the garage and the wireframe keep OBJ0
        let lods = !remaster && !wire && !f.overlay;
        // CLASSIC Vert+ (#446): the switch distances stay those of a 4:3 field at the same pixels per metre, so the width
        // that counts is the 4:3 field's (`field` < `aspect` only for a window wider than 4:3)
        let width = if field < aspect { size.1 as f32 * field } else { size.0 as f32 };
        let floor = f.cheat_level.unwrap_or(0);
        let car_lv = lods.then(|| car_levels(cars, cam, v.car_detail, width, floor));
        let ghost_lv = lods.then(|| car_levels(f.ghost_cars, cam, v.car_detail, width, floor));
        let ViewFx { vblur, ssao, water_fx, wet_fx, glass_fx, glass_see, rain, dof, lens_fx, post, render, motion, keep_depth, hdr, fogvol, post_aa } =
            self.view_fx(v, s, FxIn { main, wire, hologram: f.hologram, dof: f.dof.is_some(), lens: !f.lens.is_empty(), taa }, tex.size(), tex.format());
        // REMASTER rain streaks (#201 phase 3): the main view of a wet race, not the mirror
        let rain_fx = rain_look(v, s).filter(|w| main && remaster && !wire && !f.hologram && !s.tron && !v.debug.hide_rain && w.intensity > 0.0);
        // REMASTER car shadows: the sun's depth map of this frame's cars (the rear mirror reuses
        // it); the Classic projected shadows are not sent in this case (`View::car_shadows`)
        let real_shadows = v.car_shadows() && !wire && !f.overlay;
        // REMASTER: dim tracks cast straight down (OVERHEAD_DARKNESS)
        let overhead = s.night.amount > OVERHEAD_DARKNESS.get();
        if main {
            let sun = if overhead { Vec3::Y } else { Vec3::from(l.sun_dir) };
            self.shadow_ready.set(real_shadows && self.draw_shadow_map(enc, s, cars, cam.pos, (sun, overhead), v.generated_cars()));
        }
        if real_shadows && (main || f.mirror) && self.shadow_ready.get() {
            g.env[3] = (g.env[3] as u32 | SHADOW_FLAG) as f32;
        }
        // REMASTER ray tracing (#625): this frame's traced scene (rt.rs: the pool and the BLASes on first use, the TLAS
        // from this frame's cars and scene objects), for the main view while something traces: the RT paint reflections
        // (phase 2) and the `rt-*` debug views. The mirror, the viewports, the probe, the garage and the hologram draw with
        // the pipelines that do not trace. None without ray tracing (`rt_frame`), so nothing below changes then.
        // (phase 4: the RT sun shadows only where the car map is drawn in its sun mode, so with Shadows Real, a sun over the
        // horizon and not in the overhead mode of the dark tracks, whose map stands for the lamps)
        let rt_shadows = real_shadows && v.remaster.traced_sun_shadows() && self.shadow_ready.get() && !overhead;
        // (phase 5: the lamps' and car lights' shadows, with Light shadows on and lights in this view's lists; no car map
        // needed, so also on the dark tracks' night)
        let rt_lights = remaster && v.remaster.traced_lamp_shadows() && v.dynamic_lights() && v.remaster.light_shadows != LightShadows::Off && !f.overlay;
        let rt_spots = rt_lights && g.spot_n[0] > 0.5;
        let rt_lamps = rt_lights && v.remaster.light_shadows == LightShadows::All && g.lamp_n[0] > 0.5;
        // (#742: the traced ambient occlusion, the SSAO's first pass; it needs the scene but not the meshes' traced
        // pipelines, `rt_mesh`, so the main pass draws as without it)
        let rt_mesh = v.debug.shade.is_rt() || v.remaster.traced_reflections() || rt_shadows || rt_spots || rt_lamps;
        let rt_ao = ssao && v.remaster.traced_ao();
        let rt_bind = (main && remaster && (rt_mesh || rt_ao) && !wire && !f.hologram && !f.studio).then(|| self.rt_frame(enc, s, v, f, cars, cam.pos, clip_far)).flatten();
        if rt_bind.is_some() && v.remaster.traced_reflections() {
            g.env[3] = (g.env[3] as u32 | RT_REFL_FLAG) as f32;
        }
        if rt_bind.is_some() && rt_shadows {
            g.env[3] = (g.env[3] as u32 | RT_SHADOW_FLAG) as f32;
        }
        if rt_bind.is_some() && rt_spots {
            g.env[3] = (g.env[3] as u32 | RT_LIGHT_FLAG) as f32;
        }
        if rt_bind.is_some() && (rt_spots || rt_lamps) {
            // (the car bodies of the traced scene, nearest the camera first: `rt_frame` takes the same `cars`)
            let mut bodies: Vec<(usize, Vec3)> = cars.iter().take(MAX_CARS).filter(|(m, _)| m.is_multiple_of(CAR_MESHES)).map(|(m, x)| (m / CAR_MESHES, x.w_axis.truncate())).collect();
            bodies.sort_by(|a, b| a.1.distance_squared(cam.pos).total_cmp(&b.1.distance_squared(cam.pos)));
            for (k, (slot, c)) in bodies.iter().take(RT_CARS).enumerate() {
                g.rt_cars[k] = c.extend(*slot as f32).into();
            }
            g.rt_car_n[0] = bodies.len().min(RT_CARS) as f32;
            if rt_lamps {
                g.env[3] = (g.env[3] as u32 | RT_LAMP_FLAG) as f32;
                let centres: Vec<Vec3> = bodies.iter().map(|b| b.1).collect();
                lamp_cast_marks(&mut g, &centres, cam.pos, &v.remaster.lamp_lights);
            }
        }
        if rt_bind.is_some() && (rt_shadows || rt_spots || rt_lamps) {
            // (the shadow rays' jitter follows TAA's: `taa_frame` is 1 + this frame's jitter index; kept small to stay exact)
            g.fade[1] = if taa { (self.taa_frame.get() % 65536) as f32 } else { 0.0 };
        }
        // REMASTER world sun shadows (#444 phase 6): the world seen from the live sun in cascades round this view (the rear
        // mirror reuses them); not in the overhead mode of the dark tracks (no sun), nor in the garage or a hologram
        if main {
            let on = real_shadows && remaster && world_shadows_wanted(v, s) && !f.hologram && !f.studio && !f.tron;
            // (#625 phase 6: no car layers while the sun's car shadows are traced; the grass and the mirror take the car map's)
            let layer_cars: &[(usize, Mat4)] = if rt_bind.is_some() && rt_shadows { &[] } else { cars };
            self.cascade_ready.set(on && self.draw_cascades(enc, s, v, (layer_cars, v.generated_cars()), props.as_ref().map(|b| (b, prop_v.len() as u32)), (proj_still * view).inverse(), cam.forward(), cam.pos, far, Vec3::from(l.sun_dir)));
        }
        if real_shadows && (main || f.mirror) && self.cascade_ready.get() {
            g.env[3] = (g.env[3] as u32 | CASCADE_FLAG) as f32;
            // REMASTER unshade (#691 phase B): the blades' weight, as `CascadeU::r.x` × `CascadeU::p.x`
            g.split[3] = WORLD_UNSHADE.get().clamp(0.0, 1.0) * cascade_sun_fade(Vec3::from(l.sun_dir));
        }
        // REMASTER lamp shadows: this frame's maps of the street lamps (the mirror reuses them)
        if main {
            self.spot_size.set(v.remaster.shadow_quality.atlas());
            self.spot_ready.set(v.dynamic_lights() && !wire && !f.overlay && self.draw_spot_shadows(enc, s, f, v.generated_cars(), &v.remaster.lamp_lights, v.remaster.shadow_quality));
        }
        if remaster && (main || f.mirror) && self.spot_ready.get() {
            g.env[3] = (g.env[3] as u32 | SPOT_FLAG) as f32;
        }
        // REMASTER volumetric fog sun shafts: the world seen from the sun (the froxel injection reads it)
        let shafts = (fogvol && !v.debug.hide_shafts && (g.fog2[3] > 0.0 || fog_tune.shafts > 0.0))
            .then(|| self.draw_shaft_map(enc, s, v, cars, props.as_ref().map(|b| (b, prop_v.len() as u32)), (proj_still * view).inverse(), cam.forward(), cam.pos, far.min(SHAFT_RANGE.get()), Vec3::from(l.sun_dir), v.generated_cars()))
            .flatten();
        // REMASTER: with bloom, smooth halos shrink to a hot core and the bloom spreads it
        let halo_bloom = hdr && v.remaster.halo_bloom();
        if hdr {
            g.env[3] = (g.env[3] as u32 | LINEAR_FLAG | if halo_bloom { HALO_BLOOM_FLAG } else { 0 }) as f32;
        }
        if fogvol {
            g.env[3] = (g.env[3] as u32 | VOLFOG_FLAG) as f32;
        }
        // REMASTER Neon grid (#320): the edge width in pixels of the target the scene is drawn into
        if f.tron {
            g.tron[0] = 0.5 * NEON_EDGE_PX.get() * render.height as f32 / NEON_REF_H.get().max(1.0);
        }
        let halo_size = if halo_bloom { REMASTER_HALO_SIZE.get() } else { HALO_SIZE.get() };
        // the starburst keeps its size and strength with and without bloom
        let burst = if remaster && main && v.remaster.smooth_halos { HALO_BURST_SIZE.get() * REMASTER_HALO_SIZE.get() / halo_size } else { 0.0 };
        let spin = HALO_SPIN.get();
        // Enhanced needs this frame's cube: views without a probe of their own (the menu car)
        // fall back to Reflection, the rear mirror reuses the main view's
        // (CLASSIC: Reflection is the sphere-mapped env layer, Gouraud none)
        // REMASTER menu car preview: the studio cube (Enhanced) or none, never the garage track's env layer
        let studio_cube = f.studio && v.enhanced() && !wire;
        if studio_cube {
            self.draw_studio_cube();
        }
        (g.env[0], g.env[1]) = match (v.enhanced(), v.car_shading, l.env_layer) {
            (true, _, _) if probe.is_some() || f.mirror || studio_cube => (2.0, 0.0),
            _ if f.studio => (0.0, 0.0),
            // (Glenz draws Reflection's env polygons, in two passes in Classic; Remaster draws it as Reflection)
            (true, _, Some(e)) => (1.0, e as f32),
            (_, c, Some(e)) if c.reflects() => (1.0, e as f32),
            _ => (0.0, 0.0),
        };
        // CLASSIC: the env-mapped scene objects (`PROP_ENV`) read the layer whatever the car shading
        if let Some(e) = l.env_layer {
            g.env[1] = e as f32;
        }
        // REMASTER water: the scene copy is there (y: 1, 2 = with screen-space reflections), and
        // the views' depth range
        let copy = if water_fx || wet_fx { 1.0 + v.water_ssr() as u32 as f32 } else { 0.0 };
        g.water_t[1..].copy_from_slice(&[copy, NEAR, clip_far]);
        // REMASTER FFT waves (#682, ocean_fft.rs): the oceans' waves at the water clock, before any draw of this view reads
        // them (the first view of a moment runs it, the others find it done)
        if remaster && v.water() && s.water.is_some() {
            self.water_gpu().parts.ocean.update(&self.device, &self.queue, enc, &s.water_params[..s.water_params.len().min(MAX_WATER)], g.water_t[0]);
        }
        // REMASTER rain (#201 phase 2): the wet road's look (every view of a wet race: the mirror draws it too)
        if let Some(w) = rain {
            // (w: the lap the wet road's road coordinates span, #201 phase 4e; 0 = none)
            g.weather = [w.wet.clamp(0.0, 1.0), w.puddles.clamp(0.0, 1.0), w.intensity.clamp(0.0, 1.0), s.wet_lap];
            g.wet_look = [WET_ROUGH.get(), WET_PUDDLE_ROUGH.get(), WET_SPEC.get(), WET_F0.get()];
            // REMASTER rain (#201 phase 4): the tyre film, brought up to date by the main view; the mirror reads it as it is
            g.film = if wet_fx { self.film_pass(enc, f, cam) } else { self.film_map() };
        }
        // REMASTER rain lightning (#201 phase 7, `lightning.rs`): the flash of this moment in a wet race's storm (the rate is the
        // weather look's: 0 in light rain). `g.gain.w` carries it to the shaders (the sky, the ambient, the world, the rain), the
        // haze takes it here, the exposure and the bolt below. Classic and dry races have none.
        let flash = f.storm.zip(rain_look(v, s)).filter(|_| remaster && !wire && !f.hologram && !s.tron).and_then(|(c, w)| c.storm(w.lightning).flash_at(c.t));
        if let Some(fl) = flash {
            g.gain[3] = fl.light;
            let k = 1.0 + crate::lightning::LIGHTNING_HAZE.get() * fl.light;
            g.fog4[..3].iter_mut().for_each(|c| *c *= k);
        }
        // REMASTER storm light (#444 phase 3 stage B, `storm_light`): the weather's gains on the world's shares, the car
        // shadow's fade and the clouds on the sun share; the probes' bounce follows the gains (`split_mean_gain`, also for
        // the F11 gains of a dry race). Dry, Classic and without shares nothing here changes.
        if let Some(st) = storm_light(v, s).filter(|_| !wire && !f.hologram && !f.studio) {
            for (k, w) in g.split.iter_mut().zip(st.split) {
                *k *= w;
            }
            g.storm = [1.0, st.shadow, st.cloud, 0.0];
        }
        // REMASTER rain (#639, `rain_shadow_take`): no sun shadows behind the overcast (also a world without shares)
        if !wire && !f.hologram && !f.studio {
            g.storm[3] = rain_shadow_take(v, s);
        }
        // REMASTER night versions (#444 phase 5, `night_light`): a night darker than the track's own dims the world's shares
        // and tints them; at the track's own night nothing here changes
        // REMASTER time of day (#444 phase 7, `day_light`): a placed sun's light on the world's shares, with the night's
        if !wire && !f.hologram && !f.studio {
            let night = night_light(v, s);
            let day = day_light(v, s);
            if let Some(k) = world_gains(v, s) {
                for (x, w) in g.split.iter_mut().zip(k) {
                    *x *= w;
                }
            }
            if let Some((_, tint)) = night {
                g.night = tint;
            }
            if let Some((_, d)) = day {
                g.day = d;
            }
            g.day[3] = 1.0 - overhead_fade(s.night);
            // REMASTER time of day, night tracks by day (#444 phase 7 stage D, `day_world`): the scenery's sun and sky
            if let Some((sun, sky)) = day_world(v, s) {
                (g.day_sun, g.day_sky) = (sun, sky);
            }
        }
        if g.local[1] > 0.0 && g.split[..3] != [1.0; 3] {
            g.local[1] *= split_mean_gain(s.split_mean, [g.split[0], g.split[1], g.split[2]]);
        }
        // REMASTER rain (#201 phases 3, 4b): the main view's camera velocity, which the rain and spray streaks are drawn
        // relative to: from its move since the last frame (none on a cut or a repeated frame), or with the clock pinned (a
        // headless shot has no frame before it) the frame's own `cam_vel`
        let wet_main = main && remaster && !wire && !f.hologram && !s.tron && rain_look(v, s).is_some();
        let mut cam_vel = Vec3::ZERO;
        if wet_main {
            let t = g.water_t[0];
            cam_vel = match self.rain_cam.get() {
                _ if self.clock_pin.get().is_some() => f.cam_vel.unwrap_or(Vec3::ZERO),
                Some((p, t0, v0)) if t > t0 && t - t0 < 0.25 => v0.lerp((cam.pos - p) / (t - t0), 0.5).clamp_length_max(150.0),
                Some((_, t0, v0)) if t == t0 => v0,
                _ => Vec3::ZERO,
            };
            self.rain_cam.set(Some((cam.pos, t, cam_vel)));
        }
        // REMASTER rain streaks (#201 phase 3): the drops' fall (down, and sideways with the clouds' wind), the exposure and
        // the camera's velocity
        let mut rain_n = 0;
        if let Some(w) = rain_fx {
            let wind = w.sky(&v.remaster.sky_recipe.unwrap_or(l.sky)).wind;
            let drift = RAIN_DRIFT.get().max(0.0);
            g.rain = [[wind[0] * drift, -RAIN_FALL.get().max(0.1), wind[1] * drift, RAIN_SHUTTER.get().max(0.0)], [cam_vel.x, cam_vel.y, cam_vel.z, 0.0]];
            rain_n = (RAIN_COUNT.get().max(0.0) * w.intensity.clamp(0.0, 1.0)).round() as u32;
        }
        // REMASTER volumetric fog: the volume's far distance, for the surface's lookup (the volume's depth
        // range is `far`, not the clip plane, in motorview's unlimited mode)
        if fogvol {
            g.fog3[3] = far;
        }
        // REMASTER see-through glass (#694 phase 2, shader `glass_hole`): this view draws the see-through panes in the glass
        // pass, so its opaque pass leaves them out; w: with the screen-space reflections (Glass = SSR)
        // (#739: not when the panes trace their reflections, `rt_see_pipes`)
        let see_rt = glass_see && rt_mesh && rt_bind.is_some() && self.rt.as_ref().is_some_and(|r| r.see_layouts.is_some());
        if glass_see {
            (g.glass_n[2], g.glass_n[3]) = (1.0, (v.glass_ssr() && !(see_rt && v.remaster.traced_reflections())) as u8 as f32);
        }
        self.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&g));
        g.ambient[3] = 1.0;
        // CLASSIC: 2 = the scene objects read their own light records (set_myw below resets it)
        if own_lights {
            g.myw_n[1] = 2.0;
        }
        // CLASSIC Glenz: the objects and cars read the maps (their UVs come in the vertex `uv`, their odometer is 0)
        if let Some([r, p]) = glenz {
            g.glenz = [r as f32, p as f32, 0.0, 1.0];
        }
        self.queue.write_buffer(&self.prop_uniform, 0, bytemuck::bytes_of(&g));
        let (amb0, sun0) = (g.ambient, g.sun);
        for (slot, &(mesh, m)) in cars.iter().enumerate().take(MAX_CARS) {
            g.model = m.to_cols_array_2d();
            g.spot_n[2] = wheel_spin(f, mesh);
            g.wheel_tex = wheel_tex(f, s, mesh);
            // CLASSIC: the car's centreline tint multiplies its ambient and sun light, the wheels share
            // it (0x439134: ObjectAmbient and the sun colour x object +0xb8..0xc0)
            let t = if remaster { [1.0; 3] } else { f.car_tint.get(mesh / CAR_MESHES).copied().unwrap_or([1.0; 3]) };
            for c in 0..3 {
                (g.ambient[c], g.sun[c]) = (amb0[c] * t[c], sun0[c] * t[c]);
            }
            // CLASSIC Glenz: the camera in the car's (or wheel's) own MYO frame (3.1 record +0x64, 0x4428b4) and its car's
            // odometer (object +0xe4; the wheels take their car's [I])
            if glenz.is_some() {
                let e = m.inverse().transform_point3(cam.pos) * MYO_AXES;
                g.glenz_eye = [e.x, e.y, e.z, 0.0];
                g.glenz[2] = f.car_odo.get(mesh / CAR_MESHES).copied().unwrap_or(0.0);
            }
            // CLASSIC: the lights of the cell the car (or wheel) stands in (0x439134)
            set_myw(&mut g, &s.point_lights, if f.overlay { &[] } else { s.point_lights.at(m.w_axis.truncate()) }, true, s.myw_off(v.world_fill()));
            // REMASTER hologram clip rides in myw_n.zw (set_myw cleared it)
            if let Some(c) = f.holo_clip {
                (g.myw_n[2], g.myw_n[3]) = (c.mode(), c.gain);
            }
            // REMASTER live paint: the bodies only (the wheels are not painted, `scene::repaint`)
            g.paint = match (f.paint.filter(|_| mesh.is_multiple_of(CAR_MESHES)), s.car_colours.get(mesh / CAR_MESHES)) {
                (Some(p), Some(&own)) => paint_rows(&p, own, s.object_scale),
                _ => [[0.0; 4]; 6],
            };
            // REMASTER rain (#201 phase 5): the part's wet paint and mud (paint.wgsl `car_weather`); Classic none
            (g.car_fx, g.car_frame) = match (remaster, f.car_grime.get(mesh / CAR_MESHES), s.car_hubs.get(mesh / CAR_MESHES)) {
                (true, Some(&[wet, dirt, ..]), Some(&(frame, radius))) if wet > 0.0 || dirt > 0.0 => {
                    ([wet, dirt, if mesh.is_multiple_of(CAR_MESHES) { 1.0 } else { 2.0 }, radius], frame)
                }
                // (a clean, dry car keeps the part alone: the RT sun's rays for car parts, shader.wgsl `RT_SUN_RAYS`, #758)
                (true, ..) => ([0.0, 0.0, if mesh.is_multiple_of(CAR_MESHES) { 1.0 } else { 2.0 }, 0.0], [0.0; 4]),
                _ => ([0.0; 4], [0.0; 4]),
            };
            // REMASTER rain (#201 phase 5b): the beads' size, amount and run (live: the tunables are read every frame)
            if g.car_fx[0] > 0.0 {
                let [.., flow, run] = f.car_grime[mesh / CAR_MESHES];
                g.car_bead = [crate::grime::CAR_BEAD_SIZE.get().max(1e-3), crate::grime::CAR_BEAD_AMOUNT.get().clamp(0.0, 1.0), flow, run];
            }
            // #718 phase 2: a weekly run's other player near the followed car dithers away (the wheels with their body)
            g.fade[0] = f.car_fade.get(mesh / CAR_MESHES).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            self.queue.write_buffer(&self.car_uniforms[slot], 0, bytemuck::bytes_of(&g));
        }
        (g.ambient, g.sun) = (amb0, sun0);
        (g.car_fx, g.car_frame) = ([0.0; 4], [0.0; 4]);
        // (y, the RT shadow's jitter frame, stays for the view)
        g.fade[0] = 0.0;
        // the ghost's uniforms follow the cars'
        let ghost_at = cars.len().min(MAX_CARS);
        for (k, &(mesh, m)) in f.ghost_cars.iter().enumerate().take(MAX_CARS - ghost_at) {
            g.model = m.to_cols_array_2d();
            g.spot_n[2] = wheel_spin(f, mesh);
            g.wheel_tex = wheel_tex(f, s, mesh);
            set_myw(&mut g, &s.point_lights, s.point_lights.at(m.w_axis.truncate()), true, s.myw_off(v.world_fill()));
            // REMASTER (#578): a ghost of its own colour (a weekly run's LEADER); CLASSIC's `fs_ghost` does not read it
            g.holo_tint = f.ghost_tint.get(k).copied().unwrap_or([0.0; 4]);
            self.queue.write_buffer(&self.car_uniforms[ghost_at + k], 0, bytemuck::bytes_of(&g));
        }
        g.holo_tint = [0.0; 4];
        // CLASSIC, CHEAT supercars / grem: the sky is a black quad (0x443a99)
        // CHEAT tribute to tron: the sky band list is filled black (0x48e964), the same as a black backdrop
        // REMASTER Neon grid: the graded dome when there is one
        let backdrop = v.debug.backdrop.or(((f.cheat_level.is_some() && !remaster) || (f.tron && dome_sun(v, s).is_none())).then_some([0, 0, 0]));
        let bottom = backdrop.map_or(l.sky_bottom.map(|c| c as f64), |c| c.map(|x| x as f64 / 255.0));
        let mut halo_v = Vec::new();
        let mut car_v = Vec::new();
        // CLASSIC: the halos the D3D drawer flares from (0x43d4d8), when the flares are drawn
        let flare_gate = v.halos && v.lens_flares && !(f.mirror || f.overlay) && !wire;
        let mut classic_flares = Vec::new();
        let mut classic_tan = (1.0, 1.0);
        if v.halos {
            let fade_start = (l.fog_start + (1.0 - l.fog_start) * 0.85) * far;
            // the true horizontal field (wider than `FOV_X` in CLASSIC Vert+, `field_aspect`)
            let fx = 2.0 * ((v.fov_x.to_radians() / 2.0).tan() / cam.zoom * (aspect / field)).atan();
            // CLASSIC: tan of the half fields for the screen-space quads (0x43cb94)
            let tan = ((fx / 2.0).tan(), (fov / 2.0).tan());
            // CLASSIC: pixels per tan unit (the depth term of L) and the halo page texture (0x4427e4)
            let halo_px = f.viewport.map_or(size.0 as f32, |vp| vp[2]) / (2.0 * tan.0);
            let halo_layer = s.fx.halo.map(|l| l as f32);
            classic_tan = tan;
            if remaster {
                // REMASTER (#745): the street lamps' halos go out by day on a night track, with their light
                let world_lit = lamps_lit(v, s);
                if world_lit > 0.0 {
                    halo_quads(&mut halo_v, s.world_halos(v.world_fill()), Mat4::IDENTITY, Vec3::splat(WORLD_HALO_BRIGHTNESS.get() * world_lit), HALO_GAIN.get(), cam, fx, far, fade_start, far, halo_size, burst, 1.0, spin, None);
                }
                // REMASTER planted lamp posts (#673): their heads glow as their light comes on
                let lit = if v.dynamic_lights() { s.night.amount } else { 0.0 };
                if v.world_fill() && lit > 0.0 && !s.lamp_halos.is_empty() {
                    halo_quads(&mut halo_v, &s.lamp_halos, Mat4::IDENTITY, Vec3::splat(WORLD_HALO_BRIGHTNESS.get() * lit), HALO_GAIN.get(), cam, fx, far, fade_start, far, halo_size, burst, 1.0, spin, None);
                }
                // REMASTER lighthouse lanterns (#676): a glow that flares as a beam sweeps past the camera
                if lit > 0.0 {
                    for b in &s.beacons {
                        let Some(h) = &b.halo else { continue };
                        let glow = WORLD_HALO_BRIGHTNESS.get() * lit * beacon_glow(b, g.water_t[0], cam.pos);
                        halo_quads(&mut halo_v, std::slice::from_ref(h), Mat4::IDENTITY, Vec3::splat(glow), HALO_GAIN.get(), cam, fx, far, fade_start, far, halo_size, burst, 1.0, spin, None);
                    }
                }
            } else {
                // CLASSIC 0x4390c0: world halos keep the file colour, gain 0.35, size 1.0, flags |= 0x24
                for h in s.world_halos.iter().map(classic_world_halo) {
                    classic_halo_quads(&mut halo_v, &[h.halo], Mat4::IDENTITY, Vec3::ONE, h.gain, h.size, cam, tan, halo_px, halo_layer, far, fade_start, far, flare_gate.then_some((&mut classic_flares, WORLD_FLARE.get())));
                }
            }
            for &(mesh, m) in cars.iter().take(MAX_CARS) {
                let Some(h) = s.halos(mesh, v.generated_cars()) else { continue };
                // #718 phase 2: a car dithered away keeps that much less of its glow (1 for every solid car)
                let keep = 1.0 - f.car_fade.get(mesh / CAR_MESHES).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let brake = v.remaster.car_lights.brake(f, mesh);
                let night = if v.dynamic_lights() { s.night.amount } else { 0.0 };
                if remaster && !h.is_empty() {
                    // REMASTER car lights (`CarLightTune`): the front halos (view z < 0) glare
                    // inside the beam, the rear ones (view z > 0) brighten and burst when
                    // braking; each kind has its own look and is not dimmed with the rest
                    let (rear, front): (Vec<HaloInst>, Vec<HaloInst>) = h.iter().partition(|h| h.p0.z + h.p1.z > 0.0);
                    let lamp = front.iter().map(|h| (h.p0 + h.p1) * 0.5).sum::<Vec3>() / front.len().max(1) as f32;
                    let to_eye = (cam.pos - m.transform_point3(lamp)).normalize_or_zero();
                    let axis = m.transform_vector3(Vec3::NEG_Z).normalize_or_zero();
                    let facing = axis.dot(to_eye).max(0.0).powi(4);
                    // REMASTER (#651): each kind shines into its own cone, measured from the car's middle
                    // (from the lamp itself a nose lamp would fade in a side view: the eye is behind it)
                    let mid_car = h.iter().map(|h| (h.p0 + h.p1) * 0.5).sum::<Vec3>() / h.len() as f32;
                    let from_mid = (cam.pos - m.transform_point3(mid_car)).normalize_or_zero();
                    let cone = [lamp_cone(axis.dot(from_mid)), lamp_cone(-axis.dot(from_mid))];
                    let t = &v.remaster.car_lights;
                    for ((lamps, lt, facing), cone) in [(&front, &t.head, facing), (&rear, &t.tail, 0.0)].into_iter().zip(cone) {
                        let glow = Vec3::splat(CAR_HALO_BRIGHTNESS.get() * lt.halo_gain(night, facing, brake) * lt.scale * cone) * keep;
                        let size = halo_size * lt.halo_size(night, facing, brake);
                        halo_quads(&mut car_v, lamps, m, glow, HALO_GAIN.get(), cam, fx, far, fade_start, far, size, burst * lt.burst_size(brake), lt.burst_gain(brake), spin, v.remaster.smooth_halos.then_some([lt.strip, lt.strip_width]));
                    }
                } else if remaster {
                    halo_quads(&mut halo_v, h, m, Vec3::splat(CAR_HALO_BRIGHTNESS.get()) * keep, HALO_GAIN.get(), cam, fx, far, fade_start, far, halo_size, burst, 1.0, spin, None);
                } else {
                    // CLASSIC 0x439134: head lights, tail lights (brake boost) and others by texture
                    let braking = f.car_brake.get(mesh / CAR_MESHES).is_some_and(|&b| b > 0.0);
                    for k in h.iter().map(|h| classic_car_halo(h, braking)) {
                        // only the head lights carry flag 0x4 (flags 0xe, flare 0.5, 0x43970e)
                        classic_halo_quads(&mut halo_v, &[k.halo], m, Vec3::splat(keep), k.gain, k.size, cam, tan, halo_px, halo_layer, far, fade_start, far, flare_gate.then_some((&mut classic_flares, HEAD_FLARE.get())).filter(|_| !self.faded(mesh)));
                    }
                }
            }
            // scene objects: blinkers and flashing cones pulse their halos through the scale
            for (i, &(mesh, m)) in f.props.iter().enumerate() {
                if let Some(h) = s.prop_halos.get(mesh) {
                    // CLASSIC 0x4398f5: gain 0.6, size 0.5, the object's animated scale on the colour
                    let glow = f.prop_glow.get(i).copied().unwrap_or(Vec3::ONE);
                    if remaster {
                        halo_quads(&mut halo_v, h, m, glow * WORLD_HALO_BRIGHTNESS.get(), HALO_GAIN.get(), cam, fx, far, fade_start, far, halo_size, burst, 1.0, spin, None);
                    } else {
                        // no flares [I]: the D3D drawer flares every scene-object halo (0x43d4e7) with
                        // 80 × m × +0x3c × the object's largest scale, but nothing sets their +0x3c,
                        // so it keeps the file's 0xcdcdcdcd fill (< 0) and the colour clamps to black
                        classic_halo_quads(&mut halo_v, h, m, glow, HALO_GAIN.get(), HALO_SIZE.get(), cam, tan, halo_px, halo_layer, far, fade_start, far, None);
                    }
                }
                // REMASTER headlamps (`PROP_HEADLAMPS`): glare inside the beam like a car's headlights
                if let Some(pl) = s.prop_lamps.get(mesh).filter(|p| remaster && !p.lamps.is_empty()) {
                    let night = if v.dynamic_lights() { s.night.amount } else { 0.0 };
                    let lamp = pl.lamps.iter().map(|h| (h.p0 + h.p1) * 0.5).sum::<Vec3>() / pl.lamps.len() as f32;
                    let to_eye = (cam.pos - m.transform_point3(lamp)).normalize_or_zero();
                    let facing = m.transform_vector3(pl.forward).normalize_or_zero().dot(to_eye).max(0.0).powi(4);
                    let head = &v.remaster.car_lights.head;
                    let glow = Vec3::splat(CAR_HALO_BRIGHTNESS.get() * head.halo_gain(night, facing, 0.0) * head.scale);
                    let size = halo_size * head.halo_size(night, facing, 0.0);
                    halo_quads(&mut car_v, &pl.lamps, m, glow, HALO_GAIN.get(), cam, fx, far, fade_start, far, size, burst * head.burst_size(0.0), head.burst_gain(0.0), spin, None);
                }
            }
        }
        // REMASTER: halos and lens flares at half strength (overblown at the Classic values)
        let dim = |q: &mut [Vertex]| {
            if remaster {
                q.iter_mut().for_each(|x| x.color[..3].iter_mut().for_each(|c| *c *= REMASTER_HALO_SCALE.get()));
            }
        };
        dim(&mut halo_v);
        // CLASSIC: the D3D vertex colour is a byte (0x442894), so a halo never exceeds the texture
        if !remaster {
            halo_v.iter_mut().chain(car_v.iter_mut()).for_each(|x| x.color[..3].iter_mut().for_each(|c| *c = c.min(1.0)));
        }
        halo_v.extend(car_v);
        let (add_v, smoke_v, spark_v) = sprite_quads(f.sprites, cam, remaster, (fov_x / 2.0).tan());
        // REMASTER rain (#201 phase 4b): the wheels' spray drops as streaks, the main view of a wet race only
        // (#735: the rain look's drop opacity and brightness, the F11 override's when set)
        let drop_v = if wet_main {
            let (alpha, bright) = rain_look(v, s).map_or((1.0, 1.0), |w| (w.spray_alpha.max(0.0), w.spray_bright.max(0.0)));
            drop_quads(f.sprites, cam, cam_vel, g.grass_n[3], alpha, bright)
        } else {
            Vec::new()
        };
        halo_v.extend(add_v);
        // REMASTER rain lightning (#201 phase 7): the bolt of this strike in the sky, depth tested so the scenery hides it
        if let Some(fl) = flash.filter(|fl| fl.bolt > 0.002) {
            bolt_quads(&mut halo_v, &fl, cam, far);
        }
        // lens flares: own vertices, drawn after the halos once `flare_vis_pass` has scaled them
        let (mut flare_v, mut flare_lights) = (Vec::new(), Vec::new());
        if v.halos && v.lens_flares && !(f.mirror || f.overlay) && !wire {
            let fade_start = (l.fog_start + (1.0 - l.fog_start) * 0.85) * far;
            let vp = f.viewport.unwrap_or([0.0, 0.0, size.0 as f32, size.1 as f32]);
            let target = (size.0 as f32, size.1 as f32);
            if remaster && main && v.remaster.smooth_flares {
                // REMASTER: computed flares from lamps, car lights and blinkers
                let srcs = self.flare_sources(s, f, cam, v);
                flare_quads_proc(&mut flare_v, &mut flare_lights, &srcs, cam, proj_still * view, vp, target, (fov_x, fov), far, fade_start);
            } else if !remaster {
                // CLASSIC: the D3D flare chains of the world halos and the car head lights (0x43d4d8)
                if let Some(layer) = s.fx.hwhex.or(s.fx.flare) {
                    classic_flare_quads(&mut flare_v, &mut flare_lights, &classic_flares, layer as f32, cam, classic_tan, vp, target);
                }
            } else if let Some(layer) = s.fx.flare {
                // REMASTER, Smooth flares off: the software drawer's hex.iff flares (mode 1, 0x435bd2)
                let world: Vec<HaloInst> = s.world_halos(v.world_fill()).iter().map(|h| mode1_flare_halo(classic_world_halo(h))).collect();
                flare_quads(&mut flare_v, &mut flare_lights, &world, Mat4::IDENTITY, WORLD_FLARE.get(), layer as f32, cam, proj_still * view, vp, target, (fov_x, fov), far, fade_start);
                for &(mesh, m) in cars.iter().take(MAX_CARS) {
                    let Some(h) = s.halos(mesh, v.generated_cars()).filter(|_| !self.faded(mesh)) else { continue };
                    let heads: Vec<HaloInst> = h.iter().filter(|h| h.texture == 0).map(|h| mode1_flare_halo(classic_car_halo(h, false))).collect();
                    flare_quads(&mut flare_v, &mut flare_lights, &heads, m, HEAD_FLARE.get(), layer as f32, cam, proj_still * view, vp, target, (fov_x, fov), far, fade_start);
                }
            }
            dim(&mut flare_v);
        }
        let flares = (!flare_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lens flares"),
                contents: bytemuck::cast_slice(&flare_v),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
            })
        });
        let smoke = (!smoke_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("smoke"),
                contents: bytemuck::cast_slice(&smoke_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let drops = (!drop_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("spray drops"),
                contents: bytemuck::cast_slice(&drop_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let sparks = (!spark_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sparks"),
                contents: bytemuck::cast_slice(&spark_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let halos = (!halo_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("halos"),
                contents: bytemuck::cast_slice(&halo_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // REMASTER rain (#639, `rain_shadow_take`): the projected car shadows go with the sun behind the overcast; they have no
        // strength, so a partial take keeps them whole [APPROX]
        let projected = !f.shadows.is_empty() && rain_shadow_take(v, s) < 1.0;
        let shadows = (projected && !wire).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("shadows"),
                contents: bytemuck::cast_slice(f.shadows),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // REMASTER lighthouse beams (#676): the main view at night, with the dynamic lights
        let beam_lit = if remaster && main && !wire && !f.hologram && v.dynamic_lights() { s.night.amount } else { 0.0 };
        let mut beam_v = Vec::new();
        if beam_lit > 0.0 {
            for b in &s.beacons {
                let rgb = b.rgb.map(|c| c * BEACON_GAIN.get() * beam_lit);
                for axis in beacon_axes(b, g.water_t[0]) {
                    beam_hull(&mut beam_v, b.pos, axis, rgb);
                }
            }
        }
        let beams = (!beam_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lighthouse beams"),
                contents: bytemuck::cast_slice(&beam_v),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // CHEAT tribute to tron, REMASTER Neon grid (#320): the light walls
        let walls = (remaster && f.tron && !f.light_walls.is_empty() && !wire && !f.overlay).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("light walls"),
                contents: bytemuck::cast_slice(f.light_walls),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let skids = (!f.skids.is_empty() && !wire).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("skid marks"),
                contents: bytemuck::cast_slice(f.skids),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // MotionBlur needs the whole target, copyable into the history texture
        let blur = main && v.motion_blur && !v.velocity_blur() && tex.usage().contains(wgpu::TextureUsages::COPY_SRC) && tex.format() == self.color_format;
        // REMASTER: own pipelines; the full view is multisampled and post-processed through
        // own targets
        let studio_aa = self.studio_aa.get();
        let samples = if remaster && main {
            self.msaa_samples(v.remaster.msaa())
        } else if studio_aa {
            // REMASTER menu car preview: its offscreen frame (`draw_studio_aa`)
            self.msaa_samples(STUDIO_MSAA)
        } else {
            1
        };
        let pipes = if studio_aa { self.studio_pipes(samples) } else if remaster { self.remaster_pipes(samples, hdr) } else { &self.classic };
        let tg = (samples > 1 || post).then(|| self.targets(tex.size(), render, samples, post, hdr, motion, ssao, fogvol, post_aa, water_fx || wet_fx || glass_fx, dof));
        let scene_out = tg.as_ref().and_then(|t| t.scene.as_ref());
        // the scene as drawn: the SSAA one when there is one
        let work = tg.as_ref().and_then(|t| t.hi.as_ref()).or(scene_out);
        let scene_view = work.map_or(target, |s| &s.1);
        let (color_view, resolve, depth) = match tg.as_ref().and_then(|t| t.msaa.as_ref()) {
            Some((c, z)) => (c, Some(scene_view), z),
            None => (scene_view, None, tg.as_ref().and_then(|t| t.depth.as_ref()).unwrap_or(depth)),
        };
        if main && !motion {
            *self.prev_view.borrow_mut() = None;
        }
        if main && !taa {
            self.taa_reset();
        }
        // REMASTER volumetric fog: a main frame without the volume (F9, another fog style) leaves its history stale
        if main && !fogvol {
            if let Some(vf) = self.volfog.get() {
                vf.reset();
            }
        }
        let mut history = self.history.borrow_mut();
        if blur {
            // (REMASTER HDR: the history is linear like the scene it copies)
            let format = if hdr { HDR } else { self.color_format };
            let fits = history.as_ref().is_some_and(|h| h.tex.size() == render && h.tex.format() == format);
            if !fits {
                *history = Some(self.history_target(render, format));
            }
        } else if main {
            *history = None;
        }
        let bottom = if hdr { bottom.map(|c| c.max(0.0).powf(2.2)) } else { bottom };
        // REMASTER grass trail (#158): the pressed-grass texture up to this frame's sim time,
        // before the grass shells read it (the main view only; nothing with the grass Off)
        if main && v.grass() != GrassLevel::Off && s.grass(v.world_fill()).verts.is_some() {
            self.trail_pass(enc, s, f);
            // REMASTER Ultra: place this frame's blades (reads the trail and the globals)
            if v.grass_blades() {
                self.blade_pass(enc, s, v.world_fill());
            }
        }
        // the main pass is split after the opaque meshes for the passes that read its depth
        // (lens flares: `flare_vis_pass`)
        // REMASTER soft particles (#201 phase 4): the main view's smoke fades by the depth behind it, read in a pass of its
        // own with the depth attached read-only; only where the depth can be read (MSAA, or the targets' own depth)
        let soft_depth = tg.as_ref().filter(|_| remaster && main && !wire && !f.hologram && (smoke.is_some() || beams.is_some())).and_then(|t| t.msaa.as_ref().map(|m| &m.1).or(t.depth.as_ref()));
        let soft_bind = soft_depth.zip(tg.as_ref()).map(|(z, t)| {
            t.soft.get_or_init(|| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("soft particles depth"),
                    layout: &self.src.soft_groups[(samples > 1) as usize],
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(z) }],
                })
            })
        });
        let soft = soft_bind.is_some();
        // REMASTER velocity blur (#690): the main view with car shadows draws their factor into a second target, which the blur
        // reads (`VelTargets::shade`); only up to the split, so the overlays keep their single-target pipelines
        let shade_vt = tg.as_ref().and_then(|t| t.vblur.as_ref()).filter(|_| remaster && main && vblur && v.car_shadows() && !f.hologram && !studio_aa);
        let shade_on = shade_vt.is_some();
        let split = ssao || fogvol || water_fx || wet_fx || glass_fx || flares.is_some() || soft || shade_on;
        // the main pass's pipelines (with the factor's target when it is drawn)
        let mp = if shade_on { self.remaster_shade_pipes(samples, hdr) } else { pipes };
        // REMASTER ray tracing (#625): while something traces, the main view's meshes (world, fill, scene objects, cars)
        // draw with the pipelines that do, group 3 = the traced scene (`rt_bind`)
        let rt_pipes = rt_bind.as_ref().filter(|_| rt_mesh).and_then(|_| self.rt_pipes(samples, hdr, shade_on));
        let shade_att = shade_vt.map(|vt| wgpu::RenderPassColorAttachment {
            view: vt.shade_ms.as_ref().unwrap_or(&vt.shade),
            depth_slice: None,
            resolve_target: vt.shade_ms.as_ref().map(|_| &vt.shade),
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: if vt.shade_ms.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store } },
        });
        // the view's rectangle in the target (the main pass and, after a split, the overlays)
        let rect = match f.viewport {
            Some(vp) => {
                let (x, y) = (vp[0].clamp(0.0, size.0 as f32), vp[1].clamp(0.0, size.1 as f32));
                let (w, h) = (vp[2].min(size.0 as f32 - x), vp[3].min(size.1 as f32 - y));
                if w < 1.0 || h < 1.0 {
                    return;
                }
                Some((x, y, w, h))
            }
            None => None,
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("main"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                // (REMASTER water and the wet road: resolved after the opaque meshes too, for their scene copy; #201
                // phase 4e: the wet road alone left the copy unresolved under MSAA, so its mirror showed a stale frame)
                resolve_target: resolve.filter(|_| !split || water_fx || wet_fx || glass_fx),
                ops: wgpu::Operations {
                    load: if studio_aa {
                        // REMASTER: the offscreen preview starts transparent, the car's coverage is its alpha
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else if f.overlay || f.mirror {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(wgpu::Color { r: bottom[0], g: bottom[1], b: bottom[2], a: 1.0 })
                    },
                    store: if resolve.is_some() && !split { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                },
            }), shade_att][..1 + shade_on as usize],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: if keep_depth || split { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard } }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some((x, y, w, h)) = rect {
            pass.set_viewport(x, y, w, h, 0.0, 1.0);
            pass.set_scissor_rect(x as u32, y as u32, w as u32, h as u32);
        }
        pass.set_bind_group(0, &s.bind, &[]);
        if remaster {
            pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
            pass.set_bind_group(2, self.shadow_read(), &[]);
        }
        if f.hologram {
            // REMASTER hologram: the road, then per car the shell and the edges, additive
            if let Some((vb, n)) = s.holo_road.as_ref().filter(|_| f.holo_road > 0.0) {
                pass.set_bind_group(0, &s.bind, &[]);
                pass.set_pipeline(&mp.holo);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                // Car models: Generated shows the procedural body (the Titan's so far) where there is one; the
                // wheels are the procedural ones too
                let generated = v.generated_cars();
                let wires = s.holo_wires(mesh, generated);
                for (pipe, buf) in [(&mp.holo_fill, s.car(mesh, generated)), (&mp.holo, wires)] {
                    let Some((vb, n)) = buf else { continue };
                    pass.set_pipeline(pipe);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.draw(0..*n, 0..1);
                }
            }
            return;
        }
        if !f.overlay && !v.debug.hide_sky && v.debug.backdrop.is_none() && !(f.cheat_level.is_some() && v.mode == RenderMode::Classic) && !(f.tron && dome_sun(v, s).is_none()) {
            if ceiling.is_some() {
                // CHEAT lemmy / ace (#316), ramlosa / h2o (#317) (0x443570): the cloud ceiling replaces the sky, in both modes
                pass.set_pipeline(&mp.hell_sky);
                pass.draw(0..12, 0..1);
            } else {
                // REMASTER: the HDRI dome or the Dynamic sky (#439) in place of the sky band (the motion blur below still
                // blends over it)
                let dynamic = dynamic_sun(v, s).is_some();
                let dome_pipe = if dynamic { mp.sky_dynamic.as_ref() } else { mp.sky_dome.as_ref() };
                let dome = dome_pipe.filter(|_| dome_sun(v, s).is_some());
                pass.set_pipeline(dome.unwrap_or(&mp.sky));
                if dynamic && dome.is_some() {
                    // the cloud map (#439 phase 2): group 3 of the Dynamic sky's pipeline
                    pass.set_bind_group(3, self.cumulus().dome_bind(), &[]);
                }
                pass.draw(0..3, 0..1);
            }
        }
        if let Some(h) = history.as_ref().filter(|h| blur && h.valid) {
            // sky * (1 - a) + previous frame * a, the same as blending the sky over the old frame
            pass.set_pipeline(&mp.blur);
            pass.set_bind_group(0, &h.bind, &[]);
            pass.set_blend_constant(wgpu::Color { r: MOTION_BLUR_ALPHA.get(), g: MOTION_BLUR_ALPHA.get(), b: MOTION_BLUR_ALPHA.get(), a: 1.0 });
            pass.draw(0..3, 0..1);
            pass.set_bind_group(0, &s.bind, &[]);
        }
        let generated = v.generated_cars() && !wire;
        // the model a car slot draws: CLASSIC the body level by distance, wheels left out where the level has them built
        // in; REMASTER a far generated car takes its original model (`far_cars`)
        let car_model = |slot: usize, mesh: usize| {
            let level = match car_lv.as_ref() {
                Some(lv) => lv[slot]?,
                None => 0,
            };
            if level == 0 { s.car_lod(mesh, generated, self.is_far(mesh)) } else { s.car_level(mesh, level, generated) }
        };
        // CLASSIC far silhouettes (#460, `fs_far`): the flush 0x442028 draws the far list 0x4ebe10 first, after the sky
        // (0x444a18 -> 0x443a68) and before the opaque lists that hold the world (draw mode 1) and the objects, so a
        // silhouette blends onto the sky and its depth hides what is drawn behind it later. Every object goes through;
        // `fs_far` keeps its far triangles. A car whose nearest possible point (origin depth - `FAR_CAR_REACH`) is
        // nearer than 0.7 x far has none and is skipped. The world (#461, `D3D_WORLD`) goes first [I: its pass 0x438f34
        // fills the list before the objects]; no textured world polygon has mesh flag 0x02 [O: all 8 MYW files], so none
        // of them takes the undrawn list 0x4ebe14.
        if let Some(fp) = mp.far.as_ref().filter(|_| !wire && v.fog) {
            pass.set_pipeline(&fp[f.mirror as usize]);
            if !(v.debug.hide_world || f.cars_only) {
                let (b, r, _) = s.world(v);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(r, 0..1);
            }
            if let Some(b) = &props {
                pass.set_bind_group(0, &s.prop_bind, &[]);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..prop_v.len() as u32, 0..1);
            }
            let fwd = cam.forward();
            for (slot, &(mesh, m)) in cars.iter().enumerate().take(MAX_CARS) {
                if (m.w_axis.truncate() - cam.pos).dot(fwd) + FAR_CAR_REACH < D3D_FAR_TEST * far {
                    continue;
                }
                let Some((vb, n)) = car_model(slot, mesh) else { continue };
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            pass.set_bind_group(0, &s.bind, &[]);
        }
        let mesh_pipe = match &s.wire {
            Some(w) if wire => {
                if !(v.debug.hide_world || f.cars_only) {
                    // REMASTER hide boxes (#699): with the world fill, without the hidden objects
                    let w = s.wire_cut.as_ref().filter(|_| v.world_fill()).unwrap_or(w);
                    let b = w.bufs(f.wire);
                    if f.wire.fill() {
                        pass.set_pipeline(&mp.wire_fill);
                        pass.set_vertex_buffer(0, b.fill.0.slice(..));
                        pass.draw(0..b.fill.1, 0..1);
                    }
                    pass.set_pipeline(&mp.wire);
                    pass.set_vertex_buffer(0, b.lines.0.slice(..));
                    pass.draw(0..b.lines.1, 0..1);
                }
                pass.set_pipeline(&mp.wire);
                &mp.wire
            }
            _ => {
                let tri_pipe = match rt_pipes {
                    Some(p) => &p.tri,
                    None if f.mirror => &mp.tri_mirror,
                    None => &mp.tri,
                };
                let split_pipe = match rt_pipes {
                    Some(p) => Some(&p.tri_split),
                    None => mp.tri_split.as_ref().map(|sp| &sp[f.mirror as usize]),
                };
                pass.set_pipeline(tri_pipe);
                if let (Some(b), Some(_)) = (&rt_bind, rt_pipes) {
                    pass.set_bind_group(3, b, &[]);
                }
                if !(v.debug.hide_world || f.cars_only) {
                    // REMASTER: the world minus the triangles that the water surface replaces
                    let (b, r, split) = s.world(v);
                    pass.set_vertex_buffer(0, b.slice(..));
                    // REMASTER light split (#444 phase 2): with its second stream, through the same pipeline state
                    if let (Some(sb), Some(sp)) = (split, split_pipe) {
                        pass.set_pipeline(sp);
                        pass.set_vertex_buffer(1, sb.slice(..));
                        pass.draw(r, 0..1);
                        pass.set_pipeline(tri_pipe);
                    } else {
                        pass.draw(r, 0..1);
                    }
                    // REMASTER world fill: same pipeline, so fog, SSAO, shadows and lights apply (#444 phase 3: with its
                    // light split stream through the world's split pipeline)
                    if let Some((b, n)) = s.fill.as_ref().filter(|_| v.world_fill()) {
                        pass.set_vertex_buffer(0, b.slice(..));
                        if let (Some(sb), Some(sp)) = (s.fill_split.as_ref(), split_pipe) {
                            pass.set_pipeline(sp);
                            pass.set_vertex_buffer(1, sb.slice(..));
                            pass.draw(0..*n, 0..1);
                            pass.set_pipeline(tri_pipe);
                        } else {
                            pass.draw(0..*n, 0..1);
                        }
                    }
                    // REMASTER grass shells over the grass polygons, one instance per shell (the
                    // most of the bodies; `vs_grass` drops the rest): the main view only, not the
                    // mirror, the viewports or the env probe
                    let shells = s.grass_params.iter().map(|p| grass_shells(p[0][3], v.grass())).max().unwrap_or(0);
                    // (#699: without the hidden objects with the world fill)
                    let grass = s.grass(v.world_fill());
                    if let (Some((b, n)), Some(gp), Some(sb)) = (grass.verts.filter(|_| main && shells > 0), mp.grass.as_ref(), grass.split) {
                        pass.set_pipeline(gp);
                        pass.set_bind_group(3, &s.grass_bind, &[]);
                        pass.set_vertex_buffer(0, b.slice(..));
                        // REMASTER light split (#444 phase 3): the shares of the corners the shells copy
                        pass.set_vertex_buffer(1, sb.slice(..));
                        pass.draw(0..*n, 0..shells);
                        pass.set_pipeline(tri_pipe);
                    }
                    // REMASTER Ultra grass blades: the records `blade_pass` placed, as many
                    // instances as it counted (one strip each), solid like the shells
                    if main && v.grass_blades() && grass.verts.is_some() {
                        let bg = self.blade_gpu();
                        pass.set_pipeline(self.blade_pipe(samples, hdr, shade_on));
                        pass.set_bind_group(3, &bg.read_bind, &[]);
                        pass.draw_indirect(&bg.args, 0);
                        pass.set_pipeline(tri_pipe);
                    }
                    // REMASTER water in the views without a scene copy (mirror, viewports): after the
                    // opaque world, depth tested, seen as bottomless; the main view has its own pass
                    if let (Some((b, n)), Some(wp)) = (s.water.as_ref().filter(|_| v.water() && !water_fx && samples == 1), mp.water.as_ref()) {
                        pass.set_pipeline(wp);
                        pass.set_bind_group(3, &self.water_gpu().dummy, &[]);
                        pass.set_vertex_buffer(0, b.slice(..));
                        pass.draw(0..*n, 0..1);
                        pass.set_pipeline(tri_pipe);
                    }
                    // REMASTER rain (#201 phase 2): the wet road in the same views, mirroring the sky and the lights only
                    if let (Some((b, n)), Some(wp)) = (s.wet_of(v.world_fill()).filter(|_| rain.is_some() && !wet_fx && samples == 1), mp.wet.as_ref()) {
                        pass.set_pipeline(wp);
                        pass.set_bind_group(3, &self.water_gpu().dummy, &[]);
                        pass.set_vertex_buffer(0, b.slice(..));
                        pass.draw(0..*n, 0..1);
                        pass.set_pipeline(tri_pipe);
                    }
                }
                tri_pipe
            }
        };
        if let Some(b) = &shadows {
            pass.set_pipeline(&mp.shadow);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..f.shadows.len() as u32, 0..1);
            pass.set_pipeline(mesh_pipe);
        }
        if let Some(b) = &skids {
            // REMASTER detailed marks, or the Classic strips through the shadow pipeline
            // CLASSIC: flat quads multiplying the frame (0x442911), z bias like the shadows
            pass.set_pipeline(mp.skid.as_ref().filter(|_| v.skids_detailed()).unwrap_or(&mp.skid_flat));
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..f.skids.len() as u32, 0..1);
            pass.set_pipeline(mesh_pipe);
        }
        // REMASTER ray tracing (#625): the traced scene in group 3 again, for the scene objects and the cars (the grass,
        // its blades and the water set their own there)
        if let (Some(b), Some(_)) = (&rt_bind, rt_pipes) {
            pass.set_bind_group(3, b, &[]);
        }
        if let Some(b) = &props {
            pass.set_bind_group(0, &s.prop_bind, &[]);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..prop_v.len() as u32, 0..1);
        }
        for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
            if wire {
                // the wireframe shows the model the view draws (generated bodies too)
                let Some(w) = s.car_wire(mesh, v.generated_cars()) else { continue };
                let b = w.bufs(f.wire);
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                if f.wire.fill() {
                    pass.set_pipeline(&mp.wire_fill);
                    pass.set_vertex_buffer(0, b.fill.0.slice(..));
                    pass.draw(0..b.fill.1, 0..1);
                }
                pass.set_pipeline(&mp.wire);
                pass.set_vertex_buffer(0, b.lines.0.slice(..));
                pass.draw(0..b.lines.1, 0..1);
                continue;
            }
            let Some((vb, n)) = car_model(slot, mesh) else { continue };
            pass.set_bind_group(0, &s.car_binds[slot], &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..*n, 0..1);
        }
        // CLASSIC Glenz's second pass (#549, 3.1 list 0x530f20, drawn at 0x45ad4a after the env and Reflection map lists):
        // the same objects and cars again, `fs_glenz` keeps their env polygons and adds colour x Phong map, unfogged
        if let Some(gp) = mp.glenz.as_ref().filter(|_| glenz.is_some()) {
            pass.set_pipeline(&gp[f.mirror as usize]);
            if let Some(b) = &props {
                pass.set_bind_group(0, &s.prop_bind, &[]);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..prop_v.len() as u32, 0..1);
            }
            for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
                let Some((vb, n)) = car_model(slot, mesh) else { continue };
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            pass.set_pipeline(mesh_pipe);
        }
        // REMASTER spoke blur discs (#77 phase 2): over the near generated wheels that spin, with the wheel's uniform
        // (`wheel_tex.z` = the opacity); before the split, so the ambient occlusion and the fog take them with the wheel
        if let Some(disc_pipe) = mp.wheel_disc.as_ref().filter(|_| generated) {
            let mut bound = false;
            for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
                let Some((vb, n)) = s.wheel_discs.get(mesh).and_then(Option::as_ref) else { continue };
                if self.is_far(mesh) || wheel_tex(f, s, mesh)[2] <= 0.0 {
                    continue;
                }
                if !bound {
                    pass.set_pipeline(disc_pipe);
                    bound = true;
                }
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            if bound {
                pass.set_pipeline(mesh_pipe);
            }
        }
        // DEBUG Check style: the non-manifold edges, seen through the bodies
        if wire && f.wire == WireStyle::Check {
            pass.set_pipeline(&mp.wire_xray);
            for (slot, &(mesh, _)) in cars.iter().enumerate().take(MAX_CARS) {
                let Some(b) = s.car_wire(mesh, v.generated_cars()).and_then(|w| w.check.as_ref()).filter(|b| b.xray.1 > 0) else { continue };
                pass.set_bind_group(0, &s.car_binds[slot], &[]);
                pass.set_vertex_buffer(0, b.xray.0.slice(..));
                pass.draw(0..b.xray.1, 0..1);
            }
        }
        // REMASTER ambient occlusion and volumetric fog: the opaque scene is in; darken it from its
        // depth, then fog it, and go on with the ghosts, particles and halos in a second pass
        if split {
            drop(pass);
            // REMASTER glass reflections (#626 phase 3): the scene copy right after the opaque meshes (before the occlusion
            // and the fog volume, so they also fall on what the glass mirrors), then the glass over it; the wet road and
            // the water below read the same copy. APPROX: so with glass their copy lacks the occlusion and the volume, as
            // it already does under MSAA (resolved at the end of the main pass)
            // (not over a hidden world: the glass's triangles are the world's)
            let glass_wt = tg.as_ref().and_then(|t| t.water.as_ref()).zip(work).filter(|_| glass_fx && !(v.debug.hide_world || f.cars_only));
            if let Some((wt, work)) = glass_wt {
                let mut draws: Vec<WaterDraw> = Vec::new();
                // REMASTER see-through glass (#694 phase 2): the pane texels the opaque pass left out. Their depth first
                // (the nearest pane wins, and what reads the depth later takes the pane as the surface), then the panes
                // over the copy, lit through the world's own vertex stage
                let see: Vec<&GlassSee> = [s.glass_see_of(v.world_fill()), s.glass_see_fill.as_ref().filter(|_| v.world_fill())].into_iter().flatten().filter(|_| glass_see).collect();
                // (#739: with the pipelines that trace while the frame traces: reflections and shadows as the opaque glass's)
                let see_pipes = if see_rt { self.rt_see_pipes(samples, hdr) } else { pipes.glass_see.as_ref() };
                if let (false, Some(dp), Some(sp)) = (see.is_empty(), pipes.glass_depth.as_ref(), see_pipes) {
                    self.glass_depth_pass(enc, dp, depth, &see, s, v);
                    draws.extend(see.iter().map(|g| (&sp[g.split.is_some() as usize], &g.verts, g.split.as_ref(), g.n)));
                }
                // (the screen-space reflections of the rest: Glass = SSR, unless they trace, #625 phase 3)
                if let Some(gp) = pipes.glass_ssr.as_ref().filter(|_| v.glass_ssr() && !self.rt_reflects(v, main, wire, f.hologram)) {
                    let fill = s.glass_fill.as_ref().filter(|_| v.world_fill());
                    draws.extend([s.glass_world(v.world_fill()), fill].into_iter().flatten().map(|(b, n)| (gp, b, None, *n)));
                }
                self.water_pass(enc, "glass", wt, Some(work), color_view, depth, &draws, rt_bind.as_ref().filter(|_| see_rt), s, v);
            }
            if let Some(b) = &flares {
                self.flare_vis_pass(enc, depth, samples > 1, b, &flare_lights, clip_far);
            }
            if let Some(st) = tg.as_ref().filter(|_| ssao).and_then(|t| t.ssao.as_ref()) {
                let traced = rt_bind.as_ref().filter(|_| rt_ao).map(|b| [&s.bind, self.aniso_bind(v.remaster.anisotropy), b]);
                self.ssao_passes(enc, st, samples > 1, (&proj_still, &view), clip_far, render, (v.remaster.ssao, v.remaster.rt_ao_reach), hdr, cam.shift, traced);
            }
            let vol = tg.as_ref().and_then(|t| t.vol.as_ref()).filter(|_| fogvol);
            if vol.is_some() {
                use crate::volfog;
                let vf = self.volfog();
                let (inv_vp, fwd) = ((proj_still * view).inverse(), cam.forward());
                // the headlights only (kind 0): the tail lights reach 4 m, under a froxel
                let n_spots = (g.spot_n[0] as usize).min(MAX_SPOTS);
                let heads: Vec<usize> = (0..n_spots).filter(|&k| g.spots[4 * k + 1][3] < 0.5).collect();
                let mut heads_packed = [[0.0; 4]; 4 * MAX_SPOTS];
                for (j, &k) in heads.iter().enumerate() {
                    heads_packed[4 * j] = g.spots[4 * k];
                    heads_packed[4 * j + 1] = [g.spots[4 * k + 1][0], g.spots[4 * k + 1][1], g.spots[4 * k + 1][2], 0.0];
                    heads_packed[4 * j + 2] = [g.spots[4 * k + 2][0], g.spots[4 * k + 2][1], g.spots[4 * k + 2][2], 0.0];
                    heads_packed[4 * j + 3] = [g.spots[4 * k + 3][0], g.spots[4 * k + 3][1], g.spots[4 * k + 3][2], 0.0];
                }
                // REMASTER (#743) the headlights' beams and the lamps' cones traced (volfog_rt.wgsl), as their shadows on
                // the surfaces: Light shadows Headlights or All, and All for the lamps (#760 phase 2: with Fog beams on, and only
                // where the lamp shadows trace)
                let traced = rt_bind.as_ref().zip(self.rt.as_ref()).filter(|_| (rt_spots || rt_lamps) && v.remaster.traced_fog_beams());
                let (trace_heads, trace_lamps) = (traced.is_some() && rt_spots && !heads.is_empty(), traced.is_some() && rt_lamps);
                // the history: last frame's unjittered view-projection, this frame's jitter
                let (prev_vp, jit) = vf.step(proj_still * view, cam.pos, fwd, far);
                vf.write(
                    &self.queue,
                    &volfog::VolU {
                        inv_vp: inv_vp.to_cols_array_2d(),
                        cam: [cam.pos.x, cam.pos.y, cam.pos.z, 0.0],
                        fwd: [fwd.x, fwd.y, fwd.z, 0.0],
                        fog: v4(l.fog_colour, 0.0),
                        sun: v4(l.sun, 0.0),
                        sun_dir: v4(l.sun_dir, 0.0),
                        fog2: g.fog2,
                        fog3: g.fog3,
                        fog4: g.fog4,
                        fog5: g.fog5,
                        proj: [proj_still.x_axis.x, proj_still.y_axis.y, NEAR, clip_far],
                        vol: [volfog::NEAR, far, volfog::SLICES as f32, 0.0],
                        scr: [render.width as f32, render.height as f32, cam.shift.x, cam.shift.y],
                        lamp_n: [g.lamp_n[0], g.lamp_n[1], g.lamp_n[2], fog_tune.lamps],
                        lamps: g.lamps,
                        lamp_aim: g.lamp_aim,
                        spot_n: [heads.len() as f32, trace_heads as u8 as f32, trace_lamps as u8 as f32, fog_tune.lamps * volfog::HEAD_SCATTER.get()],
                        spots: heads_packed,
                        prev_vp,
                        jit,
                        shaft_vp: shafts.map_or(Mat4::IDENTITY, |m| m.0).to_cols_array_2d(),
                        shaft: shafts.map_or([0.0; 4], |(_, depth)| [1.0, SHAFT_BIAS.get() / depth, fog_tune.shafts, 0.0]),
                        clouds: g.clouds,
                        cloud_n: g.cloud_n,
                        sky_shade: g.sky_shade,
                    },
                );
                let traced = traced.filter(|_| trace_heads || trace_lamps).map(|(b, rt)| (rt.fog_pipe(&self.device), vf.traced_bind(&self.device, &rt.fog_group), [&s.bind, self.aniso_bind(v.remaster.anisotropy), b]));
                vf.inject(enc, traced);
            }
            // the passes that follow draw on the scene: the first ones keep the multisampled colour, the last resolves
            let ssao_st = tg.as_ref().filter(|_| ssao).and_then(|t| t.ssao.as_ref());
            // with the fog or the water the occlusion goes first, in a pass of its own (they read the depth)
            if let Some(st) = ssao_st.filter(|_| vol.is_some() || water_fx) {
                let mut ao = overlay_pass(enc, "ssao apply", color_view, depth, None, false, keep_depth);
                ao.set_pipeline(self.ssao_apply(samples, hdr));
                ao.set_bind_group(0, &st.apply, &[]);
                ao.draw(0..3, 0..1);
            }
            if let Some(bind) = vol {
                let mut fog = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("fog volume apply"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: color_view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                fog.set_pipeline(self.volfog().apply_pipeline(&self.device, samples, HDR));
                fog.set_bind_group(0, bind, &[]);
                fog.draw(0..3, 0..1);
            }
            if let (true, Some(wt), Some(work)) = (water_fx || wet_fx, tg.as_ref().and_then(|t| t.water.as_ref()), work) {
                // REMASTER rain (#201 phase 2): the wet road first (the water surface is drawn over it)
                // (#741: with the pipelines that trace while the frame traces its reflections, `RT_REFL_FLAG`)
                let traced = rt_bind.as_ref().filter(|_| v.remaster.traced_reflections()).and_then(|b| Some((b, self.rt_water_pipes(samples, hdr)?)));
                let (wet_p, water_p) = match traced {
                    Some((_, [w, wa])) => (Some(w), Some(wa)),
                    None => (pipes.wet.as_ref(), pipes.water.as_ref()),
                };
                let wet = wet_p.zip(s.wet_of(v.world_fill())).filter(|_| wet_fx).map(|(p, (b, n))| (p, b, None, *n));
                let water = water_p.zip(s.water.as_ref()).filter(|_| water_fx).map(|(p, (b, n))| (p, b, None, *n));
                let draws: Vec<_> = [wet, water].into_iter().flatten().collect();
                self.water_pass(enc, "water", wt, glass_wt.is_none().then_some(work), color_view, depth, &draws, traced.map(|(b, _)| b), s, v);
            }
            // (with the soft pass the overlays go on after it, which resolves)
            pass = overlay_pass(enc, "main overlays", color_view, depth, resolve.filter(|_| !soft), !soft, keep_depth);
            if let Some(st) = ssao_st.filter(|_| vol.is_none() && !water_fx) {
                pass.set_pipeline(self.ssao_apply(samples, hdr));
                pass.set_bind_group(0, &st.apply, &[]);
                pass.draw(0..3, 0..1);
            }
            if let Some((x, y, w, h)) = rect {
                pass.set_viewport(x, y, w, h, 0.0, 1.0);
                pass.set_scissor_rect(x as u32, y as u32, w as u32, h as u32);
            }
            // the other pipelines' layouts differ: bind everything again
            pass.set_bind_group(0, &s.bind, &[]);
            if remaster {
                pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
                pass.set_bind_group(2, self.shadow_read(), &[]);
            }
        }
        // REMASTER ghost cars (Ghost mode, Time Attack, casper): a hologram; with the velocity blur it is drawn after
        // it (`late_holograms`). CLASSIC draws them after the halos, below
        let ghost_at = cars.len().min(MAX_CARS);
        if !wire && !f.overlay && remaster && !vblur {
            for (k, &(mesh, _)) in f.ghost_cars.iter().enumerate().take(MAX_CARS - ghost_at) {
                pass.set_bind_group(0, &s.car_binds[ghost_at + k], &[]);
                let wires = s.holo_wires(mesh, generated);
                for (pipe, buf) in [(&pipes.holo_fill, s.car(mesh, generated)), (&pipes.holo, wires)] {
                    let Some((vb, n)) = buf else { continue };
                    pass.set_pipeline(pipe);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.draw(0..*n, 0..1);
                }
            }
        }
        pass.set_bind_group(0, &s.bind, &[]);
        if let (Some(b), Some(pipe)) = (&walls, pipes.light_wall.as_ref()) {
            pass.set_pipeline(pipe);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..f.light_walls.len() as u32, 0..1);
        }
        if let Some(sb) = soft_bind {
            // REMASTER soft particles (#201 phase 4): the smoke and the rain streaks in a pass with the depth read-only, so
            // `fs_smoke_soft` reads it (group 3); then the rest of the overlays, which resolves. REMASTER (#676) the
            // lighthouse beams there too, first (added)
            drop(pass);
            let mut sp = soft_pass(enc, color_view, depth);
            if let Some((x, y, w, h)) = rect {
                sp.set_viewport(x, y, w, h, 0.0, 1.0);
                sp.set_scissor_rect(x as u32, y as u32, w as u32, h as u32);
            }
            sp.set_bind_group(0, &s.bind, &[]);
            sp.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
            sp.set_bind_group(2, self.shadow_read(), &[]);
            sp.set_bind_group(3, sb, &[]);
            if let Some(b) = &beams {
                sp.set_pipeline(self.beam_pipe(samples, hdr));
                sp.set_vertex_buffer(0, b.slice(..));
                sp.draw(0..beam_v.len() as u32, 0..1);
            }
            if let Some(b) = &smoke {
                sp.set_pipeline(self.soft_smoke_pipe(samples, hdr));
                sp.set_vertex_buffer(0, b.slice(..));
                sp.draw(0..smoke_v.len() as u32, 0..1);
            }
            // REMASTER rain (#201 phase 4b): the spray drops over the mist, before the rain
            if let Some(d) = &drops {
                sp.set_pipeline(self.spray_pipe(samples, hdr));
                sp.set_vertex_buffer(0, d.slice(..));
                sp.draw(0..drop_v.len() as u32, 0..1);
            }
            if rain_n > 0 {
                sp.set_pipeline(self.rain_pipe(samples, hdr));
                sp.draw(0..4, 0..rain_n);
            }
            drop(sp);
            pass = overlay_pass(enc, "main overlays", color_view, depth, resolve, true, keep_depth);
            if let Some((x, y, w, h)) = rect {
                pass.set_viewport(x, y, w, h, 0.0, 1.0);
                pass.set_scissor_rect(x as u32, y as u32, w as u32, h as u32);
            }
            pass.set_bind_group(0, &s.bind, &[]);
            pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
            pass.set_bind_group(2, self.shadow_read(), &[]);
        } else {
            if let Some(b) = smoke.as_ref().filter(|_| !wire) {
                pass.set_pipeline(&pipes.smoke);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..smoke_v.len() as u32, 0..1);
            }
            // REMASTER rain (#201 phase 4b): the spray drops, after the smoke
            if let Some(d) = &drops {
                pass.set_pipeline(self.spray_pipe(samples, hdr));
                pass.set_vertex_buffer(0, d.slice(..));
                pass.draw(0..drop_v.len() as u32, 0..1);
            }
            // REMASTER rain streaks (#201 phase 3): the drops of a wet race, after the smoke
            if rain_n > 0 {
                pass.set_pipeline(self.rain_pipe(samples, hdr));
                pass.draw(0..4, 0..rain_n);
            }
        }
        // REMASTER sparks: with the velocity blur they are drawn after it (`velocity_blur`)
        if let Some(b) = sparks.as_ref().filter(|_| !wire && !vblur) {
            pass.set_pipeline(&pipes.spark);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..spark_v.len() as u32, 0..1);
        }
        if let Some(b) = halos.as_ref().filter(|_| !wire) {
            pass.set_pipeline(&pipes.halo);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..halo_v.len() as u32, 0..1);
        }
        if let Some(b) = &flares {
            pass.set_pipeline(&pipes.halo);
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..flare_v.len() as u32, 0..1);
        }
        // CLASSIC remote cars (#253): the converter's list 0x4ebe3c is the flush's last, after the halos (0x442ce5)
        if let Some(pipe) = pipes.ghost.as_ref().filter(|_| !wire && !f.overlay && !f.ghost_cars.is_empty()) {
            pass.set_pipeline(pipe);
            for (k, &(mesh, _)) in f.ghost_cars.iter().enumerate().take(MAX_CARS - ghost_at) {
                let Some((vb, n)) = ghost_lv.as_ref().map_or(Some(0), |lv| lv[k]).and_then(|level| s.car_level(mesh, level, false)) else { continue };
                pass.set_bind_group(0, &s.car_binds[ghost_at + k], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            pass.set_bind_group(0, &s.bind, &[]);
        }
        if v.show_line && s.n_lines > 0 {
            pass.set_pipeline(&pipes.line);
            pass.set_vertex_buffer(0, s.lines.slice(..));
            pass.draw(0..s.n_lines, 0..1);
        }
        // DEBUG: motorview gizmos (empty in the game)
        for (pipe, b, n) in [(&pipes.line, &debug_lines, f.debug_lines.len()), (&pipes.xray, &debug_xray, f.debug_xray.len()), (&pipes.xray_solid, &debug_tris, f.debug_xray_tris.len())] {
            if let Some(b) = b {
                pass.set_pipeline(pipe);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..n as u32, 0..1);
            }
        }
        drop(pass);
        // keep this frame for the next one: the scene only, before the HUD and the rear mirror
        // (the original's back buffer holds those too) [design choice]
        // (REMASTER: before the colour grade)
        if let Some(h) = history.as_mut().filter(|_| blur) {
            let src = work.map_or(tex, |s| &s.0);
            enc.copy_texture_to_texture(src.as_image_copy(), h.tex.as_image_copy(), render);
            h.valid = true;
        }
        // REMASTER (#719): the hologram podium emblem of this moment (its velocity entries, then `emblem_pass`)
        let emblem_frame = holo_emblem.as_ref().map(crate::holo_emblem::frame);
        // REMASTER: motion for the velocity blur and TAA, then the blur of the scene, before the
        // bloom and tonemap
        if let (Some(t), Some(sc)) = (tg.as_ref().filter(|_| motion), work) {
            // the car shadows: real ones are taken out of the blur by the factor the main pass drew (#690), the projected
            // ones move with their cars
            let shadow = if shade_on {
                VelShadow::Map
            } else if !v.car_shadows() && projected {
                VelShadow::Projected
            } else {
                VelShadow::None
            };
            // the ghost moves by its own motion like a car: a key offset keeps its previous
            // matrices apart from the player's (same meshes)
            let moving: Vec<(usize, Mat4)> = cars.iter().copied().chain(f.ghost_cars.iter().map(|&(m, x)| (m + VEL_GHOST_KEY, x))).collect();
            let emblem: Vec<(&[Vertex], Mat4)> = emblem_frame.iter().flat_map(|e| e.motion.iter().map(|(v, m)| (v.as_ref(), *m))).collect();
            let cut = self.motion_pass(enc, s, t, sc, &moving, f.props, &emblem, shadow, proj_still * view, jitter, cam, clip_far, samples, hdr, v.generated_cars(), vblur);
            if vblur {
                self.velocity_blur(enc, t, sc, samples > 1, hdr, sparks.as_ref().map(|b| (b, spark_v.len() as u32)));
                self.late_holograms(enc, sc, s, f.ghost_cars, cars.len().min(MAX_CARS), generated, hdr, v.remaster.anisotropy);
            }
            if cut {
                self.taa_reset();
            }
        }
        // REMASTER (#719): the hologram podium emblem over the resolved scene, after the velocity blur (it must not streak,
        // #119) and before TAA and the bloom (its outline's core blooms)
        if let Some(e) = &emblem_frame {
            self.emblem_pass(enc, scene_view, if hdr { HDR } else { self.color_format }, s, e, rect);
        }
        // REMASTER cine depth of field (#421): after the velocity blur, before SSAA, TAA and bloom (render size, the
        // depth matches; HDR highlights become bokeh and still bloom)
        if let (Some(dt), Some(sc), Some(lens)) = (tg.as_ref().and_then(|t| t.dof.as_ref()), work, f.dof.filter(|_| dof)) {
            // the true field across (wider than `FOV_X` in Vert+, `field_aspect`)
            let tan_half = (v.fov_x.to_radians() / 2.0).tan() / cam.zoom * (aspect / field);
            self.dof_pass(enc, dt, sc, lens, tan_half, clip_far, samples > 1, hdr);
        }
        // REMASTER anti-aliasing globals (one buffer for both passes): output size, SSAA scale,
        // FXAA subpixel quality
        if tg.as_ref().is_some_and(|t| t.hi.is_some() || t.ldr.is_some()) {
            let a = self.aa_pipes();
            let o = tex.size();
            let scale = tg.as_ref().and_then(|t| t.hi.as_ref()).map_or(1.0, |h| h.0.size().width as f32 / o.width as f32);
            self.queue.write_buffer(&a.uniform, 0, bytemuck::cast_slice(&[o.width as f32, o.height as f32, scale, v.remaster.post_aa.params()]));
        }
        if let Some(s) = tg.as_ref().filter(|t| t.smaa.is_some()).map(|_| self.smaa_pipes()) {
            let [threshold, reach, corner] = v.remaster.post_aa.smaa_preset().1;
            self.queue.write_buffer(&s.uniform, 0, bytemuck::cast_slice(&[threshold, reach, 0.0, corner]));
        }
        // REMASTER SSAA: filter the big scene down into the output-size one (13.4 phase 2)
        if let (Some(hi), Some(out)) = (tg.as_ref().and_then(|t| t.hi.as_ref()), scene_out) {
            let a = self.aa_pipes();
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssaa down"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &out.1, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&a.down[hdr as usize]);
            pass.set_bind_group(0, &hi.2, &[]);
            pass.draw(0..3, 0..1);
        }
        // REMASTER TAA (13.4 phase 5): resolve into the history, then the sharpened history
        // replaces the scene
        if let (Some(tt), Some(out)) = (tg.as_ref().and_then(|t| t.taa.as_ref()), scene_out) {
            let t = self.taa_pipes();
            let [w, h] = [out.0.size().width as f32, out.0.size().height as f32];
            let rs = work.map_or(out.0.size(), |s| s.0.size());
            let [hist, sharpen] = v.remaster.post_aa.taa_params();
            // the velocity blur's shutter is in the motion when it ran
            let shutter = if vblur { 1.0 / VBLUR_SHUTTER.get() } else { 1.0 };
            let u = [w, h, rs.width as f32, rs.height as f32, hist, sharpen, tt.valid.get() as u32 as f32, shutter, hdr as u32 as f32, 0.0, 0.0, 0.0];
            self.queue.write_buffer(&t.uniform, 0, bytemuck::cast_slice(&u));
            let (read, write) = (tt.read.get(), 1 - tt.read.get());
            let mut run = |label, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, dst: &wgpu::TextureView| {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            };
            run("taa resolve", &t.resolve[hdr as usize], &tt.resolve[read], &tt.hist[write]);
            run("taa sharpen", &t.sharpen[hdr as usize], &tt.sharpen[write], &out.1);
            tt.read.set(write);
            tt.valid.set(true);
        }
        // REMASTER: bloom chain from the HDR scene
        let r = &v.remaster;
        let bloom = tg.as_ref().and_then(|t| t.bloom.as_ref()).filter(|_| r.bloom > 0);
        if let Some((mips, down, up)) = bloom {
            let b = self.bloom_pipes();
            self.queue.write_buffer(&b.uniform, 0, bytemuck::cast_slice(&[BLOOM_THRESHOLD.get(), BLOOM_KNEE.get().max(1e-3), BLOOM_MAX.get(), 0.0]));
            let mut run = |pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, dst: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>| {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("bloom"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            };
            for (m, bind) in down.iter().enumerate() {
                run(if m == 0 { &b.first } else { &b.down }, bind, &mips[m], wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            }
            for (m, bind) in up.iter().enumerate().rev() {
                run(&b.up, bind, &mips[m], wgpu::LoadOp::Load);
            }
        }
        // REMASTER rain camera droplets (#201 phases 6b, 6c): the scene's mips the drops show (built on the first wet frame), then
        // the drops over the scene itself (they read only the mips; the bloom above and the TAA history are taken without them)
        if let (true, Some(t), Some((scene_tex, scene_view, _))) = (lens_fx, tg.as_ref(), scene_out) {
            let lt = t.lens.get_or_init(|| self.lens_targets(scene_tex.size(), scene_view));
            let b = self.bloom_pipes();
            for (m, bind) in lt.down.iter().enumerate() {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("lens mips"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &lt.mips[m], depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&b.down);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            }
            let lg = self.lens_gpu();
            let size = scene_tex.size();
            self.queue.write_buffer(&lg.uniform, 0, bytemuck::cast_slice(&[size.width as f32, size.height as f32, 0.0, 0.0]));
            let drops = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lens drops"), contents: bytemuck::cast_slice(f.lens), usage: wgpu::BufferUsages::VERTEX });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lens drops"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: scene_view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if scene_tex.format() == HDR { &lg.hdr } else { &lg.ldr });
            pass.set_bind_group(0, &lt.bind, &[]);
            pass.set_vertex_buffer(0, drops.slice(..));
            pass.draw(0..6, 0..f.lens.len() as u32);
        }
        // REMASTER: tonemap, bloom and colour grade into the target
        if let Some((_, _, bind)) = scene_out {
            let post = self.post();
            let n = self.frame_no.get().wrapping_add(1);
            self.frame_no.set(n);
            let pct = |p: u32| p.min(100) as f32 / 100.0;
            // the bloom mip sums one layer per level
            let bloom_k = bloom.map_or(0.0, |(mips, _, _)| pct(r.bloom) * BLOOM_STRENGTH.get() / mips.len() as f32);
            let tonemap = if hdr { 1.0 + r.tonemap as u32 as f32 } else { 0.0 };
            let u = [(n % 4096) as f32, pct(r.grade), pct(r.vignette), pct(r.grain), r.exposure as f32 / 100.0 * self.day_exposure.map_or(1.0, |e| e.0) * (1.0 + crate::lightning::LIGHTNING_EXPOSURE.get() * flash.map_or(0.0, |fl| fl.light)), bloom_k, tonemap, 0.0];
            self.queue.write_buffer(&post.uniform, 0, bytemuck::cast_slice(&u));
            let ldr = tg.as_ref().and_then(|t| t.ldr.as_ref());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ldr.map_or(target, |l| &l.1),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: if ldr.is_some() { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&post.pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            // REMASTER SMAA (13.4 phase 4): edges, blend weights, then the blend into the target
            if let Some(sm) = tg.as_ref().and_then(|t| t.smaa.as_ref()) {
                let s = self.smaa_pipes();
                let mut run = |label, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, dst: &wgpu::TextureView| {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(label),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, bind, &[]);
                    pass.draw(0..3, 0..1);
                };
                run("smaa edges", &s.edges, &sm.edges_bind, &sm.edges);
                run("smaa weights", &s.weights, &sm.weights_bind, &sm.weights);
                run("smaa blend", &s.blend, &sm.blend_bind, target);
            }
            // REMASTER FXAA (13.4 phase 3): the tonemapped image to the target
            if let Some(l) = ldr.filter(|_| v.remaster.post_aa.kind == PostAaKind::Fxaa) {
                let a = self.aa_pipes();
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("fxaa"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&a.fxaa);
                pass.set_bind_group(0, &l.2, &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// REMASTER ambient occlusion: GTAO into A, then the horizontal blur into B and the vertical
    /// one back into A (the multiply reads A).
    /// `shift` = the lens shift of `proj` (`Camera::shift`). `traced` (#742): the scene's groups 0 and 1 and the frame's
    /// traced scene (`rt_bind`); with it the first pass traces (rtao.wgsl) where the GPU can, else it is GTAO's.
    #[allow(clippy::too_many_arguments)]
    fn ssao_passes(&self, enc: &mut wgpu::CommandEncoder, st: &SsaoTargets, msaa: bool, (proj, view): (&Mat4, &Mat4), far: f32, size: wgpu::Extent3d, (percent, reach_cm): (u32, u32), hdr: bool, shift: glam::Vec2, traced: Option<[&wgpu::BindGroup; 3]>) {
        let s = self.ssao_pipes();
        let strength = percent.min(100) as f32 / 100.0 * SSAO_MAX.get();
        let traced = traced.zip(st.rt.as_ref()).zip(self.rt.as_ref()).map(|((b, ao), rt)| (b, ao, rt.ao_pipe(&self.device, msaa, SSAO_FORMAT)));
        // (#760 phase 2: the traced pass's radius is the Occlusion reach option; the screen-space pass keeps `SSAO_RADIUS`)
        let radius = if traced.is_some() { reach_cm as f32 / 100.0 } else { SSAO_RADIUS.get() };
        let u = [proj.x_axis.x, proj.y_axis.y, NEAR, far, radius, SSAO_FADE_NEAR.get(), SSAO_FADE_FAR.get(), strength, size.width as f32, size.height as f32, hdr as u32 as f32, 0.0, shift.x, shift.y, 0.0, 0.0];
        self.queue.write_buffer(&s.uniform, 0, bytemuck::cast_slice(&u));
        // REMASTER (#742) the traced pass: its pipeline, group 2 and the uniform's tail (clip -> the world relative to the
        // eye, small numbers: the view without the eye's translation; the eye)
        if traced.is_some() {
            let eye = view.inverse().w_axis.truncate();
            let to_eye = (*proj * *view * Mat4::from_translation(eye)).inverse();
            let mut tail = [0.0f32; 20];
            tail[..16].copy_from_slice(&to_eye.to_cols_array());
            tail[16..19].copy_from_slice(&eye.to_array());
            self.queue.write_buffer(&s.uniform, 64, bytemuck::cast_slice(&tail));
        }
        if let Some(([g0, g1, scene], ao, pipe)) = traced {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssao traced"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &st.a, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, g0, &[]);
            pass.set_bind_group(1, g1, &[]);
            pass.set_bind_group(2, ao, &[]);
            pass.set_bind_group(3, scene, &[]);
            pass.draw(0..3, 0..1);
        }
        let mut run = |label, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, dst: &wgpu::TextureView| {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        if traced.is_none() {
            run("ssao", &s.gtao[msaa as usize], &st.gtao, &st.a);
        }
        run("ssao blur h", &s.blur_h, &st.blur_h, &st.b);
        run("ssao blur v", &s.blur_v, &st.blur_v, &st.a);
    }

    /// REMASTER, Enhanced car paint: redraw the env cube around `centre` (sky, world, scene objects,
    /// the other cars and the halos). Each face is its own submit: the faces share the uniform
    /// buffers, which take their values at submit.
    #[allow(clippy::too_many_arguments)]
    fn draw_probe(&self, s: &GpuScene, base: Globals, v: &View, f: &Frame, centre: Vec3, skip: &std::ops::Range<usize>, props: Option<(&wgpu::Buffer, u32)>, view_far: f32) {
        let pipes = self.remaster_pipes(1, true);
        let (near, far) = (0.2, view_far.min(PROBE_FAR.get()));
        let proj = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * glam::camera::rh::proj::directx::perspective(std::f32::consts::FRAC_PI_2, 1.0, near, far);
        let l = &s.look;
        // the sky band where `fs_sky` puts it for a level camera on a 4:3 screen (FOV_X wide,
        // tan of half the vertical fov = 0.75), by elevation; it repeats as often around 360
        // degrees (z: repeats, w: that tan)
        let tan_v = (FOV_X.get().to_radians() / 2.0).tan() * 0.75;
        let repeats = (std::f32::consts::TAU / FOV_X.get().to_radians()).round();
        let band = s.sky_size.1 as f32 / SKY_REF_LINES.get();
        let sky_geom = if s.sky_size.1 == 0 || !v.sky_image { [0.5, 0.0, repeats, tan_v] } else { [l.horizon - band / 2.0, band, repeats, tan_v] };
        let fade_start = (l.fog_start + (1.0 - l.fog_start) * 0.85) * view_far;
        let cars = || f.cars.iter().enumerate().take(MAX_CARS).filter(|(_, (mesh, _))| !skip.contains(mesh) && !self.faded(*mesh));
        // the cube is linear light: the clear colour is the gamma-space sky bottom decoded
        let bottom = l.sky_bottom.map(|c| (c as f64).max(0.0).powf(GAMMA as f64));
        // CHEAT tribute to tron, REMASTER Neon grid (#320): the graded dome (or black) and the grid mirrored
        let tron = base.env[3] as u32 & TRON_FLAG != 0;
        let bottom = if tron { [0.0; 3] } else { bottom };
        for (face, (view, dir)) in EnvProbe::face_views(centre).into_iter().enumerate() {
            let vp = proj * view;
            let mut g = Globals {
                view_proj: vp.to_cols_array_2d(),
                view: view.to_cols_array_2d(),
                sky_inv: vp.inverse().to_cols_array_2d(),
                cam_pos: [centre.x, centre.y, centre.z, 1.0],
                params: [far * l.fog_start, far, base.params[2], base.params[3]],
                sky_geom,
                env: [0.0, base.env[1], base.env[2], ((base.env[3] as u32 & !VOLFOG_FLAG) | LINEAR_FLAG) as f32],
                // REMASTER fog (#196): the faces' own depth range. `fog_amount`'s clip guard reads the
                // far plane from water_t.w; the main view fills it in only after this probe is drawn,
                // and a zero there fogs every face completely, so Enhanced paint reflected the fog
                // colour inside tunnels (no scene copy: the water samples none here).
                water_t: [base.water_t[0], 0.0, near, far],
                // REMASTER Neon grid (#320): the grid's sides in the faces' own pixels
                tron: [0.5 * NEON_PROBE_EDGE_PX.get(), 0.0, 0.0, 0.0],
                // no flashlight in the reflections
                flash_col: [0.0; 4],
                ..base
            };
            self.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&g));
            g.ambient[3] = 1.0;
            self.queue.write_buffer(&self.prop_uniform, 0, bytemuck::bytes_of(&g));
            // REMASTER rain (#201 phase 5): the cars in the reflections are drawn clean and dry
            (g.car_fx, g.car_frame) = ([0.0; 4], [0.0; 4]);
            for (slot, &(mesh, m)) in cars() {
                g.model = m.to_cols_array_2d();
                g.spot_n[2] = wheel_spin(f, mesh);
                g.wheel_tex = wheel_tex(f, s, mesh);
                set_myw(&mut g, &s.point_lights, s.point_lights.at(m.w_axis.truncate()), true, s.myw_off(v.world_fill()));
                self.queue.write_buffer(&self.car_uniforms[slot], 0, bytemuck::bytes_of(&g));
            }
            let mut halo_v = Vec::new();
            if v.halos {
                let cam = Camera::new(centre, dir.x.atan2(-dir.z), dir.y.clamp(-1.0, 1.0).asin());
                let fx = std::f32::consts::FRAC_PI_2;
                halo_quads(&mut halo_v, s.world_halos(v.world_fill()), Mat4::IDENTITY, Vec3::splat(WORLD_HALO_BRIGHTNESS.get()), HALO_GAIN.get(), &cam, fx, far, fade_start, view_far, HALO_SIZE.get(), 0.0, 1.0, 0.0, Some([1.0, 1.0]));
                for (_, &(mesh, m)) in cars() {
                    if let Some(h) = s.halos(mesh, v.generated_cars()) {
                        halo_quads(&mut halo_v, h, m, Vec3::splat(CAR_HALO_BRIGHTNESS.get()), HALO_GAIN.get(), &cam, fx, far, fade_start, view_far, HALO_SIZE.get(), 0.0, 1.0, 0.0, Some([1.0, 1.0]));
                    }
                }
                for (i, &(mesh, m)) in f.props.iter().enumerate() {
                    if let Some(h) = s.prop_halos.get(mesh) {
                        let glow = f.prop_glow.get(i).copied().unwrap_or(Vec3::ONE) * WORLD_HALO_BRIGHTNESS.get();
                        halo_quads(&mut halo_v, h, m, glow, HALO_GAIN.get(), &cam, fx, far, fade_start, view_far, HALO_SIZE.get(), 0.0, 1.0, 0.0, Some([1.0, 1.0]));
                    }
                }
            }
            let halos = (!halo_v.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("probe halos"),
                    contents: bytemuck::cast_slice(&halo_v),
                    usage: wgpu::BufferUsages::VERTEX,
                })
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("env probe"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.probe.faces[face],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: bottom[0], g: bottom[1], b: bottom[2], a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.probe.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &s.probe_bind, &[]);
            pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
            pass.set_bind_group(2, &self.shadow_map().read, &[]);
            let dome = pipes.sky_cube_dome.as_ref().filter(|_| dome_sun(v, s).is_some());
            if !tron || dome.is_some() {
                pass.set_pipeline(dome.unwrap_or(&pipes.sky_cube));
                pass.draw(0..3, 0..1);
            }
            pass.set_pipeline(&pipes.tri_mirror);
            // REMASTER: the probe's sky shows where the water texture was (a sky reflection is what the water gives)
            let (b, r, split) = s.world(v);
            pass.set_vertex_buffer(0, b.slice(..));
            if let (Some(sb), Some(sp)) = (split, pipes.tri_split.as_ref()) {
                pass.set_pipeline(&sp[1]);
                pass.set_vertex_buffer(1, sb.slice(..));
                pass.draw(r, 0..1);
                pass.set_pipeline(&pipes.tri_mirror);
            } else {
                pass.draw(r, 0..1);
            }
            if let Some((b, n)) = s.fill.as_ref().filter(|_| v.world_fill()) {
                pass.set_vertex_buffer(0, b.slice(..));
                if let (Some(sb), Some(sp)) = (s.fill_split.as_ref(), pipes.tri_split.as_ref()) {
                    pass.set_pipeline(&sp[1]);
                    pass.set_vertex_buffer(1, sb.slice(..));
                    pass.draw(0..*n, 0..1);
                    pass.set_pipeline(&pipes.tri_mirror);
                } else {
                    pass.draw(0..*n, 0..1);
                }
            }
            if let Some((b, n)) = props {
                pass.set_bind_group(0, &s.probe_prop_bind, &[]);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..n, 0..1);
            }
            for (slot, &(mesh, _)) in cars() {
                // REMASTER: the 128 px faces show the other cars with their original model
                let Some((vb, n)) = s.car_lod(mesh, v.generated_cars(), true) else { continue };
                pass.set_bind_group(0, &s.probe_car_binds[slot], &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
            if let Some(b) = &halos {
                pass.set_bind_group(0, &s.probe_bind, &[]);
                pass.set_pipeline(&pipes.halo);
                pass.set_vertex_buffer(0, b.slice(..));
                pass.draw(0..halo_v.len() as u32, 0..1);
            }
            drop(pass);
            self.queue.submit([enc.finish()]);
        }
    }

    /// REMASTER menu car preview: the Enhanced paint's env cube as a studio, drawn into the probe's texture
    /// [design choice]: a bright softbox above, an even neutral grey round, a dark floor below. Linear HDR
    /// like `draw_probe`'s faces; it turns about the vertical axis without changing, so it holds for any
    /// camera angle round the car.
    fn draw_studio_cube(&self) {
        let mut enc = self.device.create_command_encoder(&Default::default());
        // +X -X +Y -Y +Z -Z
        let faces = [STUDIO_SIDE.get(), STUDIO_SIDE.get(), STUDIO_TOP.get(), STUDIO_FLOOR.get(), STUDIO_SIDE.get(), STUDIO_SIDE.get()];
        for (view, c) in self.probe.faces.iter().zip(faces) {
            drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("studio cube"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: c, g: c, b: c, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }));
        }
        self.queue.submit([enc.finish()]);
    }

    /// REMASTER velocity blur: the main view kept for the next frame's motion. A frame drawn
    /// again (the game's F12 screenshot) restores it first, so it has the same motion as the
    /// frame on screen instead of none.
    pub fn motion_history(&self) -> MotionHistory {
        MotionHistory(self.prev_view.borrow().clone())
    }

    pub fn restore_motion_history(&self, h: MotionHistory) {
        *self.prev_view.borrow_mut() = h.0;
    }

    /// REMASTER cine depth of field (#421, dof.wgsl): the scene and its depth into the colour + CoC target, then the
    /// spiral gather back into the scene. `tan_half` = tan(horizontal fov / 2) of this frame, `far` its clip plane.
    #[allow(clippy::too_many_arguments)]
    fn dof_pass(&self, enc: &mut wgpu::CommandEncoder, t: &DofTargets, scene: &(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup), lens: Dof, tan_half: f32, far: f32, msaa: bool, hdr: bool) {
        let p = self.dof_pipes();
        let width = scene.0.size().width as f32;
        let k = dof_coc_scale(tan_half, lens.f_number, lens.focus, width);
        let u = [k, lens.focus, (DOF_MAX.get() * width).max(1.0), NEAR, far, if hdr { 1.0 } else { 2.2 }, DOF_STEP.get(), 0.0];
        self.queue.write_buffer(&p.uniform, 0, bytemuck::cast_slice(&u));
        let mut run = |label, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, dst: &wgpu::TextureView| {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        run("dof coc", &p.coc[msaa as usize], &t.coc, &t.src);
        run("dof gather", &p.gather[hdr as usize], &t.gather, &scene.1);
    }

    /// REMASTER velocity blur (09-remaster 9.17): the velocity pass, then the gather blur from a
    /// copy of the scene back into it. Keeps this view for the next frame. Cars move with their
    /// own matrices. Real car shadows are taken out of the world's colour for the blur and the
    /// centre's put back (the factor the main pass drew, `VelTargets::shade`, #690), so the road streaks under a sharp shadow;
    /// projected shadows move with their car (the body flattened onto the ground under its
    /// wheels). So do props that moved since the last frame (animated scene objects, and the
    /// camera-locked podium emblem, which must not streak). Everything else gets the camera's
    /// motion from the depth buffer.
    ///
    /// Split in two (13-antialiasing phase 5): `motion_pass` writes the motion target (also TAA's),
    /// `velocity_blur` blurs with it. `still` is the unjittered view-projection (what
    /// `PrevView` keeps), `jm` the TAA jitter (identity without TAA); the previous matrices get
    /// the same shift so the jitter cancels out of the motion. Returns true on a camera cut.
    #[allow(clippy::too_many_arguments)]
    fn motion_pass(&self, enc: &mut wgpu::CommandEncoder, s: &GpuScene, t: &Targets, scene: &(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup), cars: &[(usize, Mat4)], props: &[(usize, Mat4)], emblem: &[(&[Vertex], Mat4)], shadow: VelShadow, still: Mat4, jm: Mat4, cam: &Camera, far: f32, samples: u32, hdr: bool, generated: bool, blur: bool) -> bool {
        let msaa = samples > 1;
        let Some(vt) = &t.vblur else { return true };
        let view_proj = jm * still;
        // (#690: the main pass drew the car shadows' factor into `VelTargets::shade`)
        let shade = if matches!(shadow, VelShadow::Map) { 1.0 } else { 0.0 };
        let b = self.vel_blur();
        let mut prev = self.prev_view.borrow_mut();
        // a camera cut (first frame, respawn, another camera, look back) has no motion to blur
        let last = prev.as_ref().filter(|p| p.pos.distance(cam.pos) < CUT_DISTANCE.get() && p.fwd.dot(cam.forward()) > CUT_COS.get());
        let cut = last.is_none();
        let prev_vp = last.map_or(view_proj, |p| jm * p.view_proj);
        let old = |mesh: usize| last.and_then(|p| p.cars.get(&mesh)).copied();
        // what an instance draws: a car mesh, or a range of the moving props' vertices
        enum Src {
            Car(usize),
            Props(std::ops::Range<u32>),
        }
        let mut draws: Vec<(Src, Mat4, Mat4)> = Vec::new();
        for &(mesh, m) in cars.iter().take(MAX_CARS) {
            let base = mesh - mesh % CAR_MESHES;
            let body = cars.iter().find(|c| c.0 == base).map(|c| c.1);
            // wheels move with their body over a frame: their spin aliases at speed
            let pm = match (body, old(base)) {
                (Some(b), Some(pb)) if mesh != base => pb * b.inverse() * m,
                _ => old(mesh).unwrap_or(m),
            };
            // a respawned car jumps
            let pm = if pm.w_axis.distance(m.w_axis) < CUT_DISTANCE.get() { pm } else { m };
            draws.push((Src::Car(mesh), m, pm));
            match shadow {
                // (the ghost casts none)
                VelShadow::Projected if mesh == base && mesh < VEL_GHOST_KEY => {
                    // its shadow: the body dropped straight down onto the plane through the
                    // wheels' contact points, in world space so it does not roll with the body
                    // [APPROX: flat ground, VEL_WHEEL_R]
                    let wheels: Vec<(Vec3, Vec3)> = cars
                        .iter()
                        .filter(|c| c.0 > base && c.0 < base + CAR_MESHES)
                        .map(|c| (c.1.w_axis.truncate(), old(c.0).unwrap_or(c.1).w_axis.truncate()))
                        .collect();
                    let cur: Vec<Vec3> = wheels.iter().map(|w| w.0).collect();
                    let prev: Vec<Vec3> = wheels.iter().map(|w| w.1).collect();
                    if let (Some(f), Some(pf)) = (ground_flatten(&cur), ground_flatten(&prev)) {
                        draws.push((Src::Car(mesh), f * m, pf * pm));
                    }
                }
                _ => {}
            }
        }
        let mut prop_v: Vec<Vertex> = Vec::new();
        for (k, &(mesh, m)) in props.iter().enumerate() {
            let Some(&(pmesh, pm)) = last.and_then(|p| p.props.get(k)) else { continue };
            let moved = pmesh == mesh && pm != m && pm.w_axis.distance(m.w_axis) < CUT_DISTANCE.get();
            let Some(src) = s.props.get(mesh).filter(|_| moved && (m.w_axis.truncate() - cam.pos).length() < far) else { continue };
            let start = prop_v.len() as u32;
            prop_v.extend_from_slice(src);
            draws.push((Src::Props(start..prop_v.len() as u32), m, pm));
        }
        // REMASTER (#719): the hologram podium emblem is drawn after the blur, but TAA reprojects it: its pieces' own
        // motion (the rig rides on the camera; the numeral spins, the scan disc climbs) keeps them from trailing. First,
        // so `VEL_MAX` never drops them
        for (k, &(src, m)) in emblem.iter().enumerate() {
            let pm = last.and_then(|p| p.emblem.get(k).copied()).filter(|pm| pm.w_axis.distance(m.w_axis) < CUT_DISTANCE.get()).unwrap_or(m);
            let start = prop_v.len() as u32;
            prop_v.extend_from_slice(src);
            draws.insert(k, (Src::Props(start..prop_v.len() as u32), m, pm));
        }
        draws.truncate(VEL_MAX);
        let mut data = vec![[[0.0f32; 4]; 4]; 2 * VEL_MAX];
        for (slot, (_, m, pm)) in draws.iter().enumerate() {
            data[2 * slot] = (view_proj * *m).to_cols_array_2d();
            data[2 * slot + 1] = (prev_vp * *pm).to_cols_array_2d();
        }
        *prev = Some(PrevView { view_proj: still, pos: cam.pos, fwd: cam.forward(), cars: cars.iter().copied().collect(), props: props.to_vec(), emblem: emblem.iter().map(|e| e.1).collect() });
        self.queue.write_buffer(&b.cars, 0, bytemuck::cast_slice(&data));
        let prop_buf = (!prop_v.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("moving props"), contents: bytemuck::cast_slice(&prop_v), usage: wgpu::BufferUsages::VERTEX })
        });
        let size = scene.0.size();
        let mut u: Vec<f32> = [view_proj.inverse(), prev_vp].iter().flat_map(|m| m.to_cols_array()).collect();
        // (TAA alone wants the whole motion)
        let (shutter, longest) = if blur { (VBLUR_SHUTTER.get(), VBLUR_MAX.get() * size.width as f32) } else { (1.0, f32::MAX) };
        u.extend([shutter, longest, NEAR, far, (self.frame_no.get() % 4096) as f32, samples as f32, shade, if hdr { 2.2 } else { 1.0 }]);
        u.extend(view_proj.to_cols_array());
        self.queue.write_buffer(&b.uniform, 0, bytemuck::cast_slice(&u));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("car velocity"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &vt.vel, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &vt.vel_depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&b.vel_pipe);
        pass.set_bind_group(0, &b.vel_bind, &[]);
        for (slot, (src, ..)) in draws.iter().enumerate() {
            let k = slot as u32;
            match src {
                Src::Car(mesh) => {
                    let Some((vb, n)) = s.car_lod(*mesh % VEL_GHOST_KEY, generated, self.is_far(*mesh)).filter(|_| !self.faded(*mesh)) else { continue };
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.draw(0..*n, k..k + 1);
                }
                Src::Props(r) => {
                    let Some(pb) = &prop_buf else { continue };
                    pass.set_vertex_buffer(0, pb.slice(..));
                    pass.draw(r.clone(), k..k + 1);
                }
            }
        }
        drop(pass);
        // every pixel's blur vector once, for the taps of the blur pass to read
        let motion = b.motion_pipes[msaa as usize].get_or_init(|| {
            fullscreen_pipeline(&self.device, "velocity motion", &b.shaders[msaa as usize], &b.layouts[msaa as usize], "vs_blur", "fs_motion", HDR, None)
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("velocity motion"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &vt.motion, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(motion);
        pass.set_bind_group(0, &vt.pre, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        cut
    }

    /// REMASTER water (16-water): copy the opaque scene (`work`, resolved after the opaque pass
    /// with MSAA; drawn into directly without; None = the copy is taken already), then draw the surfaces over the scene
    /// reading the copy and the depth (a read-only attachment, so it can be bound too): `draws` are (pipeline, mesh) in
    /// order: the wet road (#201 phase 2) and the water surface, each when there is one, or (#626 phase 3) the glass
    /// (#694 phase 2: its see-through panes first, with their light split stream).
    #[allow(clippy::too_many_arguments)]
    /// `rt`: the traced scene as group 4, for the see-through glass's traced pipelines (#739, `rt_see_pipes`) and the wet
    /// road's and the water's (#741, `rt_water_pipes`).
    #[allow(clippy::too_many_arguments)]
    fn water_pass(&self, enc: &mut wgpu::CommandEncoder, label: &str, wt: &WaterTargets, work: Option<&(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>, color: &wgpu::TextureView, depth: &wgpu::TextureView, draws: &[WaterDraw], rt: Option<&wgpu::BindGroup>, s: &GpuScene, v: &View) {
        if let Some(work) = work {
            enc.copy_texture_to_texture(work.0.as_image_copy(), wt.src.as_image_copy(), wt.src.size());
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: color, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: None, stencil_ops: None }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &s.bind, &[]);
        pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
        pass.set_bind_group(2, self.shadow_read(), &[]);
        pass.set_bind_group(3, &wt.bind, &[]);
        if let Some(b) = rt {
            pass.set_bind_group(4, b, &[]);
        }
        for &(pipe, buf, split, n) in draws {
            pass.set_pipeline(pipe);
            pass.set_vertex_buffer(0, buf.slice(..));
            if let Some(sb) = split {
                pass.set_vertex_buffer(1, sb.slice(..));
            }
            pass.draw(0..n, 0..1);
        }
    }

    /// REMASTER see-through glass (#694 phase 2, shader.wgsl `fs_glass_depth`): the depth of the pane texels the opaque
    /// pass left out, in a pass without a colour target, before the glass pass (which binds the depth to read it).
    fn glass_depth_pass(&self, enc: &mut wgpu::CommandEncoder, pipe: &wgpu::RenderPipeline, depth: &wgpu::TextureView, see: &[&GlassSee], s: &GpuScene, v: &View) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("see-through glass depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }), stencil_ops: None }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &s.bind, &[]);
        pass.set_bind_group(1, self.aniso_bind(v.remaster.anisotropy), &[]);
        pass.set_bind_group(2, self.shadow_read(), &[]);
        pass.set_pipeline(pipe);
        for g in see {
            pass.set_vertex_buffer(0, g.verts.slice(..));
            pass.draw(0..g.n, 0..1);
        }
    }

    /// REMASTER velocity blur (the second half): the gather blur from a copy of the scene back
    /// into it, then the late sparks.
    fn velocity_blur(&self, enc: &mut wgpu::CommandEncoder, t: &Targets, scene: &(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup), msaa: bool, hdr: bool, sparks: Option<(&wgpu::Buffer, u32)>) {
        let Some(vt) = &t.vblur else { return };
        let b = self.vel_blur();
        enc.copy_texture_to_texture(scene.0.as_image_copy(), vt.src.as_image_copy(), scene.0.size());
        let pipe = b.pipes[msaa as usize][hdr as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            fullscreen_pipeline(&self.device, "velocity blur", &b.shaders[msaa as usize], &b.layouts[msaa as usize], "vs_blur", "fs_blur", format, None)
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("velocity blur"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &scene.1, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &vt.bind, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        // REMASTER sparks over the blurred scene (09-remaster 9.16): light, so not smeared; hidden
        // by the world's depth (vblur.wgsl `fs_spark`)
        if let Some((buf, n)) = sparks {
            let pipe = b.spark_pipes[msaa as usize][hdr as usize].get_or_init(|| {
                let format = if hdr { HDR } else { self.color_format };
                spark_pipeline(&self.device, &b.shaders[msaa as usize], &b.layouts[msaa as usize], format)
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("late sparks"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &scene.1, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &vt.bind, &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(0..n, 0..1);
        }
    }

    /// REMASTER hologram podium emblem (#719, emblem_holo.wgsl): `holo_emblem::frame`'s pieces in world space over the
    /// resolved scene (`view`), no depth, both sides (the back face is the mirrored numeral): first the dark scrim, which
    /// darkens what is behind it, then the numeral and the rig, additive.
    fn emblem_pass(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, format: wgpu::TextureFormat, s: &GpuScene, e: &crate::holo_emblem::EmblemFrame, rect: Option<(f32, f32, f32, f32)>) {
        if e.glow.is_empty() && e.scrim.is_empty() {
            return;
        }
        let verts: Vec<Vertex> = e.scrim.iter().chain(&e.glow).copied().collect();
        let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("podium emblem"), contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let [add, dark] = self.emblem_pipes[(format == HDR) as usize].get_or_init(|| {
            let tri = wgpu::PrimitiveTopology::TriangleList;
            [
                late_holo_pipeline(&self.device, &self.src, format, tri, "vs_emblem", "fs_emblem", "podium emblem", ADD_BLEND),
                late_holo_pipeline(&self.device, &self.src, format, tri, "vs_emblem", "fs_emblem_scrim", "podium emblem scrim", DARKEN_BLEND),
            ]
        });
        let mut pass = fullscreen_target_pass(enc, "podium emblem", view, wgpu::LoadOp::Load);
        if let Some((x, y, w, h)) = rect {
            pass.set_viewport(x, y, w, h, 0.0, 1.0);
        }
        pass.set_bind_group(0, &s.bind, &[]);
        pass.set_bind_group(1, self.aniso_bind(1), &[]);
        pass.set_bind_group(2, self.shadow_read(), &[]);
        pass.set_vertex_buffer(0, buf.slice(..));
        let n = e.scrim.len() as u32;
        if n > 0 {
            pass.set_pipeline(dark);
            pass.draw(0..n, 0..1);
        }
        pass.set_pipeline(add);
        pass.draw(n..verts.len() as u32, 0..1);
    }

    /// REMASTER the Time Attack hologram (09-remaster 9.27) over the blurred scene: light that
    /// shows through walls, so the blur would gather it along the motion of whatever is behind it
    /// (long streaks off the screen's edges); the ghost's uniform slots start at `first`.
    #[allow(clippy::too_many_arguments)]
    fn late_holograms(&self, enc: &mut wgpu::CommandEncoder, scene: &(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup), s: &GpuScene, ghosts: &[(usize, Mat4)], first: usize, generated: bool, hdr: bool, anisotropy: u16) {
        if ghosts.is_empty() || first >= MAX_CARS {
            return;
        }
        let [fill, edges] = self.vel_blur().holo_pipes[hdr as usize].get_or_init(|| {
            let format = if hdr { HDR } else { self.color_format };
            [(wgpu::PrimitiveTopology::TriangleList, "fs_holo_fill"), (wgpu::PrimitiveTopology::LineList, "fs_holo")].map(|(t, e)| late_holo_pipeline(&self.device, &self.src, format, t, "vs_remaster", e, "late hologram", ADD_BLEND))
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("late hologram"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &scene.1, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(1, self.aniso_bind(anisotropy), &[]);
        pass.set_bind_group(2, self.shadow_read(), &[]);
        for (k, &(mesh, _)) in ghosts.iter().enumerate().take(MAX_CARS - first) {
            pass.set_bind_group(0, &s.car_binds[first + k], &[]);
            for (pipe, buf) in [(fill, s.car(mesh, generated)), (edges, s.holo_wires(mesh, generated))] {
                let Some((vb, n)) = buf else { continue };
                pass.set_pipeline(pipe);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
        }
    }

    fn history_target(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> History {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motion blur history"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion blur history"),
            layout: &self.blur_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&tex.create_view(&Default::default())) }],
        });
        History { tex, bind, valid: false }
    }

    /// design choice (09-remaster 9.1 rule 2): a window-sized copy of a finished frame for the
    /// F9 dissolve, filled by drawing into `Snapshot::view`.
    pub fn snapshot_target(&self, w: u32, h: u32) -> Snapshot {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dissolve snapshot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dissolve snapshot"),
            layout: &self.blur_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        Snapshot { size: (w, h), view, bind }
    }

    /// design choice: blend the snapshot over `target` with weight `alpha` (1 = all snapshot).
    pub fn draw_dissolve(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, snap: &Snapshot, alpha: f64) {
        let pipe = self.dissolve.get_or_init(|| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("dissolve shader"),
                source: wgpu::ShaderSource::Wgsl(crate::shaders::src("blur.wgsl")),
            });
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("dissolve"), bind_group_layouts: &[Some(&self.blur_layout)], immediate_size: 0 });
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("dissolve"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_blur"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_blur"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.color_format,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::OneMinusConstant, operation: wgpu::BlendOperation::Add },
                            alpha: wgpu::BlendComponent::REPLACE,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("dissolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_blend_constant(wgpu::Color { r: alpha, g: alpha, b: alpha, a: 1.0 });
        pass.set_bind_group(0, &snap.bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Render one frame offscreen and return tightly packed RGBA8 pixels.
    pub fn capture(&self, w: u32, h: u32, cam: &Camera, v: &View, f: &Frame) -> Vec<u8> {
        self.offscreen(w, h, |g, enc, target, depth| g.draw(enc, target, depth, (w, h), cam, v, f))
    }

    /// `capture` without the wait (see `offscreen_submit`).
    pub fn capture_submit(&self, w: u32, h: u32, cam: &Camera, v: &View, f: &Frame) -> Readback {
        self.offscreen_submit(w, h, |g, enc, target, depth| g.draw(enc, target, depth, (w, h), cam, v, f))
    }

    /// DEBUG: draw the next frames as view `k` (0 = the main window): its own targets and
    /// histories, so two windows of different sizes do not reset each other's TAA, blur and
    /// size-keyed targets. Pipelines and scene data are shared. Call between draws.
    pub fn select_view(&self, k: usize) {
        let now = self.view_now.get();
        if k == now {
            return;
        }
        let mut views = self.views.borrow_mut();
        if views.len() <= k.max(now) {
            views.resize_with(k.max(now) + 1, ViewState::default);
        }
        // the volumetric fog keeps one history: another view has none to blend with
        if let Some(vf) = self.volfog.get() {
            vf.reset();
        }
        views[now] = ViewState { targets: self.targets.take(), history: self.history.take(), prev_view: self.prev_view.take(), taa_frame: self.taa_frame.replace(0) };
        let next = std::mem::take(&mut views[k]);
        *self.targets.borrow_mut() = next.targets;
        *self.history.borrow_mut() = next.history;
        *self.prev_view.borrow_mut() = next.prev_view;
        self.taa_frame.set(next.taa_frame);
        self.view_now.set(k);
    }

    /// Render offscreen with `draw(gpu, encoder, colour target, depth)` and read back RGBA8.
    pub fn offscreen(&self, w: u32, h: u32, draw: impl FnOnce(&Self, &mut wgpu::CommandEncoder, &wgpu::TextureView, &wgpu::TextureView)) -> Vec<u8> {
        self.read(self.offscreen_submit(w, h, draw))
    }

    /// Submit an offscreen draw and its copy into a readback buffer, without waiting: `read` finishes it.
    /// Another draw may be submitted before the read (the Cine render keeps one frame in flight, #422).
    pub fn offscreen_submit(&self, w: u32, h: u32, draw: impl FnOnce(&Self, &mut wgpu::CommandEncoder, &wgpu::TextureView, &wgpu::TextureView)) -> Readback {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let depth = self.depth_view(w, h);
        let mut enc = self.device.create_command_encoder(&Default::default());
        draw(self, &mut enc, &tex.create_view(&Default::default()), &depth);
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let sub = self.queue.submit([enc.finish()]);
        // a failed map (a frame dropped unread, an early return) is reported by `read`, not here
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        Readback { buf, sub, w, h, row }
    }

    /// Wait for a submitted offscreen frame (only that one, not a later submit) and return tightly packed RGBA8.
    pub fn read(&self, rb: Readback) -> Vec<u8> {
        let Readback { buf, sub, w, h, row } = rb;
        self.device.poll(wgpu::PollType::Wait { submission_index: Some(sub), timeout: None }).expect("device poll");
        let mapped = match buf.slice(..).get_mapped_range() {
            Ok(m) => m,
            // the map callback had not run when the submission finished: wait for everything
            Err(_) => {
                self.device.poll(wgpu::PollType::wait_indefinitely()).expect("device poll");
                buf.slice(..).get_mapped_range().expect("mapped range")
            }
        };
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            px.extend_from_slice(&mapped[y * row as usize..][..(w * 4) as usize]);
        }
        px
    }

    /// DEBUG: the Enhanced paint's env cube as drawn last (`draw_probe`), RGBA8 as one vertical
    /// strip of its six faces in wgpu order (+X -X +Y -Y +Z -Z, view space; each face x-mirrored
    /// by the flipped projection): (width, height, pixels). motorview `--env-cube` (#196).
    pub fn env_cube(&self) -> (u32, u32, Vec<u8>) {
        let (w, faces) = (PROBE_SIZE, 6u32);
        // PROBE_SIZE * 8 bytes (RGBA16F) is a multiple of 256, so the rows need no repacking
        let row = w * 8;
        let out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("env cube readback"),
            size: (row * w * faces) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.probe.tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(w) },
            },
            wgpu::Extent3d { width: w, height: w, depth_or_array_layers: faces },
        );
        self.queue.submit([enc.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map readback buffer"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("device poll");
        // the linear HDR light as a gamma-encoded RGBA8 image (clamped at 1)
        let px = out
            .slice(..)
            .get_mapped_range()
            .expect("mapped range")
            .as_chunks::<8>()
            .0
            .iter()
            .flat_map(|t| {
                let c = |k: usize| {
                    let v = half::f16::from_le_bytes([t[k * 2], t[k * 2 + 1]]).to_f32();
                    (v.clamp(0.0, 1.0).powf(1.0 / GAMMA) * 255.0 + 0.5) as u8
                };
                [c(0), c(1), c(2), 255]
            })
            .collect();
        (w, w * faces, px)
    }
}

/// An offscreen frame whose draw and copy are submitted and whose buffer is being mapped (`Gpu::offscreen_submit`).
pub struct Readback {
    buf: wgpu::Buffer,
    sub: wgpu::SubmissionIndex,
    w: u32,
    h: u32,
    row: u32,
}

/// The UI pipeline: CLASSIC `vs_ui` / `fs_ui`, or with `sharp` the REMASTER sharp HUD
/// (`fs_ui_remaster`, the field atlas at binding 3, `UiVertex::aux`).
/// DEBUG (#398, `Gpu::rebuild_shaders`): compile every shader source the renderer builds (each
/// depth kind of the `DEPTH_TEX` ones) under a validation error scope. Ok(number of sources), or
/// the first compile error.
fn check_shaders(device: &wgpu::Device) -> Result<usize, String> {
    use crate::shaders::{scene, src};
    let depth = ["texture_depth_2d", "texture_depth_multisampled_2d"];
    let mut all: Vec<(&str, String)> = vec![("shader.wgsl", scene())];
    for f in ["grass.wgsl", "holofrost.wgsl", "rain.wgsl"] {
        all.push((f, format!("{}\n{}", scene(), src(f))));
    }
    for ty in depth {
        all.push(("water.wgsl", format!("{}\n{}\n{}\n{}", scene(), src("water.wgsl").replace("DEPTH_TEX", ty), src("wet.wgsl"), src("glass_ssr.wgsl"))));
        all.push(("soft.wgsl", format!("{}\n{}\n{}", scene(), src("soft.wgsl").replace("DEPTH_TEX", ty), src("beam.wgsl"))));
        for f in ["flarevis.wgsl", "ssao.wgsl", "volfog.wgsl", "dof.wgsl"] {
            all.push((f, src(f).replace("DEPTH_TEX", ty)));
        }
        all.push(("vblur.wgsl", src("vblur.wgsl").replace("DEPTH_TEX", ty).replace("MAX_CARS", &VEL_MAX.to_string())));
    }
    all.push(("ui.wgsl", format!("{}{}", crate::revmeter::wgsl(), src("ui.wgsl"))));
    // REMASTER ray tracing (#625): the scene shader with rt.wgsl, where the device can compile ray queries
    if device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        all.push(("rt.wgsl", crate::shaders::scene_rt()));
        // (#739) and the see-through glass's traced water module
        for msaa in [false, true] {
            all.push(("glass_ssr.wgsl", water_rt_text(msaa)));
        }
    }
    for f in ["blur.wgsl", "trail.wgsl", "scenefrost.wgsl", "underwater.wgsl", "glow.wgsl", "studioaa.wgsl", "aa.wgsl", "taa.wgsl", "smaa.wgsl", "post.wgsl", "lens.wgsl", "bloom.wgsl", "atmosphere.wgsl", "cumulus.wgsl", "ocean_fft.wgsl"] {
        all.push((f, src(f).into_owned()));
    }
    for (name, text) in &all {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(name), source: wgpu::ShaderSource::Wgsl(text.as_str().into()) });
        if let Some(e) = pollster::block_on(scope.pop()) {
            // the compiler's message and the source line it quotes, without wgpu's wrapping
            let e = e.to_string();
            let keep = |t: &str| !t.is_empty() && t != "│" && t != "Validation Error" && t != "Caused by:" && !t.starts_with("In Device::");
            let detail: Vec<&str> = e.lines().map(str::trim_end).filter(|l| keep(l.trim())).take(4).collect();
            return Err(format!("{name}: {}", detail.join("\n")));
        }
    }
    Ok(all.len())
}

fn ui_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat, sharp: bool) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    ui_pipeline_for(device, color_format, sharp, None)
}

/// `ui_pipeline` for another target format; `reuse`: the bind group layout of a pipeline it
/// shares bind groups with
fn ui_pipeline_for(device: &wgpu::Device, color_format: wgpu::TextureFormat, sharp: bool, reuse: Option<&wgpu::BindGroupLayout>) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ui shader"),
        // the REMASTER rev meter's spine table goes in front of the shader (revmeter.rs)
        source: wgpu::ShaderSource::Wgsl(format!("{}{}", crate::revmeter::wgsl(), crate::shaders::src("ui.wgsl")).into()),
    });
    let fields = wgpu::BindGroupLayoutEntry {
        binding: 3,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    };
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    let rev_look = wgpu::BindGroupLayoutEntry {
        binding: 4,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    entries.extend(sharp.then_some(fields));
    entries.extend(sharp.then_some(rev_look));
    let layout = reuse.cloned().unwrap_or_else(|| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("ui"), entries: &entries }));
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("ui"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let classic_attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4];
    let sharp_attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4];
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ui"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(if sharp { "vs_ui_remaster" } else { "vs_ui" }),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<UiVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: if sharp { &sharp_attrs } else { &classic_attrs },
            })],
        },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(if sharp { "fs_ui_remaster" } else { "fs_ui" }),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: color_format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipe, layout)
}


/// A finished frame kept for the F9 dissolve (`Gpu::snapshot_target`).
pub struct Snapshot {
    pub size: (u32, u32),
    pub view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

/// MotionBlur: the history texture bound at 0.
fn blur_bind_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("motion blur"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    })
}

/// MotionBlur: a full-screen triangle that blends the previous frame (bound at 0) over the sky
/// with the blend constant as its weight.
fn blur_pipeline(device: &wgpu::Device, src: &PipeSrc, color_format: wgpu::TextureFormat, samples: u32) -> wgpu::RenderPipeline {
    let shader = &src.blur_shader;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("motion blur"),
        layout: Some(&src.blur_layout),
        vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_blur"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        // drawn inside the main pass, like the sky: depth Always, no depth write
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_blur"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::OneMinusConstant, operation: wgpu::BlendOperation::Add },
                    alpha: wgpu::BlendComponent::REPLACE,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A float texture binding (`Float { filterable }`) of a bind group layout.
fn tex_entry(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

/// REMASTER water: group 3 over a scene copy and its depth (water.wgsl's bindings)
#[allow(clippy::too_many_arguments)]
fn water_bind(d: &wgpu::Device, layout: &wgpu::BindGroupLayout, scene: &wgpu::TextureView, depth: &wgpu::TextureView, w: &WaterParts, fog: &wgpu::TextureView) -> wgpu::BindGroup {
    let view = |binding, v| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) };
    let sampler = |binding, s| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::Sampler(s) };
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water"),
        layout,
        entries: &[view(0, scene), view(1, depth), view(2, &w.normal), view(3, &w.foam), sampler(4, &w.sampler), view(5, fog), view(6, &w.film), view(13, &w.ocean.view), sampler(14, &w.repeat)],
    })
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}

fn clamp_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor { label: Some(label), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() })
}

/// A full-screen triangle pipeline (`vs` / `fs` of `shader`) into one colour target.
#[allow(clippy::too_many_arguments)]
/// REMASTER sparks over the blurred scene: additive streak quads (the `Vertex` layout's position,
/// uv, colour and normal: #757 VTOL jets ride with them) with vblur.wgsl's `vs_spark` / `fs_spark`, depth-tested by hand.
fn spark_pipeline(device: &wgpu::Device, shader: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("late sparks"), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("late sparks"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_spark"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Float32x3],
            })],
        },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_spark"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent::OVER }), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// REMASTER the Time Attack hologram over the blurred scene (`late_holograms`): `scene_pipes`'
/// `Pass::Holo` / `Pass::HoloFill` without the depth (theirs is `Always`) or MSAA (the scene is resolved).
/// light added over the scene (the holograms)
const ADD_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
    alpha: wgpu::BlendComponent::OVER,
};
/// REMASTER (#719): the scene darkened by the source's alpha, its own alpha kept (the podium emblem's scrim)
const DARKEN_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
    alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
};

#[allow(clippy::too_many_arguments)]
fn late_holo_pipeline(device: &wgpu::Device, src: &PipeSrc, format: wgpu::TextureFormat, topology: wgpu::PrimitiveTopology, vs: &str, entry: &str, label: &str, blend: wgpu::BlendState) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&src.remaster_layout),
        vertex: wgpu::VertexState {
            module: &src.shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &SCENE_ATTRS })],
        },
        primitive: wgpu::PrimitiveState { topology, cull_mode: None, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &src.shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// REMASTER: a pass over the drawn scene (colour and depth loaded) for what follows the opaque meshes;
/// the last one resolves the multisampled colour, the earlier ones keep it.
/// A colour-only render pass over the whole of `view` (the glow's and the frosted hologram's passes).
fn fullscreen_target_pass<'e>(enc: &'e mut wgpu::CommandEncoder, label: &str, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn overlay_pass<'e>(enc: &'e mut wgpu::CommandEncoder, label: &str, color: &wgpu::TextureView, depth: &wgpu::TextureView, resolve: Option<&wgpu::TextureView>, last: bool, keep_depth: bool) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: resolve,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: if resolve.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store } },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: if keep_depth || !last { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard } }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// REMASTER soft particles (#201 phase 4): the main view's smoke and rain between the overlays, the colour kept, the depth
/// attached read-only (so `fs_smoke_soft` can read it, as the water pass does).
fn soft_pass<'e>(enc: &'e mut wgpu::CommandEncoder, color: &wgpu::TextureView, depth: &wgpu::TextureView) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("soft particles"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: color, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: None, stencil_ops: None }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn fullscreen_pipeline(device: &wgpu::Device, label: &str, shader: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, vs: &str, fs: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// REMASTER anti-aliasing passes (aa.wgsl): the SSAA downsample and FXAA.
fn aa_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Aa {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("aa shader"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::src("aa.wgsl")),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("aa"),
        entries: &[tex_entry(0, true), sampler_entry(1), uniform_entry(2)],
    });
    let down = [color_format, HDR].map(|f| fullscreen_pipeline(device, "ssaa down", &shader, &layout, "vs_aa", "fs_down", f, None));
    let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("aa globals"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let fxaa = fullscreen_pipeline(device, "fxaa", &shader, &layout, "vs_aa", "fs_fxaa", color_format, None);
    Aa { layout, sampler: clamp_sampler(device, "aa"), uniform, down, fxaa }
}

/// REMASTER TAA (taa.wgsl): bindings 0-1 are the current image and the history, 2 the motion,
/// 3 the history's sampler, 4 the globals.
fn taa_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Taa {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("taa shader"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::src("taa.wgsl")),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("taa"),
        entries: &[tex_entry(0, true), tex_entry(1, true), tex_entry(2, true), sampler_entry(3), uniform_entry(4)],
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("taa globals"), size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let pipes = |label, fs| [color_format, HDR].map(|f| fullscreen_pipeline(device, label, &shader, &layout, "vs_taa", fs, f, None));
    Taa { resolve: pipes("taa resolve", "fs_taa"), sharpen: pipes("taa sharpen", "fs_sharpen"), layout, sampler: clamp_sampler(device, "taa"), uniform }
}

/// REMASTER SMAA (smaa.wgsl): bindings 0-2 are the tonemapped image, the edges and the weights
/// (each pass reads the ones before it), 3 the preset.
fn smaa_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Smaa {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("smaa shader"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::src("smaa.wgsl")),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("smaa"),
        entries: &[tex_entry(0, true), tex_entry(1, true), tex_entry(2, true), uniform_entry(3)],
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("smaa preset"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let pipe = |label, fs, format| fullscreen_pipeline(device, label, &shader, &layout, "vs_smaa", fs, format, None);
    Smaa {
        edges: pipe("smaa edges", "fs_edges", wgpu::TextureFormat::Rg8Unorm),
        weights: pipe("smaa weights", "fs_weights", wgpu::TextureFormat::Rgba8Unorm),
        blend: pipe("smaa blend", "fs_blend", color_format),
        layout,
        uniform,
    }
}

/// REMASTER post pass: a full-screen triangle from the resolved scene (0) to the target, with
/// the options (1: frame number for the grain, grade, vignette, grain; exposure, bloom
/// weight, tonemapper) and the bloom chain's top mip (2, 3).
fn post_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Post {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("post shader"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::src("post.wgsl")),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("post"),
        entries: &[tex_entry(0, false), uniform_entry(1), tex_entry(2, true), sampler_entry(3)],
    });
    let pipe = fullscreen_pipeline(device, "post", &shader, &layout, "vs_post", "fs_post", color_format, None);
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("post globals"),
        size: 32,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let no_bloom = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("no bloom"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default());
    Post { pipe, layout, uniform, no_bloom, sampler: clamp_sampler(device, "post") }
}

/// REMASTER bloom: downsample (the first one thresholded) and additive upsample pipelines,
/// all into `HDR` mips; bind group = source texture, sampler, (threshold, knee).
fn bloom_pipeline(device: &wgpu::Device) -> Bloom {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("bloom shader"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::src("bloom.wgsl")),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bloom"),
        entries: &[tex_entry(0, true), sampler_entry(1), uniform_entry(2)],
    });
    let add = wgpu::BlendState {
        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        alpha: wgpu::BlendComponent::REPLACE,
    };
    Bloom {
        first: fullscreen_pipeline(device, "bloom prefilter", &shader, &layout, "vs_bloom", "fs_prefilter", HDR, None),
        down: fullscreen_pipeline(device, "bloom down", &shader, &layout, "vs_bloom", "fs_down", HDR, None),
        up: fullscreen_pipeline(device, "bloom up", &shader, &layout, "vs_bloom", "fs_up", HDR, Some(add)),
        layout,
        sampler: clamp_sampler(device, "bloom"),
        uniform: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bloom globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
    }
}

/// REMASTER ambient occlusion: the GTAO and blur pipelines (half-size `SSAO_FORMAT` targets); the
/// multiply is built per sample count and output on first use (`Gpu::ssao_apply`).
fn ssao_pipeline(device: &wgpu::Device) -> Ssao {
    let shaders = [false, true].map(|msaa| {
        let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("ssao shader"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("ssao.wgsl").replace("DEPTH_TEX", ty).into()) })
    });
    let gtao_layouts = [false, true].map(|msaa| {
        let depth = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("ssao"), entries: &[uniform_entry(0), depth] })
    });
    let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("ssao blur"), entries: &[tex_entry(2, false)] });
    let apply_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("ssao apply"), entries: &[uniform_entry(0), tex_entry(2, true), sampler_entry(3)] });
    let gtao = [0, 1].map(|k| fullscreen_pipeline(device, "ssao", &shaders[k], &gtao_layouts[k], "vs_full", "fs_gtao", SSAO_FORMAT, None));
    Ssao {
        blur_h: fullscreen_pipeline(device, "ssao blur h", &shaders[0], &blur_layout, "vs_full", "fs_blur_h", SSAO_FORMAT, None),
        blur_v: fullscreen_pipeline(device, "ssao blur v", &shaders[0], &blur_layout, "vs_full", "fs_blur_v", SSAO_FORMAT, None),
        shaders,
        gtao_layouts,
        gtao,
        blur_layout,
        apply_layout,
        apply: Default::default(),
        uniform: device.create_buffer(&wgpu::BufferDescriptor { label: Some("ssao globals"), size: SSAO_UNIFORM, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
        sampler: clamp_sampler(device, "ssao"),
    }
}

/// REMASTER cine depth of field (dof.wgsl, #421): the CoC pre-pass per depth kind and the gather per scene format; the
/// gather keeps the scene's alpha (the captures' alpha is untouched).
fn dof_pipeline(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> DofPipes {
    let shaders = [false, true].map(|msaa| {
        let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("dof shader"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("dof.wgsl").replace("DEPTH_TEX", ty).into()) })
    });
    let coc_layouts = [false, true].map(|msaa| {
        let depth = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("dof coc"), entries: &[tex_entry(0, false), depth, uniform_entry(2)] })
    });
    let gather_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("dof gather"), entries: &[tex_entry(0, false), uniform_entry(2)] });
    let keep_alpha = wgpu::BlendState {
        color: wgpu::BlendComponent::REPLACE,
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
    };
    DofPipes {
        coc: [0, 1].map(|k| fullscreen_pipeline(device, "dof coc", &shaders[k], &coc_layouts[k], "vs_dof", "fs_coc", HDR, None)),
        gather: [color_format, HDR].map(|f| fullscreen_pipeline(device, "dof gather", &shaders[0], &gather_layout, "vs_dof", "fs_dof", f, Some(keep_alpha))),
        coc_layouts,
        gather_layout,
        uniform: device.create_buffer(&wgpu::BufferDescriptor { label: Some("dof globals"), size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
    }
}

/// REMASTER velocity blur: the car velocity pass (vertex positions only, own depth, into `HDR`)
/// and the shader / layout per depth kind; the blur pipelines are built on first use.
fn vel_blur_pipeline(device: &wgpu::Device) -> VelBlur {
    let shaders = [false, true].map(|msaa| {
        let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("velocity blur shader"),
            source: wgpu::ShaderSource::Wgsl(crate::shaders::src("vblur.wgsl").replace("DEPTH_TEX", ty).replace("MAX_CARS", &VEL_MAX.to_string()).into()),
        })
    });
    let layouts = [false, true].map(|msaa| {
        let depth = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("velocity blur"),
            entries: &[tex_entry(0, true), sampler_entry(1), depth, tex_entry(3, false), wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ..uniform_entry(4) }, tex_entry(5, false), tex_entry(8, false)],
        })
    });
    let buffer = |label| {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: (2 * VEL_MAX * 64) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    };
    let cars = buffer("car velocity matrices");
    let vel_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("car velocity"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }],
    });
    let bind = |buf: &wgpu::Buffer| {
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("car velocity"), layout: &vel_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }] })
    };
    let vel_bind = bind(&cars);
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("car velocity"), bind_group_layouts: &[Some(&vel_layout)], immediate_size: 0 });
    let pipe = |label, fs| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shaders[0],
                entry_point: Some("vs_vel"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shaders[0],
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let vel_pipe = pipe("car velocity", "fs_vel");
    VelBlur {
        vel_pipe,
        vel_bind,
        cars,
        shaders,
        layouts,
        pipes: Default::default(),
        motion_pipes: Default::default(),
        motion_dummy: device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("velocity motion dummy"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default()),
        spark_pipes: Default::default(),
        holo_pipes: Default::default(),
        uniform: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("velocity blur globals"),
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        sampler: clamp_sampler(device, "velocity blur"),
    }
}

#[cfg(test)]
mod cascade_box_tests {
    use super::*;

    /// #725: a cascade's depth range starts at the corner of the world's box nearest the sun, so a caster past it (a tall
    /// cliff's top under a steep sun; a cliff beyond the world's edge on the sun's side under a low one) lay nearer the
    /// sun than the near plane, was clipped and cast no shadow. With the fill's box joined (`box_union`, `bounds_of`) it
    /// lies inside the range.
    #[test]
    fn cascade_depth_range_holds_a_fill_outside_the_world_box() {
        let corners: [Vec3; 8] = std::array::from_fn(|i| Vec3::new(if i & 1 == 0 { -30.0 } else { 30.0 }, if i & 2 == 0 { 0.0 } else { 12.0 }, if i & 4 == 0 { -30.0 } else { 30.0 }));
        let world = (Vec3::new(-400.0, -5.0, -400.0), Vec3::new(400.0, 25.0, 400.0));
        let v = |p: Vec3| Vertex { pos: p.into(), uv: [0.0; 2], color: [1.0; 4], layer: 0.0, normal: [0.0, 1.0, 0.0], env: 0.0 };
        // (the sun, how far towards it from the view the caster stands)
        for (sun, far) in [(Vec3::new(0.1, 1.0, 0.05), 140.0), (Vec3::new(0.9, 0.3, 0.2), 700.0)] {
            let sun = sun.normalize();
            let top = Vec3::new(0.0, 6.0, 0.0) + sun * far;
            let fill = [v(top - Vec3::splat(15.0)), v(top + Vec3::splat(15.0))];
            let depth_of = |b: (Vec3, Vec3)| cascade_fit(&corners, b, sun).unwrap().0.project_point3(top).z;
            let (before, after) = (depth_of(world), depth_of(box_union(world, bounds_of(&fill))));
            assert!(before < 0.0, "outside the old range: {before}");
            assert!((0.0..=1.0).contains(&after), "inside the new one: {after}");
        }
        assert_eq!(box_union(world, None), world);
        assert_eq!(bounds_of(&[]), None);
    }
}

#[cfg(test)]
mod sun_gain_tests {
    use super::{placed_gain, SunGain};
    use crate::atmosphere::Baked;

    fn baked(sun: [f32; 3], ambient: f32) -> Baked {
        let mut sh = [[0.0; 3]; 9];
        sh[0] = [ambient; 3];
        Baked { horizon: [0.1; 3], sh, sun }
    }

    /// #636: the track's own sun keeps its light exactly; a sun under the horizon gives none; the fade runs 0 at 0 degrees
    /// to full at `SUN_HORIZON_FADE`
    #[test]
    fn placed_gain_keeps_own_sun_and_fades() {
        let own = baked([2.0, 1.8, 1.5], 0.4);
        assert_eq!(placed_gain(&own, 16.0, &own, 16.0), SunGain { sun: [1.0; 3], ambient: 1.0 });
        let set = placed_gain(&own, 16.0, &baked([0.0; 3], 0.1), -2.0);
        assert_eq!(set.sun, [0.0; 3]);
        assert!((set.ambient - 0.25).abs() < 1e-6);
        let low = baked([1.0, 0.6, 0.2], 0.3);
        let at = |el: f32| placed_gain(&own, 16.0, &low, el).sun[0];
        assert_eq!(at(0.0), 0.0);
        assert!(at(1.0) > 0.0 && at(1.0) < at(2.0) && at(2.0) < at(3.0));
        assert_eq!(at(3.0), at(10.0));
        // warmer: red keeps more than blue
        let g = placed_gain(&own, 16.0, &low, 4.0).sun;
        assert!(g[0] > g[2]);
    }
}

#[cfg(test)]
mod mip_tests {
    use super::mips_of;

    /// The mip chain by the plain per-texel formula (what `mips_of` was before it walked rows).
    fn reference(layer: &[u8], size: usize) -> Vec<Vec<u8>> {
        let mut out = vec![layer.to_vec()];
        let mut size = size;
        while size > 1 {
            let prev = out.last().unwrap();
            let half = size / 2;
            let mut next = vec![0u8; half * half * 4];
            for y in 0..half {
                for x in 0..half {
                    for c in 0..4 {
                        let at = |dx: usize, dy: usize| prev[((2 * y + dy) * size + 2 * x + dx) * 4 + c] as u32;
                        next[(y * half + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8;
                    }
                }
            }
            out.push(next);
            size = half;
        }
        out
    }

    #[test]
    fn mip_chain_matches_the_per_texel_formula() {
        let mut seed = 12345u32;
        let px: Vec<u8> = (0..16 * 16 * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        assert_eq!(mips_of(&px, 16), reference(&px, 16));
    }
}

#[cfg(test)]
mod glenz_tests {
    use super::glenz_uv;
    use glam::Vec3;

    /// #549: the traced Reflection map UV at hand-computed points (05-formats "Glenz car shading")
    #[test]
    fn glenz_uv_hits_the_ellipsoid() {
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
        // straight back along +z from the centre: h = (0, 0, 5.5 √2), u = 0.1945 (π/2 + 1), v = 0.1945 h.z + 0.03 odo
        let uv = glenz_uv(Vec3::ZERO, Vec3::Z, Vec3::new(0.0, 0.0, 10.0), 2.0);
        assert!(close(uv, [0.500_09, 0.1945 * 5.5 * 2f32.sqrt() + 0.06]), "{uv:?}");
        // along +x: h.x = 5.5, x = -1, the series' end (u spans about 0.17..0.83)
        let uv = glenz_uv(Vec3::ZERO, Vec3::X, Vec3::new(10.0, 0.0, 0.0), 0.0);
        assert!(close(uv, [0.1945 * (std::f32::consts::FRAC_PI_2 + 1.0 + 1.688_095), 0.0]), "{uv:?}");
        let uv = glenz_uv(Vec3::ZERO, Vec3::NEG_X, Vec3::new(-10.0, 0.0, 0.0), 0.0);
        assert!(close(uv, [0.1945 * (std::f32::consts::FRAC_PI_2 + 1.0 - 1.688_095), 0.0]), "{uv:?}");
        // outside the ellipsoid, reflected away from it: no hit ahead, u = v = odo
        assert_eq!(glenz_uv(Vec3::new(10.0, 0.0, 0.0), Vec3::X, Vec3::new(20.0, 0.0, 0.0), 7.0), [7.0, 7.0]);
    }
}

#[cfg(test)]
mod dof_tests {
    use super::*;

    #[test]
    fn coc_follows_the_thin_lens() {
        // 90 degrees at zoom 4: tan = 0.25, f = 18 mm / 0.25 = 72 mm; f/2.8 focused at 20 m, 1920 px:
        // f^2 / (N (s - f)) = 0.005184 / (2.8 * 19.928) = 92.9 um on a 36 mm sensor = 4.95 px at infinity
        let k = dof_coc_scale(0.25, 2.8, 20.0, 1920.0);
        assert!((k - 4.955).abs() < 0.01, "{k}");
        // twice the focal length: four times the blur; a stop down (f/5.6): half; twice the image: twice the pixels
        assert!((dof_coc_scale(0.125, 2.8, 20.0, 1920.0) / k - 4.0).abs() < 0.05);
        assert!((dof_coc_scale(0.25, 5.6, 20.0, 1920.0) / k - 0.5).abs() < 1e-4);
        assert!((dof_coc_scale(0.25, 2.8, 20.0, 3840.0) / k - 2.0).abs() < 1e-4);
        // a focus inside the focal length is held just outside it (finite)
        assert!(dof_coc_scale(0.25, 2.8, 0.01, 1920.0).is_finite());
    }
}

#[cfg(test)]
mod live_paint_tests {
    use super::*;
    use crate::scene::Finish;

    #[test]
    fn stock_colours_map_to_the_new_ones_as_emitted_and_only_the_pulsed_zone_gains() {
        let own = [[255, 50, 40], [255, 255, 255], [40, 40, 40]];
        let p = LivePaint { to: [Some([98, 46, 234]), None, Some([0, 0, 0])], pulse: Some((1, 0.3)), finish: [Finish::Gloss, Finish::Metallic, Finish::Pearl] };
        let rows = paint_rows(&p, own, [1.2, 1.0, 1.0]);
        // ObjectBrightness scales both sides without a clamp, as `scene::emit` writes the lit faces (`rgba_obj`, #317)
        assert_eq!(rows[0], [255.0 * 1.2 / 255.0, 50.0 / 255.0, 40.0 / 255.0, 1.0]);
        assert_eq!(rows[3], [98.0 * 1.2 / 255.0f32, 46.0 / 255.0, 234.0 / 255.0, 0.0]);
        // None keeps the stock colour (a no-op test that still carries the zone's pulse)
        assert_eq!(rows[4], [255.0 * 1.2 / 255.0, 1.0, 1.0, 0.3]);
        assert_eq!(rows[5], [0.0, 0.0, 0.0, 0.0]);
        // on; gloss, Metallic and Pearl zones
        assert_eq!(rows[..3].iter().map(|r| r[3]).collect::<Vec<_>>(), [1.0, 2.0, 3.0]);
    }
}

#[cfg(test)]
mod lamp_shadow_tests {
    /// #649: the cover boxes in reach of the eye, at most `MAX_COVERS` nearest, go to the shaders in file order.
    #[test]
    fn pack_covers_keeps_the_nearest_in_file_order() {
        use crate::procgen::fill::{Cover, CoverRain, CoverShade, HideBox};
        let at = |x: f32| Cover { at: HideBox { centre: [x, 0.0, 0.0], size: [2.0, 2.0, 2.0], yaw: 0.0 }, rain: CoverRain::Covered, shade: CoverShade::Auto, casts: false };
        let mut list: Vec<Cover> = (0..MAX_COVERS + 4).rev().map(|k| at(k as f32 * 10.0)).collect();
        list.push(at(5000.0));
        let (rows, n) = pack_covers(&list, Vec3::ZERO, 1000.0);
        assert_eq!(n, MAX_COVERS);
        let xs: Vec<f32> = (0..n).map(|k| rows[k * COVER_ROWS][0]).collect();
        let want: Vec<f32> = (0..MAX_COVERS).rev().map(|k| k as f32 * 10.0).collect();
        assert_eq!(xs, want, "the far ones dropped, the file order kept");
        assert_eq!(pack_covers(&[], Vec3::ZERO, 1000.0).1, 0);
        // a box that only casts a shadow takes no slot, one that casts and forces does
        let casts = Cover { rain: CoverRain::Auto, casts: true, ..at(0.0) };
        assert_eq!(pack_covers(&[casts, at(5.0), Cover { casts: true, ..at(10.0) }], Vec3::ZERO, 1000.0).1, 2);
    }

    use super::*;

    fn lamp(x: f32) -> LampLight {
        LampLight { pos: Vec3::new(x, 6.0, 0.0), range: 15.0, dir: Vec3::NEG_Y, spread: None, rgb: [1.0, 1.0, 1.0], world: false }
    }

    #[test]
    fn matrix_maps_the_ground_below_to_the_centre() {
        let (view, max) = lamp_shadow_view(Vec3::new(3.0, 6.0, 2.0), Vec3::NEG_Y, 65.0);
        let m = perspective_bounds(view, max, 15.0);
        let c = m * glam::Vec4::new(3.0, 0.0, 2.0, 1.0);
        let (x, y, z) = (c.x / c.w, c.y / c.w, c.z / c.w);
        assert!(x.abs() < 1e-4 && y.abs() < 1e-4, "{x} {y}");
        assert!(z > 0.0 && z < 1.0, "{z}");
    }

    /// #687 phase 2: a hide box takes the halos, original lamps and pools inside it (grown by `HIDE_GROW`) and nothing else;
    /// without boxes, or with none inside, nothing is masked (the old draw, same bits).
    #[test]
    fn hide_lights_take_what_is_in_the_box() {
        use crate::procgen::fill::HideBox;
        let halo = |p: Vec3| HaloInst { p0: p - Vec3::X * 0.25, p1: p + Vec3::X * 0.25, rgb: [1.0; 3], layer: 0.0, flags: 0, texture: 0, dir: Vec3::ZERO, tint: [1.0; 3], pull: 0.0, strip: HaloStrip::None, size: 1.0 };
        let lamp = |p: Vec3| LampLight { pos: p, range: 20.0, dir: Vec3::NEG_Y, spread: None, rgb: [1.0; 3], world: false };
        let pool = |p: Vec3| crate::lightsplit::Pool { pos: p, range: 25.0, colour: Vec3::ONE, intensity: 1.0 };
        // a post at game (10, 0, 20) = view (10, 0, -20), 8 m tall; its head 7.5 m up, its pool 1.2 m under the head
        let b = HideBox { centre: [10.0, 0.0, 20.0], size: [0.6, 8.0, 0.6], yaw: 0.0 };
        let (head, other) = (Vec3::new(10.4, 7.5, -20.0), Vec3::new(40.0, 7.5, -20.0));
        // #689: the MYW lights: the head's positive light goes, authored shade in the box and a light elsewhere stay
        let myw = |p: Vec3, scale: f32| crate::scene::ViewLight { pos: p, range: 25.0, rgb: [1.0; 3], scale };
        let lights = [myw(other, 1.0), myw(head - Vec3::Y * 1.2, 1.0), myw(head, -1.0)];
        let h = hide_lights(&[b], &[halo(head), halo(other)], &[lamp(other), lamp(head)], &[pool(head - Vec3::Y * 1.2), pool(other)], &lights);
        assert_eq!(h.halos.as_ref().map(|v| v.len()), Some(1));
        assert_eq!((h.lamp_off, h.pool_off, h.myw_off), (vec![false, true], vec![true, false], vec![false, true, false]));
        let none = hide_lights(&[], &[halo(head)], &[lamp(head)], &[pool(head)], &lights);
        assert!(none.halos.is_none() && none.lamp_off.is_empty() && none.pool_off.is_empty() && none.myw_off.is_empty());
        let far = hide_lights(&[HideBox { centre: [500.0, 0.0, 0.0], ..b }], &[halo(head)], &[lamp(head)], &[pool(head)], &lights);
        assert!(far.halos.is_none() && far.lamp_off.is_empty() && far.pool_off.is_empty() && far.myw_off.is_empty());
    }

    /// #689: `set_myw` leaves the lights a hide box took away out before its cut, and with no mask writes what it did.
    #[test]
    fn set_myw_skips_hidden_lights() {
        let light = |x: f32| crate::scene::ViewLight { pos: Vec3::new(x, 5.0, 0.0), range: 20.0, rgb: [1.0; 3], scale: 1.0 };
        let mut pl = PointLights::default();
        pl.lights = (0..MAX_MYW + 2).map(|i| light(i as f32)).collect();
        let idx: Vec<u16> = (0..pl.lights.len() as u16).collect();
        let mut g: Globals = bytemuck::Zeroable::zeroed();
        set_myw(&mut g, &pl, &idx, true, &[]);
        assert_eq!(g.myw_n[0] as usize, MAX_MYW);
        assert_eq!(g.myw[2], myw_rows(&pl.lights[1])[0]);
        let mut off = vec![false; pl.lights.len()];
        off[1] = true;
        set_myw(&mut g, &pl, &idx, true, &off);
        assert_eq!(g.myw_n[0] as usize, MAX_MYW);
        assert_eq!((g.myw[2], g.myw[2 * (MAX_MYW - 1)]), (myw_rows(&pl.lights[2])[0], myw_rows(&pl.lights[MAX_MYW])[0]));
    }

    #[test]
    fn select_prefers_held_lamps_and_caps_layers() {
        let lamps: Vec<LampLight> = (0..8).map(|i| lamp(i as f32 * 20.0)).collect();
        let t = LampLightTune::default();
        // a car under each lamp, all near the camera
        let cars: Vec<Vec3> = (0..8).map(|i| Vec3::new(i as f32 * 20.0, 0.0, 0.0)).collect();
        let mut a = SpotAlloc::default();
        let w = spot_select(&lamps, &[], &a, &cars, Vec3::new(0.0, 1.0, 0.0), &t);
        assert_eq!(w.len(), LAMP_LAYERS.min(w.len()));
        // only lamps with a car within `distance` of the camera count, nearest first
        assert_eq!(w[0], 0);
        a.step(&w, 0.0);
        assert!(a.layer_of(w[0]).is_some());
        // no car in any cone: nothing wanted
        assert!(spot_select(&lamps, &[], &a, &[Vec3::new(500.0, 0.0, 500.0)], Vec3::ZERO, &t).is_empty());
    }

    #[test]
    fn lamp_cast_marks_only_lamps_over_a_car() {
        // (#625 phase 5) three lamps 8 m up pointing down, light range 10 m: one over a car, a planted post over the same
        // car, one with no car in its shadow's reach (3 x 10 m)
        let t = LampLightTune::default();
        let mut g: Globals = bytemuck::Zeroable::zeroed();
        g.lamp_n[0] = 3.0;
        for (k, (x, w)) in [(0.0, -1.0), (2.0, LAMP_WORLD_MARK - 1.0), (100.0, 2.0)].into_iter().enumerate() {
            g.lamps[2 * k] = [x, 8.0, 0.0, 10.0];
            g.lamps[2 * k + 1] = [1.0, 1.0, 1.0, w];
        }
        lamp_cast_marks(&mut g, &[Vec3::new(5.0, 0.0, 0.0)], Vec3::ZERO, &t);
        assert_eq!(g.lamps[1][3], -1.0 + LAMP_CAST_MARK);
        assert_eq!(g.lamps[3][3], LAMP_WORLD_MARK - 1.0, "a planted post carries its own shadow");
        assert_eq!(g.lamps[5][3], 2.0, "no car within the reach");
        assert_eq!(g.fade[2], t.reach);
        assert!(lamp_holds_car(Vec3::new(0.0, 8.0, 0.0), Vec3::NEG_Y, 30.0, &[Vec3::new(5.0, 0.0, 0.0)], Vec3::ZERO, &t));
        assert!(!lamp_holds_car(Vec3::new(0.0, 8.0, 0.0), Vec3::NEG_Y, 30.0, &[Vec3::new(5.0, 0.0, 0.0)], Vec3::new(500.0, 0.0, 0.0), &t), "past `distance` from the camera");
    }

    #[test]
    fn head_select_wants_cars_with_a_body_in_the_beam() {
        let src = |key, x: f32| HeadSrc { key, pos: Vec3::new(x, 0.5, 0.0), fwd: Vec3::Z, up: Vec3::Y };
        let t = LampLightTune::default();
        let a = SpotAlloc::with_layers(HEAD_LAYERS);
        let sources = [src(0, 0.0), src(1, 40.0)];
        // car 1 stands 20 m ahead of car 0: only car 0 has a body in its beam
        let bodies = [(0, Vec3::new(0.0, 0.3, 0.0)), (1, Vec3::new(0.5, 0.3, 20.0))];
        assert_eq!(head_select(&sources, &bodies, &a, Vec3::ZERO, &t), vec![0]);
        // beyond the reach, beside the beam or behind: nobody
        for c in [Vec3::new(0.0, 0.3, t.head_reach + 10.0), Vec3::new(40.0, 0.3, 10.0), Vec3::new(0.0, 0.3, -10.0)] {
            assert!(head_select(&sources[..1], &[(1, c)], &a, Vec3::ZERO, &t).is_empty());
        }
        // a car too far from the camera gets no map
        assert!(head_select(&sources[..1], &bodies, &a, Vec3::new(0.0, 0.0, 1000.0), &t).is_empty());
    }

    #[test]
    fn head_matrix_projects_the_beam_axis_to_the_centre() {
        let s = HeadSrc { key: 0, pos: Vec3::new(1.0, 0.5, 2.0), fwd: Vec3::Z, up: Vec3::Y };
        let t = LampLightTune::default();
        let (view, max) = head_shadow_view(&s, &t);
        let c = perspective_bounds(view, max, t.head_reach) * glam::Vec4::new(1.0, 0.5, 22.0, 1.0);
        let (x, y, z) = (c.x / c.w, c.y / c.w, c.z / c.w);
        assert!(x.abs() < 1e-4 && y.abs() < 1e-4, "{x} {y}");
        assert!(z > 0.0 && z < 1.0, "{z}");
    }

    #[test]
    fn shaft_matrix_covers_frustum_and_casters() {
        let corners = [Vec3::new(-5.0, 0.0, 1.0), Vec3::new(5.0, 0.0, 1.0), Vec3::new(-5.0, 4.0, 1.0), Vec3::new(5.0, 4.0, 1.0), Vec3::new(-90.0, 0.0, 100.0), Vec3::new(90.0, 0.0, 100.0), Vec3::new(-90.0, 60.0, 100.0), Vec3::new(90.0, 60.0, 100.0)];
        let world = (Vec3::new(-200.0, -5.0, -200.0), Vec3::new(200.0, 80.0, 200.0));
        let sun = Vec3::new(0.5, 0.3, 0.2).normalize();
        let (m, depth) = shaft_matrix(&corners, world, sun).unwrap();
        for c in corners {
            let p = m.project_point3(c);
            assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0 && p.z > 0.0 && p.z < 1.0, "{c} -> {p}");
        }
        // a caster on the sun's side of the frustum, at the top of the world, is in front of the map's near plane
        let p = m.project_point3(Vec3::new(0.0, 50.0, 50.0) + sun * 100.0);
        assert!(p.z > 0.0 && p.z < 0.5, "{p}");
        assert!(depth > 100.0);
        assert!(shaft_matrix(&corners, world, Vec3::new(1.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn fitted_window_holds_every_caster_and_is_tighter() {
        let (view, max) = lamp_shadow_view(Vec3::new(0.0, 6.0, 0.0), Vec3::NEG_Y, 80.0);
        let cars = [Vec3::new(8.0, 0.3, 3.0), Vec3::new(-5.0, 0.3, 12.0)];
        let (m, texel) = fit_shadow(view, max, &cars, 40.0, 2048, 1);
        for c in cars {
            // the car's ground point and its top corners stay inside the map
            for d in [Vec3::ZERO, Vec3::new(1.5, 1.0, 2.0), Vec3::new(-1.5, 1.0, -2.0)] {
                let p = m * (c + d).extend(1.0);
                let (x, y) = (p.x / p.w, p.y / p.w);
                assert!(x.abs() < 1.0 && y.abs() < 1.0, "{x} {y}");
            }
        }
        let (_, full) = fit_shadow(view, max, &[], 40.0, 2048, 1);
        assert!(texel < full * 0.5, "{texel} {full}");
    }

    #[test]
    fn fitted_window_falls_back_next_to_the_light() {
        let (view, max) = lamp_shadow_view(Vec3::new(0.0, 6.0, 0.0), Vec3::NEG_Y, 80.0);
        assert_eq!(fit_window(view, max, &[Vec3::new(0.0, 4.5, 0.0)], 1024, 1), max);
    }

    #[test]
    fn layers_fade_out_before_they_are_freed() {
        let mut a = SpotAlloc::default();
        a.step(&[3], 0.0);
        assert_eq!(a.layers[0].map(|l| l.fade), Some(1.0));
        a.step(&[], 0.1);
        assert!(a.layer_of(3).is_some());
        a.step(&[], 0.5);
        assert!(a.layer_of(3).is_none());
        // a later lamp fades in rather than popping
        a.step(&[4], 0.0);
        assert_eq!(a.layers[0].map(|l| l.fade), Some(0.0));
    }
}

#[cfg(test)]
mod car_detail_tests {
    use super::{car_levels, Camera, CarDetail};
    use glam::{Mat4, Vec3};

    /// #446 / #479 Vert+: the vertical field is the 4:3 one on a wider window, so a 16:9 window sees 106 degrees across and
    /// the 4:3 and narrower windows (and the opt-outs: mirror, other viewports, Cine cameras) are as before.
    #[test]
    fn vert_plus_field() {
        use super::field_aspect;
        // the vertical half tangent is 1 / field_aspect at FOV_X 90; across it is that times the aspect
        let across = |classic: bool, aspect: f32| aspect / field_aspect(classic, aspect);
        assert!((across(true, 4.0 / 3.0) - 1.0).abs() < 1e-6, "4:3 is 90 degrees across");
        assert!((across(true, 16.0 / 9.0) - 4.0 / 3.0).abs() < 1e-5, "16:9 is tan 1.333, 106 degrees");
        assert!((2.0 * across(true, 16.0 / 9.0).atan().to_degrees() - 106.26).abs() < 0.01);
        assert!(((1.0 / field_aspect(true, 16.0 / 9.0)) - 0.75).abs() < 1e-6, "the height of view stays the original's");
        assert_eq!(across(true, 1.0), 1.0, "narrower than 4:3: unchanged");
        assert_eq!(field_aspect(false, 16.0 / 9.0), 16.0 / 9.0, "an opt-out keeps 90 degrees across");
    }

    /// 0x4395a8..0x4395d4: level 0 up to 20 m x zoom x width / 512, then level 1; the detail raises the
    /// first level (High 0, Medium 1, Low 2).
    #[test]
    fn generated_car_switch_distance_and_band() {
        use super::{gen_far, gen_switch_distance};
        // 2560 px, zoom 1: a 4.5 m car is 5760 / d px long, 30 px at 192 m
        let d = gen_switch_distance(100, 1.0, 2560.0);
        assert!((d - 192.0).abs() < 0.5, "{d}");
        // the percent scales the distance, the TV camera's zoom and the screen width push it out
        assert!((gen_switch_distance(200, 1.0, 2560.0) - 2.0 * d).abs() < 0.01);
        assert!((gen_switch_distance(100, 2.0, 2560.0) - 2.0 * d).abs() < 0.01);
        assert!(gen_switch_distance(100, 1.0, 1280.0) < d);
        // no memory: the plain threshold
        assert!(!gen_far(d - 1.0, d, None) && gen_far(d + 1.0, d, None));
        // inside the band the last frame's choice stays; outside it the distance decides
        assert!(gen_far(d * 0.9, d, Some(true)) && !gen_far(d * 1.1, d, Some(false)));
        assert!(!gen_far(d * 0.9, d, Some(false)) && gen_far(d * 1.1, d, Some(true)));
        assert!(!gen_far(d * 0.8, d, Some(true)) && gen_far(d * 1.2, d, Some(false)));
    }

    #[test]
    fn body_level_by_distance_and_detail() {
        // 640 px wide: 25 m
        assert_eq!(CarDetail::High.body_level(24.9, 1.0, 640.0), 0);
        assert_eq!(CarDetail::High.body_level(25.1, 1.0, 640.0), 1);
        // 1920 px: 75 m; the TV camera's zoom pushes it out
        assert_eq!(CarDetail::High.body_level(74.0, 1.0, 1920.0), 0);
        assert_eq!(CarDetail::High.body_level(76.0, 1.0, 1920.0), 1);
        assert_eq!(CarDetail::High.body_level(100.0, 2.0, 1920.0), 0);
        assert_eq!(CarDetail::Medium.body_level(1.0, 1.0, 1920.0), 1);
        assert_eq!(CarDetail::Medium.body_level(500.0, 1.0, 1920.0), 1);
        assert_eq!(CarDetail::Low.body_level(1.0, 1.0, 1920.0), 2);
        assert_eq!(CarDetail::Low.body_level(500.0, 1.0, 1920.0), 2);
    }

    /// Wheels follow their body's level and are left out where the body has them built in (Low), even
    /// when the list is reordered.
    #[test]
    fn wheels_follow_their_body() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let cam = Camera::new(Vec3::ZERO, 0.0, 0.0);
        // car 1's wheel listed before its body; car 0 near (25 m limit at 640 px), car 1 far
        let list = [(1, at(30.0)), (0, at(10.0)), (5, at(30.0)), (6, at(30.0))];
        assert_eq!(car_levels(&list, &cam, CarDetail::High, 640.0, 0), [Some(0), Some(0), Some(1), Some(0)]);
        assert_eq!(car_levels(&list, &cam, CarDetail::Low, 640.0, 0), [None, Some(2), Some(2), None]);
        // supercars / grem: every body at OBJ3, so no separate wheels at any distance
        assert_eq!(car_levels(&list, &cam, CarDetail::High, 640.0, 3), [None, Some(3), Some(3), None]);
        // an orthographic camera (#513) draws every car at the near level
        let ortho = Camera { ortho: 3.0, ..cam };
        assert_eq!(car_levels(&list, &ortho, CarDetail::High, 640.0, 0), [Some(0), Some(0), Some(0), Some(0)]);
    }
}

#[cfg(test)]
mod split_mean_tests {
    use super::{day_night_gains, lamp_shadow_fade, lamps_off, DAY_LAMP_OFF, moon_handover, night_at, sky_handover, sun_night, twilight_el, NIGHT_SUN_START, NIGHT_SUN_FULL, NIGHT_SIDE_MIN, night_side_el, overhead_fade, split_mean, split_mean_gain, LookLight, MoonLight, Night, TimeOfDay, NIGHT_WORLD_MOON, NIGHT_WORLD_SKY, OVERHEAD_DARKNESS, OVERHEAD_RAMP};

    #[test]
    fn night_follows_the_placed_sun() {
        // the track's own sun, and every default sun above the start, keep the track's darkness exactly
        for own in [0.0, 0.34, 0.54, 0.93] {
            assert_eq!(night_at(own, None, false), Night::own(own));
            for el in [8.0, 13.0, 21.0, 22.0, 68.0] {
                assert_eq!(night_at(own, Some(el), false), Night::own(own));
            }
        }
        // NeoCity's own sun sits on the horizon: lighter than its own night, so its own
        assert_eq!(night_at(0.93, Some(0.0), false), Night::own(0.93));
        // darker as the sun sinks, full night at NIGHT_SUN_FULL; never lighter than the track's own
        let mut last = 0.0;
        for k in 0..=30 {
            let n = night_at(0.0, Some(3.0 - k as f32), false);
            assert!(n.amount >= last && n.amount <= 1.0);
            last = n.amount;
        }
        assert_eq!(night_at(0.0, Some(-20.0), false), Night { amount: 1.0, excess: 1.0, lift: 0.0 });
        let n = night_at(0.54, Some(-20.0), false);
        assert_eq!(n.amount, 1.0);
        assert!((n.excess - 1.0).abs() < 1e-6);
        let half = night_at(0.5, Some(-5.0), false);
        assert!((half.excess - (half.amount - 0.5) / 0.5).abs() < 1e-6 && half.amount > 0.5);
    }

    /// #722: a night track's sky stands at the race's own sun at its own hour and turns to the time's sun on both sides,
    /// without a jump
    #[test]
    fn night_sky_hands_over_from_the_own_sun() {
        for own in [0.34, 0.54, 0.93] {
            let tw = twilight_el(own);
            assert_eq!(sky_handover(night_at(own, Some(tw), true)), 0.0);
            // the own hour's sun a few ulps either side of the twilight is the track's own night
            for e in [-1e-4, 1e-4] {
                assert_eq!(night_at(own, Some(tw + e), true), Night::own(own));
            }
            assert_eq!(sky_handover(night_at(own, Some(NIGHT_SUN_START.get() + 1.0), true)), 1.0);
            assert_eq!(sky_handover(night_at(own, Some(-20.0), true)), 1.0);
            let at = |k: i32| sky_handover(night_at(own, Some(tw + 0.02 * (100 - k) as f32), true));
            let mut last = at(0);
            for k in 0..=200 {
                let w = at(k);
                assert!((w - last).abs() <= 0.06 && (0.0..=1.0).contains(&w), "{own} {k}: {last} -> {w}");
                last = w;
            }
        }
    }

    /// #724: a night track whose own night is almost full (NeoCity) still takes `NIGHT_SIDE_MIN` degrees of sun travel to
    /// reach full night; a track with a longer night side, the day side and a race without a time are as before
    #[test]
    fn night_side_spans_the_minimum() {
        let min = NIGHT_SIDE_MIN.get();
        let own = 0.93;
        let tw = twilight_el(own);
        assert!(tw - NIGHT_SUN_FULL.get() < min);
        assert_eq!(night_at(own, Some(tw), true), Night::own(own));
        let mut last = 0.0;
        for k in 0..=100 {
            let n = night_at(own, Some(tw - min * k as f32 / 100.0), true);
            assert!(n.excess >= last - 1e-6 && n.lift == 0.0, "{k}: {n:?}");
            last = n.excess;
        }
        assert!(night_at(own, Some(tw - min / 2.0), true).excess < 0.9);
        assert!((night_at(own, Some(tw - min), true).excess - 1.0).abs() < 1e-5);
        assert_eq!(night_at(own, Some(-20.0), true).excess, 1.0);
        // a long night side, the day side and no day: unchanged
        for own in [0.34, 0.42] {
            let tw = twilight_el(own);
            assert!(tw - NIGHT_SUN_FULL.get() >= min);
            for e in [0.5, 2.0, 5.0, 8.0] {
                assert_eq!(night_at(own, Some(tw - e), true), night_at(own, Some(tw - e), false));
            }
        }
        assert_eq!(night_side_el(0.93, tw + 1.0), tw + 1.0);
        assert!((night_at(0.93, Some(tw - 1.0), false).excess - night_at(0.93, Some(tw - 1.0), true).excess).abs() > 1e-3);
    }

    /// #444 phase 7 stage C: a night track by day: its twilight anchor is its own night, the sun above it lightens it to
    /// full day (lift 1 at `NIGHT_SUN_START`), the sun below it darkens it as before; without the day side never lighter
    #[test]
    fn night_track_by_day() {
        for own in [0.36, 0.43, 0.57, 0.95] {
            let tw = twilight_el(own);
            assert!((sun_night(tw) - own).abs() < 1e-4, "{own}: {tw}");
            assert!(tw < 0.0);
            assert_eq!(night_at(own, Some(tw), true), Night::own(own));
            let mut last = 0.0;
            for k in 0..=20 {
                let n = night_at(own, Some(tw + (NIGHT_SUN_START.get() - tw) * k as f32 / 20.0), true);
                assert!(n.lift >= last && n.excess == 0.0 && (n.amount - own * (1.0 - n.lift)).abs() < 1e-5);
                last = n.lift;
            }
            assert_eq!(night_at(own, Some(30.0), true), Night { amount: 0.0, excess: 0.0, lift: 1.0 });
            assert_eq!(night_at(own, Some(30.0), false), Night::own(own));
            assert_eq!(night_at(own, Some(-20.0), true), night_at(own, Some(-20.0), false));
            // the day side fades the overhead shadow out as the sun climbs
            assert!(overhead_fade(night_at(own, Some(2.0), true)) < 1.0);
        }
    }

    /// #444 phase 7 stage D: a night track's lamps and city light go out with the day sky's light, all on in a dark sky, all
    /// out from `DAY_LAMP_OFF`, never back on as the sky brightens
    #[test]
    fn lamps_go_out_with_the_sky() {
        assert_eq!(lamps_off(0.0), 0.0);
        assert_eq!(lamps_off(DAY_LAMP_OFF.get()), 1.0);
        assert_eq!(lamps_off(1.0), 1.0);
        let mut last = 0.0;
        for k in 0..=40 {
            let x = lamps_off(DAY_LAMP_OFF.get() * k as f32 / 40.0);
            assert!(x >= last && (0.0..=1.0).contains(&x));
            last = x;
        }
        // NeoCity at 19:00 (the sky at 3 % of the reference's): the lamps still nearly all on
        assert!(lamps_off(0.027) < 0.05);
    }

    /// #444 phase 7: a placed sun's day gains meet the night's without a double dimming: a full night is phase 5's gains,
    /// a bright day keeps its own; the nightfall fades are 1 at a track's own night; `--time` parses
    #[test]
    fn day_and_night_gains_meet() {
        for own in [0.0, 0.34, 0.54, 0.93] {
            let level = |w: f32, x: f32| 1.0 + (w - 1.0) * x;
            let full = [level(NIGHT_WORLD_SKY.get(), 1.0) / level(NIGHT_WORLD_SKY.get(), own), level(NIGHT_WORLD_MOON.get(), 1.0) / level(NIGHT_WORLD_MOON.get(), own), 0.8];
            // a black sky at full night: the night's floor
            assert_eq!(day_night_gains(Some([0.0, 0.0, 1.0]), Some(full), own), Some(full));
            // a bright placed sun: its own gains
            let g = day_night_gains(Some([1.2, 0.9, 1.0]), None, own).unwrap();
            assert_eq!(g, [1.2, 0.9, 1.0]);
            // no placed sun: the night alone
            assert_eq!(day_night_gains(None, Some(full), own), Some(full));
            assert_eq!(day_night_gains(None, None, own), None);
            // the track's own night: the fades stay 1
            assert_eq!(overhead_fade(Night::own(own)), 1.0);
            assert_eq!(lamp_shadow_fade(Night::own(own)), 1.0);
        }
        // a forced night fades the overhead shadow in above OVERHEAD_DARKNESS
        let at = |a: f32| overhead_fade(Night { amount: a, excess: 0.5, lift: 0.0 });
        assert_eq!(at(OVERHEAD_DARKNESS.get()), 0.0);
        assert_eq!(at(OVERHEAD_DARKNESS.get() + OVERHEAD_RAMP.get() + 0.01), 1.0);
        assert!(lamp_shadow_fade(Night { amount: 0.1, excess: 0.1, lift: 0.0 }) < 1.0);
        assert_eq!(TimeOfDay::parse_hour("6:30"), Some(6.5));
        assert_eq!(TimeOfDay::parse_hour("17"), Some(17.0));
        assert!(TimeOfDay::parse_hour("own").is_some_and(f32::is_nan));
        assert_eq!(TimeOfDay::parse_hour("25"), None);
        assert_eq!(TimeOfDay::parse_hour("6:75"), None);
        let t = TimeOfDay { hour: 23.0, day_minutes: 24.0, clock: 120.0, preset: None };
        assert!((t.hour_now() - 1.0).abs() < 1e-4);
    }

    /// #444 phase 7 stage B: a running day from the track's own hour, and the F11 controls move it without a jump
    #[test]
    fn running_day_keeps_the_hour_now() {
        let own = crate::sky_dyn::DayArc { latitude: 45.0, declination: 15.0, north: 0.0, noon: 12.0, own_hour: 15.5 };
        let own = &own;
        // `--day-minutes` without `--time`: the day starts at the track's own hour
        let mut t = TimeOfDay { hour: f32::NAN, day_minutes: 2.0, clock: 10.0, preset: None };
        assert!(t.cycles());
        assert!((t.hour_on(own) - 17.5).abs() < 1e-4, "{}", t.hour_on(own));
        // a still time ignores the clock
        assert_eq!(TimeOfDay { hour: 9.0, day_minutes: 0.0, clock: 500.0, preset: None }.hour_on(own), 9.0);
        // the hour slider sets the hour now, the clock runs on from there
        t.hour = 6.0;
        t.set_now(20.0);
        assert!((t.hour_on(own) - 20.0).abs() < 1e-4);
        t.clock += 5.0;
        assert!((t.hour_on(own) - 21.0).abs() < 1e-4);
        // another day length keeps the hour now; 0 stops the day there
        t.set_day_minutes(24.0, own);
        assert!((t.hour_on(own) - 21.0).abs() < 1e-4, "{}", t.hour_on(own));
        t.set_day_minutes(0.0, own);
        assert!(!t.cycles() && (t.hour_on(own) - 21.0).abs() < 1e-4);
    }

    /// #444 phase 7 stage B: the exposure from the light is 1 at the track's own light, rises as the world darkens and stops
    /// at `DAY_EXPOSURE_STOPS`; a brighter world never lowers it
    #[test]
    fn exposure_from_the_light() {
        use super::{exposure_for, DAY_EXPOSURE_STOPS};
        assert_eq!(exposure_for(1.0), 1.0);
        assert_eq!(exposure_for(1.4), 1.0);
        assert!(exposure_for(0.8) > 1.0 && exposure_for(0.5) > exposure_for(0.8));
        assert_eq!(exposure_for(1e-4), DAY_EXPOSURE_STOPS.get().exp2());
    }

    /// #444 phase 5 stage B: the moon takes the look's light over without a jump: nothing at the horizon, its direction,
    /// light and floor at full night
    #[test]
    fn moonlight_hands_over_from_the_sun() {
        let l = LookLight { dir: [0.0, -0.3, 0.95], sun: [0.8; 3], specular: 1.0, ambient: [0.02; 3] };
        let m = MoonLight { dir: [0.0, 0.6, -0.8], w: 0.0, lit: 1.0, excess: 1.0 };
        let at0 = moon_handover(l, &m);
        assert_eq!((at0.sun, at0.specular, at0.ambient), (l.sun, l.specular, l.ambient));
        let full = moon_handover(l, &MoonLight { w: 1.0, ..m });
        assert!((glam::Vec3::from(full.dir) - glam::Vec3::from(m.dir)).length() < 1e-5);
        assert!(full.sun[2] > full.sun[0] && full.sun[0] < l.sun[0]);
        assert!(full.ambient[2] > l.ambient[2] && full.ambient[2] >= full.ambient[0]);
        // halfway: between the two
        let half = moon_handover(l, &MoonLight { w: 0.5, ..m });
        assert!(half.sun[0] < l.sun[0] && half.sun[0] > full.sun[0]);
    }

    #[test]
    fn bounce_gain_follows_the_shares() {
        // two corners with shares (directional 0.4 / lamp 0.2, both grey) and one self-lit corner without
        let shared = [102, 102, 102, 255, 51, 51, 51, 0];
        let m = split_mean(&[shared, shared, crate::lightsplit::NONE]);
        assert!((m[2] - 2.0 / 3.0).abs() < 1e-6);
        assert!((split_mean_gain(m, [1.0; 3]) - 1.0).abs() < 1e-6);
        // the sun share off: the shared corners lose 0.4 of their light, the self-lit one keeps all
        let k = split_mean_gain(m, [1.0, 0.0, 1.0]);
        assert!((k - (1.0 - 2.0 / 3.0 * 0.4)).abs() < 1e-3, "{k}");
    }
}

#[cfg(test)]
mod cascade_tests {
    use super::{cascade_ends, cascade_fit, cascade_sun_fade, frustum_corners, CASCADE_SIZE};
    use glam::{Mat4, Vec3};

    fn view(cam: Vec3, fwd: Vec3) -> Mat4 {
        let proj = glam::camera::rh::proj::directx::perspective(60f32.to_radians(), 16.0 / 9.0, 0.5, 2000.0);
        proj * glam::camera::rh::view::look_to_mat4(cam, fwd, Vec3::Y)
    }

    #[test]
    fn cascades_hold_their_slice_and_snap() {
        let sun = Vec3::new(0.4, 0.6, -0.3).normalize();
        let world = (Vec3::new(-800.0, -20.0, -800.0), Vec3::new(800.0, 60.0, 800.0));
        let (cam, fwd) = (Vec3::new(10.0, 2.0, 5.0), Vec3::new(0.3, -0.1, 1.0).normalize());
        let mut start = 0.0;
        for end in cascade_ends(1000.0) {
            let corners = frustum_corners(view(cam, fwd).inverse(), fwd, cam, start, end);
            let (vp, depth, texel) = cascade_fit(&corners, world, sun).expect("sun above the start");
            // every corner of the slice is inside the layer, in depth too
            for c in corners {
                let p = vp.project_point3(c);
                assert!(p.x.abs() < 1.0 && p.y.abs() < 1.0 && p.z > 0.0 && p.z < 1.0, "{p} of {start}..{end}");
            }
            // the window: whole texels across, the depth from the casters nearest the sun
            assert!(texel > 0.0 && depth > 0.0);
            // a camera moved by a third of a texel along the light's view keeps the window's size, its centre on the texel grid
            let shift = Vec3::new(texel / 3.0, 0.0, 0.0);
            let moved: Vec<Vec3> = corners.iter().map(|c| *c + shift).collect();
            let (vp2, depth2, texel2) = cascade_fit(&moved.try_into().unwrap(), world, sun).unwrap();
            assert_eq!(texel, texel2);
            assert_eq!(depth, depth2);
            let (a, b) = (vp.project_point3(Vec3::ZERO), vp2.project_point3(Vec3::ZERO));
            let step = (a.x - b.x).abs() * CASCADE_SIZE as f32 * 0.5;
            assert!(step < 1e-2 || (step - 1.0).abs() < 1e-2, "moved by {step} texels");
            start = end;
        }
    }

    #[test]
    fn no_cascades_under_the_start() {
        let corners = frustum_corners(view(Vec3::ZERO, Vec3::Z).inverse(), Vec3::Z, Vec3::ZERO, 0.0, 15.0);
        let world = (Vec3::splat(-100.0), Vec3::splat(100.0));
        let low = Vec3::new(1.0, 2f32.to_radians().tan(), 0.0);
        assert!(cascade_fit(&corners, world, low).is_none());
        assert_eq!(cascade_sun_fade(low), 0.0);
        assert_eq!(cascade_sun_fade(Vec3::Y), 1.0);
        let mid = cascade_sun_fade(Vec3::new(1.0, 5f32.to_radians().tan(), 0.0));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
    }
}

#[cfg(test)]
mod beacon_tests {
    use super::*;

    fn beacon(beams: u32) -> crate::scene::Beacon {
        crate::scene::Beacon { pos: Vec3::new(0.0, 37.0, 0.0), beams, rgb: [1.0; 3], halo: None }
    }

    /// #676: the beams are unit, evenly spread round, tilted down, and a turn takes `BEACON_PERIOD`.
    #[test]
    fn beams_turn_round() {
        let a: Vec<Vec3> = beacon_axes(&beacon(2), 1.0).collect();
        assert_eq!(a.len(), 2);
        assert!(a.iter().all(|v| (v.length() - 1.0).abs() < 1e-5 && v.y < 0.0));
        assert!((a[0].x + a[1].x).abs() < 1e-5 && (a[0].z + a[1].z).abs() < 1e-5, "{a:?}");
        let later: Vec<Vec3> = beacon_axes(&beacon(2), 1.0 + BEACON_PERIOD.get()).collect();
        assert!(a[0].distance(later[0]) < 1e-3, "{a:?} {later:?}");
        // a quarter turn later the first beam points a quarter round
        let q: Vec<Vec3> = beacon_axes(&beacon(1), 0.25 * BEACON_PERIOD.get()).collect();
        let z: Vec<Vec3> = beacon_axes(&beacon(1), 0.0).collect();
        assert!(q[0].dot(z[0]) < 0.05, "{q:?} {z:?}");
    }

    /// #676: the lantern flares when a beam points at the camera, not across it.
    #[test]
    fn lantern_flares_in_the_beam() {
        let b = beacon(1);
        let axis = beacon_axes(&b, 0.0).next().unwrap();
        let on = beacon_glow(&b, 0.0, b.pos + axis * 300.0);
        let off = beacon_glow(&b, 0.0, b.pos + axis.cross(Vec3::Y).normalize() * 300.0);
        assert!(on > BEACON_LANTERN.get() + 0.9 * BEACON_FLASH.get(), "{on}");
        assert!((off - BEACON_LANTERN.get()).abs() < 1e-3, "{off}");
    }
}

#[cfg(test)]
mod hide_cut_tests {
    use super::*;
    use crate::procgen::glass::{self, GLASS_ENV, ROWS};

    /// #699: with something hidden, the world fill's glass leaves the hidden glass out (screen-space reflection
    /// triangles and see-through panes); with nothing hidden there is no cut (the readers take the whole world's).
    /// Skipped without the install.
    #[test]
    fn glass_cut_leaves_hidden_glass_out() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("Game").exists() {
            eprintln!("skipped: no installed_game next to the workspace");
            return;
        }
        let mut s = crate::scene::load(&root, 1, &[], &[]).unwrap();
        s.set_hide(Vec::new());
        // style 0, frameless with GlassSee above 0 (`see_indices`)
        let mut row = [[0.0f32; 4]; ROWS];
        (row[2][1], row[2][2]) = (1.0, 0.5);
        let params = vec![row];
        let n = s.tris.len() / 3;
        let (kept, gone) = (n / 3, n / 2);
        for t in [kept, gone] {
            for v in &mut s.tris[3 * t..3 * t + 3] {
                v.env = GLASS_ENV;
            }
        }
        assert_eq!(glass_cut_parts(&s, &params).0.map(|v| v.len()), None);
        s.fill_hide = vec![false; n];
        assert!(glass_cut_parts(&s, &params).0.is_none(), "nothing glass hidden: no cut");
        s.fill_hide[gone] = true;
        let (ssr, see) = glass_cut_parts(&s, &params);
        let all = glass::triangles(&s.tris).len();
        let ssr = ssr.expect("a hidden glass triangle cuts the glass");
        assert_eq!(ssr.len(), all - 3);
        assert!(ssr.chunks(3).all(|t| t[0].pos != s.tris[3 * gone].pos || t[1].pos != s.tris[3 * gone + 1].pos));
        let (verts, rows) = see.expect("and the see-through panes");
        assert_eq!(verts.len(), glass::see_indices(&s.tris, &params).len() - 3);
        assert!(verts.iter().any(|v| v.pos == s.tris[3 * kept].pos));
        assert_eq!(rows.map(|r| r.len()), (s.world_shares.len() == s.tris.len()).then_some(verts.len()));
    }
}

#[cfg(test)]
mod jet_quad_tests {
    use super::*;

    /// REMASTER (#757 phase 3): a VTOL jet's plume and glow go with the sparks, flagged in the normal (kind + thrust / 2,
    /// phase, length), the plume running from the nozzle along its axis; Classic draws neither.
    #[test]
    fn jets_ride_with_the_sparks_in_remaster_only() {
        let cam = Camera::new(Vec3::new(10.0, 0.0, 0.0), 0.0, 0.0);
        let base = Sprite { pos: Vec3::new(0.0, 5.0, -20.0), half: [0.5; 2], layer: 0.0, color: [1.0; 4], additive: true, mirror: false, lit: false, rot: 0.0, streak: None, ground: 0.0, pull: 0.0, side: 0.0, spray: false, drop: None, jet: None };
        let jet = |axis| Some(crate::fx::JetSprite { axis, phase: 0.25, thrust: 1.0 });
        let sprites = [Sprite { jet: jet(None), ..base }, Sprite { jet: jet(Some(Vec3::new(0.0, -4.0, 0.0))), ..base }];
        let (add, smoke, sparks) = sprite_quads(&sprites, &cam, false, 1.0);
        assert!(add.is_empty() && smoke.is_empty() && sparks.is_empty(), "Classic: no jets");
        let (add, smoke, sparks) = sprite_quads(&sprites, &cam, true, 1.0);
        assert!(add.is_empty() && smoke.is_empty() && sparks.len() == 12);
        // (both sit at the nozzle: the sort keeps their order)
        let (glow, plume) = sparks.split_at(6);
        assert!(plume.iter().all(|v| v.normal == [1.5, 0.25, 4.0]) && glow.iter().all(|v| v.normal == [2.5, 0.25, 0.0]));
        let ys: Vec<f32> = plume.iter().map(|v| v.pos[1]).collect();
        assert!(ys.iter().all(|&y| (y - 5.0).abs() < 1e-4 || (y - 1.0).abs() < 1e-4), "{ys:?}");
        assert!(plume.iter().all(|v| (v.uv[0] == 0.0) == ((v.pos[1] - 5.0).abs() < 1e-4)), "uv.x 0 at the nozzle");
    }
}
