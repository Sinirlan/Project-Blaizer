//! REMASTER Dynamic sky clouds (#439 phase 2) [design choice, not in the original]: the GPU side of the volumetric
//! cumulus (`cumulus.wgsl`; since #629 takram's cloud model, from @takram/three-clouds 0.7.6 by way of the WGSL port in
//! webgpu-skyscape, both MIT, with takram's precomputed noise in `assets/sky/clouds/`). The clouds stand 1.5 km and more above the track, behind
//! everything drawn, so they are not marched into the screen: they go into a **sky map by direction** (stereographic,
//! `MAP` square, the zenith in the middle), one for every view. Camera turns cannot smear it, the mirror and the
//! reflections read the same clouds, and the cost does not follow the resolution or the anti-aliasing.
//!
//! A layer of the map is marched for one camera position and one cloud time, 1/16 of its texels a frame
//! (`Cumulus::step`), and shown only when complete. `fs_sky_dynamic` crossfades the two newest layers while the next
//! one is marched, each looked up with the parallax of the camera's move and the wind's drift since the layer was
//! started (`Cumulus::dome_rows`; exact at the reference height `PARALLAX_HEIGHT`). A camera cut, a change of the
//! recipe or the track and a jump of the clock march a whole layer at once, so a single shot is exact and repeats byte
//! for byte. A finished layer is also composed into the capture the reflections read (`Atmosphere::view`).
//!
//! Phase 3: the clouds in the light. Every main frame `cs_shadow` marches what the clouds let through of the sun over
//! an 8 km window of ground round the camera (`SHADE` square, the scene's group 0 binding 14, `Cumulus::shade_rows`);
//! cars, props, the world, the water, the fog's sun glow and the volumetric fog look it up (shader.wgsl `cloud_sun`).
//! The map's g channel is the sun disc's own visibility (full extinction, #798 phase 2c; `cloud_disc`): the glass glare and the
//! panes' sun glint fade with it as a cloud passes the sun.
//! A thin cirrus layer lies on a plane above the cumulus, marched into the map with them (`cumulus.wgsl` `cirrus`).
//!
//! God rays (#836 phase 3): radial streaks round the sun, made from a finished layer. While they are on, a layer is
//! marched into a scratch layer (`raw`); when it is complete, `cs_rays` smears its openness outward from the sun into a
//! polar **ray map** (`RAYS_W` angles round the sun x `RAYS_H` from it), `cs_ray_fan` keeps only what differs from angle
//! to angle (the streaks), and `cs_ray_apply` writes the layer with them. Off, the march writes the layer itself.

use std::cell::RefCell;

use glam::Vec3;

use crate::atmosphere::{Atmosphere, Baked};
use crate::sky_dyn::Recipe;
use crate::render::CloudQuality;

/// The map's size (texels each way) [Medium; the Cloud quality option is #439 phase 4].
pub const MAP: u32 = 1024;
/// The stereographic radius at the map's edge: the horizon is the circle of radius 1, so the map reaches 2.8 degrees
/// under it (`fs_sky_dynamic` hands over to the capture there).
pub const MAP_EDGE: f32 = 1.05;
/// Layers of the map: two shown, one being marched.
const LAYERS: usize = 3;
/// The texels of a layer are marched in `STRIDE` x `STRIDE` interleaved slices, one a frame.
const STRIDE: u32 = 4;
const SLICES: u32 = STRIDE * STRIDE;
/// takram's noise (#629, `assets/sky/clouds/`): the shape and detail volumes (texels each way, one byte each) and the
/// local weather map (RGBA, one channel per layer).
const SHAPE: u32 = 128;
const DETAIL: u32 = 32;
const LAYER_MAP: u32 = 512;
static SHAPE_BIN: &[u8] = include_bytes!("../../../assets/sky/clouds/shape.bin");
static DETAIL_BIN: &[u8] = include_bytes!("../../../assets/sky/clouds/shape_detail.bin");
static LAYER_PNG: &[u8] = include_bytes!("../../../assets/sky/clouds/local_weather.png");
/// The cirrus' map (`cs_weather`).
const WEATHER: u32 = 512;
/// `cumulus.wgsl` WEATHER_TILE (m): the wind's drift is wrapped here, a multiple of the other two tiles.
const WEATHER_TILE: f64 = 100_000.0;
/// `cumulus.wgsl` SHAPE_TILE (m): the shape's evolution is wrapped here.
const SHAPE_TILE: f64 = WEATHER_TILE / 30.0;
/// takram's evolution: the shape sinks this far (m) per metre the wind carries the weather (2e4 m per weather tile of
/// its globe, here per `WEATHER_TILE`), so the clouds change shape instead of only drifting.
const EVOLUTION: f64 = 2e4 / WEATHER_TILE;
/// The recipe's one layer (base, thickness) split into takram's two default cumulus layers (750-1400 m and
/// 1000-2200 m): each one's base and top as fractions of the thickness [design choice].
const LAYER_SPLIT: [[f32; 2]; 2] = [[0.0, 0.45], [0.17, 1.0]];
/// takram's density profile over a layer's height: linear and constant terms.
const PROFILE: [f32; 2] = [0.75, 0.25];
/// A step of the cloud clock beyond this (s), or backwards, marches a whole layer (a pinned clock, `--sky-time`).
const CLOCK_JUMP: f32 = 1.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const NOISE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const WORKGROUP: u32 = 8;
/// The cloud shadow map's size (texels each way, `Rgba8Unorm`: r8 is not a storage format in core wgpu).
pub const SHADE: u32 = 512;
pub const SHADE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// `cumulus.wgsl` CIRRUS_TILE x CIRRUS_STRETCH (m): the cirrus' drift along the wind is wrapped here.
const CIRRUS_WRAP: f64 = 12800.0 * 4.0;
/// The shadow map's ground points stand at the camera's height in steps of this (m): near the camera, where the view
/// is, the lookup's shift along the sun stays small (any height is looked up along the sun, exact but for the planet's
/// fall and the bilinear filter, so a step resamples nothing that shows).
const SHADE_HEIGHT_STEP: f32 = 10.0;
/// The shadow lookup's slope along the sun is held under this (a sun on the horizon) [APPROX].
const SHADE_SLOPE: f32 = 20.0;
/// God rays (#836 phase 3): the ray map's size, angles round the sun x angles from the sun (`cumulus.wgsl` RAY_W, RAY_H),
/// and the fan's workgroups are one a ring.
const RAYS_W: u32 = 1024;
const RAYS_H: u32 = 256;

motor_tune::tunable! {
    /// Clouds: coarse march steps across the cloud layer along a ray; where there is cloud each is cut into four fine
    /// ones (cumulus.wgsl COARSE) [design choice, tuned from shots].
    /// range: 16..160
    /// area: Graphics/Sky
    pub STEPS: f32 = 64.0;
    /// Clouds: steps of the march towards the sun at every lit sample.
    /// range: 1..12
    /// area: Graphics/Sky
    pub LIGHT_STEPS: f32 = 6.0;
    /// Clouds: how far the march towards the sun looks (takram marches 150 m and reads the rest, at the mean extinction,
    /// from its shadow maps: a longer reach darkens the bases more than takram's) [tuned from shots, #629].
    /// range: 100..3000
    /// unit: m
    /// area: Graphics/Sky
    pub LIGHT_REACH: f32 = 300.0;
    /// Clouds: takram's density scale of the two cumulus layers (extinction per metre where the cloud is densest,
    /// times the recipe's CloudDensity).
    /// range: 0.01..1
    /// area: Graphics/Sky
    pub DENSITY_SCALE: f32 = 0.2;
    /// Clouds: the weather map raised to this power (webgpu-skyscape's cloud amount: 1 takram's own and many clouds, 2
    /// its "normal", 3 "few"): higher thins them into separate heaps.
    /// range: 1..4
    /// area: Graphics/Sky
    pub WEATHER_EXP: f32 = 2.0;
    /// Clouds: takram's coverage filter width (how soft the weather map's edge is: wider spreads the clouds).
    /// range: 0.05..1
    /// area: Graphics/Sky
    pub COVERAGE_FILTER: f32 = 0.6;
    /// Clouds: takram's shape-altering bias (below 1 the clouds round off higher up: flat bases, domed tops).
    /// range: 0.05..2
    /// area: Graphics/Sky
    pub SHAPE_BIAS: f32 = 0.35;
    /// Clouds: how much the detail noise carves them (wisps at the base, billows at the top).
    /// range: 0..1
    /// area: Graphics/Sky
    pub DETAIL_AMOUNT: f32 = 1.0;
    /// Clouds: gain of the sun's light in them.
    /// range: 0..20
    /// area: Graphics/Sky
    pub SUN_GAIN: f32 = 1.0;
    /// Clouds: how far the sun's colour in them is pulled to white (0 the sun's own colour, 1 its brightness alone): a
    /// low sun is orange, a cloud lit by it reads better a little whiter.
    /// range: 0..1
    /// area: Graphics/Sky
    pub SUN_WHITEN: f32 = 0.5;
    /// Clouds: takram's sky light scale (the sky's light in them; takram's 1, raised for the light its sun and sky by
    /// height and ground bounce would add) [tuned from shots, #629].
    /// range: 0..8
    /// area: Graphics/Sky
    pub AMBIENT_GAIN: f32 = 2.0;
    /// Clouds: the forward lobe of the phase function (the bright rim towards the sun).
    /// range: 0..0.95
    /// area: Graphics/Sky
    pub FORWARD_G: f32 = 0.7;
    /// Clouds: the backward lobe of the phase function.
    /// range: -0.9..0
    /// area: Graphics/Sky
    pub BACK_G: f32 = -0.2;
    /// Clouds: the backward lobe's share.
    /// range: 0..1
    /// area: Graphics/Sky
    pub BACK_SHARE: f32 = 0.5;
    /// Clouds: takram's powder scale (how dark a cloud's thin skin is).
    /// range: 0..1
    /// area: Graphics/Sky
    pub POWDER_SCALE: f32 = 0.8;
    /// Clouds: takram's powder exponent (the larger, the thinner the dark skin).
    /// range: 1..500
    /// area: Graphics/Sky
    pub POWDER_EXP: f32 = 150.0;
    /// Clouds: the distance at which a cloud has faded to 1/e into the clear sky's haze.
    /// range: 5..200
    /// unit: km
    /// area: Graphics/Sky
    pub HAZE_KM: f32 = 40.0;
    /// Clouds: the farthest cloud marched.
    /// range: 10..150
    /// unit: km
    /// area: Graphics/Sky
    pub FAR_KM: f32 = 80.0;
    /// Clouds: the height in the layer (0 base .. 1 top) at which the parallax of a camera move is exact.
    /// range: 0..1
    /// area: Graphics/Sky
    pub PARALLAX_HEIGHT: f32 = 0.25;
    /// Cloud shadows (#439 phase 3): the ground they are marched for, a square round the camera.
    /// range: 2000..30000
    /// unit: m
    /// area: Graphics/Sky
    pub SHADOW_SPAN: f32 = 8000.0;
    /// Cloud shadows: steps of the march up through the layer towards the sun.
    /// range: 4..64
    /// area: Graphics/Sky
    pub SHADOW_STEPS: f32 = 24.0;
    /// Cloud shadows: the longest way marched towards the sun (a low sun crosses the layer a long way off).
    /// range: 2000..80000
    /// unit: m
    /// area: Graphics/Sky
    pub SHADOW_REACH: f32 = 20000.0;
    /// Cloud shadows: the share of the clouds' extinction the sun's beam sees (light scattered forward stays in it:
    /// below 1 a cloud's shadow is not black).
    /// range: 0..1
    /// area: Graphics/Sky
    pub SHADOW_SOFT: f32 = 0.3;
    /// Cloud shadows: how much of the sun the clouds take from cars and props (0 none, 1 what they let through).
    /// range: 0..1
    /// area: Graphics/Sky
    pub CLOUD_LIT: f32 = 1.0;
    /// Cloud shadows: how much they darken the track (its light is baked, so a gentle tint: 1 = as deep as a car's
    /// shadow).
    /// range: 0..1
    /// area: Graphics/Sky
    pub CLOUD_WORLD: f32 = 0.6;
    /// Cirrus: its opacity where it is densest.
    /// range: 0..1
    /// area: Graphics/Sky
    pub CIRRUS_OPACITY: f32 = 0.4;
    /// Cirrus: its speed against the wind at the cumulus' height (the wind is stronger up there).
    /// range: 0..4
    /// area: Graphics/Sky
    pub CIRRUS_WIND: f32 = 1.5;
    /// Cirrus: how much of the sun disc it veils where it is densest.
    /// range: 0..1
    /// area: Graphics/Sky
    pub CIRRUS_SUN: f32 = 0.5;
    /// Cirrus: how much of the sun's light on the ground it takes where it is densest.
    /// range: 0..1
    /// area: Graphics/Sky
    pub CIRRUS_SHADOW: f32 = 0.3;
    /// God rays (#836 phase 3): how near the sun a gap in the clouds must be to throw a bright streak (an open sky's
    /// weight falls to 1/e this far from the sun) [design choice; the god rays' values tuned from shots on Atlantika:
    /// 15 lost the beams of clouds away from the sun, length and sector 40 made broad wedges, light 40 / dark 40 black
    /// wedges behind the clouds].
    /// range: 2..90
    /// unit: degrees
    /// area: Graphics/Sky
    pub SHAFT_GLOW: f32 = 30.0;
    /// God rays: how far a streak runs on past the cloud edge that throws it (to 1/e).
    /// range: 2..90
    /// unit: degrees
    /// area: Graphics/Sky
    pub SHAFT_LENGTH: f32 = 20.0;
    /// God rays: the sector of angles round the sun a streak is measured against (what is the same over it cancels:
    /// narrower keeps thinner beams, wider lets broad wedges through).
    /// range: 2..180
    /// unit: degrees
    /// area: Graphics/Sky
    pub SHAFT_SECTOR: f32 = 20.0;
    /// God rays: the bright streaks' light, times the clear sky's brightness behind them.
    /// range: 0..100
    /// area: Graphics/Sky
    pub SHAFT_LIGHT: f32 = 40.0;
    /// God rays: how much the dark streaks behind the clouds darken the sky.
    /// range: 0..40
    /// area: Graphics/Sky
    pub SHAFT_DARK: f32 = 8.0;
    /// God rays: their share over a cloud (1 as over the open sky).
    /// range: 0..1
    /// area: Graphics/Sky
    pub SHAFT_CLOUD: f32 = 0.4;
}

/// What the weather asks of the clouds. Today it is the track's recipe; the rain story (#201) will drive it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SkyWeather {
    /// how much of the sky the clouds cover, 0 .. 1
    pub coverage: f32,
    /// how much of their light the clouds lose, 0 (white) .. 1 (black)
    pub darkness: f32,
    /// the recipe's cloud density times this (1 = as the recipe; light rain's thin deck is below, #201 phase 4d)
    pub density: f32,
    /// the cloud base's height in the world (m)
    pub base_height: f32,
    /// the wind over the ground in the renderer's world space (x, z; m/s)
    pub wind: [f32; 2],
}

impl SkyWeather {
    pub fn of(r: &Recipe) -> Self {
        // the heading is clockwise from the game's +z; the renderer's z is the game's negated
        let h = r.wind_heading.to_radians();
        SkyWeather { coverage: r.cloud_cover.clamp(0.0, 1.0), darkness: 0.0, density: 1.0, base_height: r.cloud_base, wind: [h.sin() * r.wind_speed, -h.cos() * r.wind_speed] }
    }
}

/// Everything a layer is marched from but its camera and its time: a change marches a whole layer at once (in a running
/// day, `running`, not a change of the sun's place and light alone).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Params {
    base: f32,
    top: f32,
    weather: [f32; 4],
    sun_dir: [f32; 4],
    sun: [f32; 4],
    amb_up: [f32; 4],
    amb_down: [f32; 4],
    phase: [f32; 4],
    steps: [f32; 4],
    wind: [f32; 2],
    /// the cirrus: x its speed along `cirrus_dir` (m/s), z its height, w its cover
    cirrus: [f32; 4],
    cirrus_dir: [f32; 4],
    /// takram's layers, `CuU::lo` .. `CuU::profile`
    layers: [[f32; 4]; 9],
    /// rgb: a city's glow on the cloud bases (the recipe's `city_glow`, #439 phase 4)
    glow: [f32; 4],
    /// god rays (#836), `CuU::shaft` and `shaft_march`: x the player's percent / 100 (`god_rays`; 0 = off), y the
    /// recipe's GodRays (0 = off), z the gaps' glow round the sun, w a streak's length (rad); then the light, the
    /// darkening, the fan's sector (rad), the share over a cloud
    shaft: [f32; 4],
    shaft_march: [f32; 4],
    /// the Cloud quality (#439 phase 4): the shadow map's march steps and the slices of the cloud map marched a frame
    shadow_steps: f32,
    slices: u32,
    /// REMASTER time of day (#444 phase 7 stage B): the day runs, so the sun moves a little every few frames; a layer in
    /// work takes the new sun from its next slice on
    running: bool,
}

impl Params {
    /// `r`: the track's recipe (the layer's thickness and density), `w`: the weather, `sun_dir`: towards the track's
    /// sun, `b`: the built atmosphere (the sun's light at the camera and the clear sky's irradiance, before the exposure),
    /// `q`: the Cloud quality (its step scale and slices a frame).
    pub fn new(r: &Recipe, w: &SkyWeather, sun_dir: [f32; 3], b: &Baked, q: CloudQuality) -> Self {
        let s = Vec3::from(sun_dir).normalize_or(Vec3::Y);
        // takram's sky light takes the irradiance (`sky::irradiance_sh`)
        let amb = |d: [f32; 3]| crate::sky::eval_sh(&b.sh, d).map(|c| c.max(0.0));
        let (up, down) = (amb([0.0, 1.0, 0.0]), amb([0.0, -1.0, 0.0]));
        let luma = 0.2126 * b.sun[0] + 0.7152 * b.sun[1] + 0.0722 * b.sun[2];
        let k = SUN_WHITEN.get().clamp(0.0, 1.0);
        let sun = b.sun.map(|c| c + (luma - c) * k);
        // the cirrus streaks along the wind (the recipe's heading when it is calm)
        let h = r.wind_heading.to_radians();
        let wind = glam::Vec2::from(w.wind);
        let dir = wind.try_normalize().unwrap_or(glam::Vec2::new(h.sin(), -h.cos()));
        let thick = r.cloud_thickness.max(100.0);
        let [lo, hi] = [0, 1].map(|k| LAYER_SPLIT.map(|f| w.base_height + f[k] * thick));
        // lanes z, w: no layer (takram's unused channels, as webgpu-skyscape packs them)
        let pair = |v: [f32; 2], off: f32| [v[0], v[1], off, off];
        let dens = DENSITY_SCALE.get().max(0.0);
        // whole steps (the shader's loops count them); Medium keeps the tunables as they are
        let scaled = |n: f32| (n * q.steps()).round();
        let layers = [
            pair(lo, 1e6),
            pair(hi, 1e6),
            pair([dens; 2], 0.0),
            pair([1.0; 2], 0.0),
            pair([DETAIL_AMOUNT.get().clamp(0.0, 1.0); 2], 0.0),
            pair([WEATHER_EXP.get().max(0.1); 2], 1.0),
            pair([SHAPE_BIAS.get().max(0.01); 2], 1.0),
            pair([COVERAGE_FILTER.get().max(0.01); 2], 0.5),
            [PROFILE[0], PROFILE[1], POWDER_SCALE.get().clamp(0.0, 1.0), POWDER_EXP.get().max(0.0)],
        ];
        Params {
            base: w.base_height,
            top: w.base_height + thick,
            weather: [w.coverage, (r.cloud_density * w.density).max(0.0), w.darkness.clamp(0.0, 1.0), 1.0 / (HAZE_KM.get().max(0.1) * 1000.0)],
            sun_dir: [s.x, s.y, s.z, 0.0],
            sun: [sun[0], sun[1], sun[2], SUN_GAIN.get()],
            amb_up: [up[0], up[1], up[2], AMBIENT_GAIN.get()],
            amb_down: [down[0], down[1], down[2], 0.0],
            phase: [FORWARD_G.get(), BACK_G.get(), BACK_SHARE.get(), 0.0],
            steps: [scaled(STEPS.get()).clamp(1.0, 512.0), scaled(LIGHT_STEPS.get()).clamp(1.0, 32.0), LIGHT_REACH.get(), FAR_KM.get() * 1000.0],
            wind: w.wind,
            cirrus: [wind.length() * CIRRUS_WIND.get().max(0.0), 0.0, r.cirrus_height, r.cirrus_cover.clamp(0.0, 1.0)],
            cirrus_dir: [dir.x, dir.y, CIRRUS_OPACITY.get().clamp(0.0, 1.0), CIRRUS_SUN.get().clamp(0.0, 1.0)],
            layers,
            glow: [r.city_glow[0].max(0.0), r.city_glow[1].max(0.0), r.city_glow[2].max(0.0), 0.0],
            shaft: [1.0, r.god_rays.max(0.0), SHAFT_GLOW.get().clamp(0.1, 180.0).to_radians(), SHAFT_LENGTH.get().clamp(0.1, 180.0).to_radians()],
            shaft_march: [SHAFT_LIGHT.get().max(0.0), SHAFT_DARK.get().max(0.0), SHAFT_SECTOR.get().clamp(1.0, 358.0).to_radians(), SHAFT_CLOUD.get().clamp(0.0, 1.0)],
            shadow_steps: scaled(SHADOW_STEPS.get()).clamp(1.0, 256.0),
            slices: q.slices().clamp(1, SLICES),
            running: false,
        }
    }

    /// The same with the god rays at the player's `percent` (#836 phase 2, `RemasterView::god_rays`): a gain on what they
    /// change in the sky, 100 = as the track has them, 0 = none.
    pub fn god_rays(self, percent: u32) -> Self {
        let mut shaft = self.shaft;
        shaft[0] = percent as f32 / 100.0;
        Params { shaft, ..self }
    }

    /// The same, for a running day (`running`).
    pub fn running(self, on: bool) -> Self {
        Params { running: on, ..self }
    }

    /// `o` marches a whole layer after `self`: anything changed, or in a running day anything but the sun's place and light.
    fn renews(&self, o: &Params) -> bool {
        if !(self.running && o.running) {
            return self != o;
        }
        let light = Params { sun_dir: o.sun_dir, sun: o.sun, amb_up: o.amb_up, amb_down: o.amb_down, ..*self };
        light != *o
    }

    /// takram's evolution at `time` (s): how far the shape has sunk (m), wrapped at the shape tile.
    fn evolution(&self, time: f32) -> f32 {
        let speed = glam::Vec2::from(self.wind).length() as f64;
        (speed * time as f64 * EVOLUTION).rem_euclid(SHAPE_TILE) as f32
    }

    /// God rays are drawn (#836): a gain, a strength and a sun above the horizon.
    fn shafts_on(&self) -> bool {
        self.shaft[0] > 0.0 && self.shaft[1] > 0.0 && self.sun_dir[1] > 0.0
    }

    /// The cirrus' carry along the wind at `time` (s), wrapped at its tile.
    fn cirrus_drift(&self, time: f32) -> f32 {
        (self.cirrus[0] as f64 * time as f64).rem_euclid(CIRRUS_WRAP) as f32
    }
}

/// `cumulus.wgsl` `U`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CuU {
    origin: [f32; 4],
    field: [f32; 4],
    weather: [f32; 4],
    sun_dir: [f32; 4],
    sun: [f32; 4],
    amb_up: [f32; 4],
    amb_down: [f32; 4],
    phase: [f32; 4],
    steps: [f32; 4],
    map: [f32; 4],
    cirrus: [f32; 4],
    cirrus_dir: [f32; 4],
    lo: [f32; 4],
    hi: [f32; 4],
    dens: [f32; 4],
    shape_amt: [f32; 4],
    detail_amt: [f32; 4],
    wexp: [f32; 4],
    bias: [f32; 4],
    filt: [f32; 4],
    profile: [f32; 4],
    glow: [f32; 4],
    /// god rays (#836): `Params::shaft`, x 0 when they are off
    shaft: [f32; 4],
    shaft_march: [f32; 4],
}

impl CuU {
    fn new(p: &Params, origin: Vec3, time: f32) -> Self {
        // f64: an hour of wind is tens of km
        let drift = |w: f32| (w as f64 * time as f64).rem_euclid(WEATHER_TILE) as f32;
        CuU {
            origin: [origin.x, origin.y, origin.z, 0.0],
            field: [drift(p.wind[0]), drift(p.wind[1]), p.base, p.top],
            weather: p.weather,
            sun_dir: p.sun_dir,
            sun: p.sun,
            amb_up: p.amb_up,
            amb_down: p.amb_down,
            phase: [p.phase[0], p.phase[1], p.phase[2], p.evolution(time)],
            steps: p.steps,
            map: [MAP as f32, MAP_EDGE, 0.0, 0.0],
            cirrus: [p.cirrus_drift(time), 0.0, p.cirrus[2], p.cirrus[3]],
            cirrus_dir: p.cirrus_dir,
            lo: p.layers[0],
            hi: p.layers[1],
            dens: p.layers[2],
            shape_amt: p.layers[3],
            detail_amt: p.layers[4],
            wexp: p.layers[5],
            bias: p.layers[6],
            filt: p.layers[7],
            profile: p.layers[8],
            glow: p.glow,
            shaft: if p.shafts_on() { p.shaft } else { [0.0; 4] },
            shaft_march: p.shaft_march,
        }
    }
}

/// `cumulus.wgsl` `Shade`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadeU {
    area: [f32; 4],
    march: [f32; 4],
    light: [f32; 4],
}

/// Where the shadow map lies: its corner (renderer x, z) and a texel (m).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Window {
    corner: [f32; 2],
    texel: f32,
    /// the height the ground points stand at (m)
    height: f32,
}

impl Window {
    /// The window round the camera at `cam`: centred on the ground under it (what the view mostly shows; a point up
    /// high is looked up along the sun, so a raised camera's own sun is at the side), snapped to whole texels (the
    /// map does not swim as the camera moves).
    fn round(cam: Vec3) -> Self {
        let texel = SHADOW_SPAN.get().clamp(500.0, 100_000.0) / SHADE as f32;
        let centre = glam::Vec2::new(cam.x, cam.z);
        let corner = ((centre / texel).floor() - glam::Vec2::splat(SHADE as f32 / 2.0)) * texel;
        Window { corner: corner.into(), texel, height: (cam.y / SHADE_HEIGHT_STEP).round() * SHADE_HEIGHT_STEP }
    }
}

/// The ground point's shift along the sun per metre of height (renderer x, z): a point `h` m up shares the sun's way
/// with the ground point `xz + slope h`.
fn shade_slope(sun_dir: [f32; 4]) -> glam::Vec2 {
    let s = glam::Vec2::new(-sun_dir[0], -sun_dir[2]) / sun_dir[1].max(1e-3);
    s.clamp_length_max(SHADE_SLOPE)
}

/// A layer of the map: where its camera stood and its cloud time.
#[derive(Clone, Copy)]
struct Snap {
    origin: Vec3,
    time: f32,
    layer: usize,
}

struct State {
    /// the two layers shown, older first (None: nothing marched yet)
    shown: Option<[Snap; 2]>,
    /// the layer being marched, and how many of its slices are in
    back: Snap,
    slice: u32,
    params: Option<Params>,
    last: (Vec3, f32),
    /// march a whole layer at the next step (`Cumulus::cut`)
    force: bool,
    /// where the shadow map was last marched (None: never)
    shade: Option<Window>,
}

pub struct Cumulus {
    uniform: wgpu::Buffer,
    march: wgpu::ComputePipeline,
    march_bind: wgpu::BindGroup,
    /// group 1 of the march: slice 0..`SLICES`, then the whole layer
    slices: Vec<wgpu::BindGroup>,
    /// group 2 of the march: the layer written, then the scratch layer `raw` (god rays, index `LAYERS`)
    outs: Vec<wgpu::BindGroup>,
    compose: wgpu::ComputePipeline,
    /// per layer read
    compose_binds: Vec<wgpu::BindGroup>,
    dome: wgpu::BindGroup,
    shade_uniform: wgpu::Buffer,
    shadow: wgpu::ComputePipeline,
    /// groups 0, 1 and 2 of `cs_shadow`
    shadow_binds: [wgpu::BindGroup; 3],
    /// god rays (#836 phase 3): `cs_rays`, `cs_ray_fan` and `cs_ray_apply` with their group 0, and the apply's group 2
    /// per layer written
    rays: [(wgpu::ComputePipeline, wgpu::BindGroup); 3],
    ray_outs: Vec<wgpu::BindGroup>,
    state: RefCell<State>,
}

impl Cumulus {
    /// `dome_layout`: group 3 of the Dynamic sky's pipeline (`render.rs` `PipeSrc::sky_group`: the map at binding 8,
    /// its sampler at 9, the moon's disc (#630) at 10 and its relief at 11, the star grid (#630 phase 3) at 12: `moon` = [disc, relief, stars]). `shade`: the cloud shadow map (`SHADE` square, `SHADE_FORMAT`, owned by the renderer, which
    /// binds it in the scene's group 0). `clear` and `target`: the atmosphere's `clear_view` and `composed_target` (#597: owned
    /// views, so a worker can build this). Makes the noise at once.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, clear: wgpu::TextureView, target: wgpu::TextureView, dome_layout: &wgpu::BindGroupLayout, shade: &wgpu::TextureView, moon: [&wgpu::TextureView; 3]) -> Self {
        let t0 = std::time::Instant::now();
        let tex = |label, size: (u32, u32, u32), dimension, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
                mip_level_count: 1,
                sample_count: 1,
                dimension,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let (d2, d3) = (wgpu::TextureDimension::D2, wgpu::TextureDimension::D3);
        // takram's noise (#629), uploaded once; the volumes with their mips (#631: read at the sample's footprint)
        use wgpu::util::DeviceExt;
        let data = |label, size: u32, dimension, format, mips: u32, bytes: &[u8]| {
            let depth = if dimension == d3 { size } else { 1 };
            let desc = wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: depth },
                mip_level_count: mips,
                sample_count: 1,
                dimension,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            };
            device.create_texture_with_data(queue, &desc, wgpu::util::TextureDataOrder::LayerMajor, bytes).create_view(&Default::default())
        };
        let r8 = wgpu::TextureFormat::R8Unorm;
        let levels = |size: u32| size.ilog2() + 1;
        let shape = data("cloud shape", SHAPE, d3, r8, levels(SHAPE), &mip_chain(SHAPE_BIN, SHAPE));
        let detail = data("cloud detail", DETAIL, d3, r8, levels(DETAIL), &mip_chain(DETAIL_BIN, DETAIL));
        let layer_map = data("cloud layers", LAYER_MAP, d2, NOISE, 1, &layer_map());
        let weather = tex("cirrus weather", (WEATHER, WEATHER, 1), d2, NOISE).create_view(&Default::default());
        let map = tex("cloud map", (MAP, MAP, LAYERS as u32), d2, FORMAT);
        let layer = |k: usize| map.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: k as u32, array_layer_count: Some(1), ..Default::default() });
        let layers = map.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let sampler = |label, mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                // the noise volumes' mips (#631); the maps have one level
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let (rep, clamp) = (sampler("cloud noise", wgpu::AddressMode::Repeat), sampler("cloud map", wgpu::AddressMode::ClampToEdge));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sky clouds shader"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("cumulus.wgsl")) });
        // auto layouts: each entry point binds only what it uses
        let pipe = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
        };
        let bind = |p: &wgpu::ComputePipeline, group: u32, entries: &[(u32, wgpu::BindingResource)]| {
            let entries: Vec<wgpu::BindGroupEntry> = entries.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("sky clouds"), layout: &p.get_bind_group_layout(group), entries: &entries })
        };
        use wgpu::BindingResource as R;
        // the cirrus' fibres, once
        {
            let p_weather = pipe("cs_weather");
            let b = bind(&p_weather, 0, &[(1, R::TextureView(&weather))]);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sky cloud noise") });
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky cloud noise"), timestamp_writes: None });
                pass.set_pipeline(&p_weather);
                pass.set_bind_group(0, &b, &[]);
                pass.dispatch_workgroups(WEATHER.div_ceil(WORKGROUP), WEATHER.div_ceil(WORKGROUP), 1);
            }
            queue.submit([enc.finish()]);
        }
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("sky clouds"), size: std::mem::size_of::<CuU>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let u = uniform.as_entire_binding();
        let march = pipe("cs_march");
        let march_bind = bind(
            &march,
            0,
            &[(2, u.clone()), (3, R::TextureView(&weather)), (4, R::TextureView(&shape)), (5, R::TextureView(&detail)), (6, R::Sampler(&rep)), (7, R::TextureView(&clear)), (11, R::TextureView(&layer_map))],
        );
        let slice = |v: [u32; 4]| {
            let b = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("sky cloud slice"), contents: bytemuck::cast_slice(&v), usage: wgpu::BufferUsages::UNIFORM });
            bind(&march, 1, &[(0, b.as_entire_binding())])
        };
        let mut slices: Vec<wgpu::BindGroup> = (0..SLICES).map(|k| slice([SLICE_ORDER[k as usize] % STRIDE, SLICE_ORDER[k as usize] / STRIDE, STRIDE, 0])).collect();
        slices.push(slice([0, 0, 1, 0]));
        // god rays (#836 phase 3): the scratch layer a layer is marched into while they are on, the ray map's smear (a
        // buffer: read by `textureLoad`-like index only) and its streaks (sampled, so a filterable format)
        let raw = tex("sky cloud map raw", (MAP, MAP, 1), d2, FORMAT).create_view(&Default::default());
        let mut outs: Vec<wgpu::BindGroup> = (0..LAYERS).map(|k| bind(&march, 2, &[(0, R::TextureView(&layer(k)))])).collect();
        outs.push(bind(&march, 2, &[(0, R::TextureView(&raw))]));
        let smear = device.create_buffer(&wgpu::BufferDescriptor { label: Some("sky cloud ray smear"), size: (RAYS_W * RAYS_H * 8) as u64, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let streaks = tex("sky cloud rays", (RAYS_W, RAYS_H, 1), d2, FORMAT).create_view(&Default::default());
        let rays = {
            let p_rays = pipe("cs_rays");
            let b_rays = bind(&p_rays, 0, &[(2, u.clone()), (8, R::Sampler(&clamp)), (9, R::TextureView(&raw)), (12, smear.as_entire_binding())]);
            let p_fan = pipe("cs_ray_fan");
            let b_fan = bind(&p_fan, 0, &[(2, u.clone()), (12, smear.as_entire_binding()), (13, R::TextureView(&streaks))]);
            let p_apply = pipe("cs_ray_apply");
            let b_apply = bind(&p_apply, 0, &[(2, u.clone()), (6, R::Sampler(&rep)), (7, R::TextureView(&clear)), (9, R::TextureView(&raw)), (14, R::TextureView(&streaks))]);
            [(p_rays, b_rays), (p_fan, b_fan), (p_apply, b_apply)]
        };
        let ray_outs = (0..LAYERS).map(|k| bind(&rays[2].0, 2, &[(0, R::TextureView(&layer(k)))])).collect();
        let compose = pipe("cs_compose");
        let compose_binds = (0..LAYERS).map(|k| bind(&compose, 0, &[(2, u.clone()), (7, R::TextureView(&clear)), (8, R::Sampler(&clamp)), (9, R::TextureView(&layer(k))), (10, R::TextureView(&target))])).collect();
        let dome = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky cloud map"),
            layout: dome_layout,
            entries: &[wgpu::BindGroupEntry { binding: 8, resource: R::TextureView(&layers) }, wgpu::BindGroupEntry { binding: 9, resource: R::Sampler(&clamp) }, wgpu::BindGroupEntry { binding: 10, resource: R::TextureView(moon[0]) }, wgpu::BindGroupEntry { binding: 11, resource: R::TextureView(moon[1]) }, wgpu::BindGroupEntry { binding: 12, resource: R::TextureView(moon[2]) }],
        });
        let shade_uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("sky cloud shadow"), size: std::mem::size_of::<ShadeU>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let shadow = pipe("cs_shadow");
        let shadow_binds = [
            bind(&shadow, 0, &[(2, u.clone()), (3, R::TextureView(&weather)), (4, R::TextureView(&shape)), (5, R::TextureView(&detail)), (6, R::Sampler(&rep)), (11, R::TextureView(&layer_map))]),
            bind(&shadow, 1, &[(1, shade_uniform.as_entire_binding())]),
            bind(&shadow, 2, &[(1, R::TextureView(shade))]),
        ];
        log::debug!(target: "render", "dynamic sky clouds: set up in {:.1} ms", t0.elapsed().as_secs_f32() * 1000.0);
        let state = State { shown: None, back: Snap { origin: Vec3::ZERO, time: 0.0, layer: 1 }, slice: 0, params: None, last: (Vec3::ZERO, 0.0), force: false, shade: None };
        Cumulus { uniform, march, march_bind, slices, outs, compose, compose_binds, dome, shade_uniform, shadow, shadow_binds, rays, ray_outs, state: RefCell::new(state) }
    }

    /// Group 3 of the Dynamic sky's pipeline: the map's layers and their sampler.
    pub fn dome_bind(&self) -> &wgpu::BindGroup {
        &self.dome
    }

    /// The next step marches a whole layer (a camera cut the distance test would miss, `Gpu::cut`).
    pub fn cut(&self) {
        self.state.borrow_mut().force = true;
    }

    /// A layer is marched: `dome_rows` has clouds to show.
    pub fn ready(&self) -> bool {
        self.state.borrow().shown.is_some()
    }

    /// Once a frame, before anything reads the capture: march a slice of the layer in work for the camera `cam` and the
    /// cloud time `time` (s), or a whole layer when there is none, `p` changed, the camera jumped (`cut` m) or the clock
    /// did. A view that is not the main one (`main` off: mirror, viewport) only marches when there is nothing to show.
    /// A finished layer goes into the capture too, and a main view marches the cloud shadow map for `cam` and `time`.
    /// Its own encoder, submitted here.
    #[allow(clippy::too_many_arguments)]
    pub fn step(&self, device: &wgpu::Device, queue: &wgpu::Queue, atm: &Atmosphere, p: &Params, cam: Vec3, time: f32, cut: f32, main: bool) {
        let mut st = self.state.borrow_mut();
        let jumped = main && (cam.distance(st.last.0) > cut || time < st.last.1 || time - st.last.1 > CLOCK_JUMP);
        let renewed = st.params.is_none_or(|q| q.renews(p));
        let whole = st.shown.is_none() || st.force || renewed || jumped;
        if !whole && !main {
            return;
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sky clouds") });
        let mut composed = None;
        if whole {
            let why = if st.shown.is_none() { "first" } else if st.force { "cut" } else if renewed { "params" } else { "jump" };
            log::debug!(target: "render", "dynamic sky clouds: a whole layer ({why}, main {main}; camera moved {:.1} m, clock {:+.3} s)", cam.distance(st.last.0), time - st.last.1);
            let snap = Snap { origin: cam, time, layer: 0 };
            queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&CuU::new(p, cam, time)));
            self.march_pass(&mut enc, SLICES as usize, 0, p.shafts_on());
            self.rays_pass(&mut enc, 0, p);
            (st.shown, st.back, st.slice) = (Some([snap; 2]), Snap { layer: 1, ..snap }, 0);
            composed = Some(0);
        } else {
            if st.slice == 0 {
                (st.back.origin, st.back.time) = (cam, time);
            }
            queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&CuU::new(p, st.back.origin, st.back.time)));
            // the Cloud quality's slices a frame (no more than the layer has left); with god rays into the scratch layer
            // (a change of them is a change of `p`: a whole layer, so a layer is never half in each)
            for _ in 0..p.slices.min(SLICES - st.slice) {
                self.march_pass(&mut enc, st.slice as usize, st.back.layer, p.shafts_on());
                st.slice += 1;
            }
            if st.slice == SLICES {
                self.rays_pass(&mut enc, st.back.layer, p);
                let [older, newer] = st.shown.expect("a layer is shown");
                // the layer neither shown as the newer one nor just marched
                let free = (0..LAYERS).find(|&k| k != newer.layer && k != st.back.layer).unwrap_or(older.layer);
                composed = Some(st.back.layer);
                (st.shown, st.back, st.slice) = (Some([newer, st.back]), Snap { layer: free, ..st.back }, 0);
            }
        }
        if let Some(k) = composed {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky cloud capture"), timestamp_writes: None });
            pass.set_pipeline(&self.compose);
            pass.set_bind_group(0, &self.compose_binds[k], &[]);
            let (w, h) = crate::atmosphere::CAPTURE;
            pass.dispatch_workgroups(w.div_ceil(WORKGROUP), h.div_ceil(WORKGROUP), 1);
            atm.composed_mips(&mut pass);
        }
        if main {
            let win = Window::round(cam);
            let drift = |w: f32| (w as f64 * time as f64).rem_euclid(WEATHER_TILE) as f32;
            let u = ShadeU {
                area: [win.corner[0], win.corner[1], win.texel, win.height],
                march: [drift(p.wind[0]), drift(p.wind[1]), p.shadow_steps, SHADOW_REACH.get().max(100.0)],
                light: [SHADOW_SOFT.get().max(0.0), CIRRUS_SHADOW.get().clamp(0.0, 1.0), p.cirrus_drift(time), p.evolution(time)],
            };
            queue.write_buffer(&self.shade_uniform, 0, bytemuck::bytes_of(&u));
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky cloud shadow"), timestamp_writes: None });
            pass.set_pipeline(&self.shadow);
            for (k, b) in self.shadow_binds.iter().enumerate() {
                pass.set_bind_group(k as u32, b, &[]);
            }
            pass.dispatch_workgroups(SHADE.div_ceil(WORKGROUP), SHADE.div_ceil(WORKGROUP), 1);
            drop(pass);
            st.shade = Some(win);
        }
        queue.submit([enc.finish()]);
        (st.params, st.last, st.force) = (Some(*p), (cam, time), false);
    }

    /// God rays (#836 phase 3): the scratch layer, finished, into the layer `layer` with its streaks, when they are on.
    fn rays_pass(&self, enc: &mut wgpu::CommandEncoder, layer: usize, p: &Params) {
        if !p.shafts_on() {
            return;
        }
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky cloud god rays"), timestamp_writes: None });
        let [(rays, b_rays), (fan, b_fan), (apply, b_apply)] = &self.rays;
        pass.set_pipeline(rays);
        pass.set_bind_group(0, b_rays, &[]);
        pass.dispatch_workgroups(RAYS_W.div_ceil(64), 1, 1);
        pass.set_pipeline(fan);
        pass.set_bind_group(0, b_fan, &[]);
        pass.dispatch_workgroups(RAYS_H, 1, 1);
        pass.set_pipeline(apply);
        pass.set_bind_group(0, b_apply, &[]);
        pass.set_bind_group(2, &self.ray_outs[layer], &[]);
        pass.dispatch_workgroups(MAP.div_ceil(WORKGROUP), MAP.div_ceil(WORKGROUP), 1);
    }

    /// `which`: a slice, or `SLICES` for every texel; into the layer `layer`, or with `raw` into the scratch layer.
    fn march_pass(&self, enc: &mut wgpu::CommandEncoder, which: usize, layer: usize, raw: bool) {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky cloud march"), timestamp_writes: None });
        pass.set_pipeline(&self.march);
        pass.set_bind_group(0, &self.march_bind, &[]);
        pass.set_bind_group(1, &self.slices[which], &[]);
        pass.set_bind_group(2, &self.outs[if raw { LAYERS } else { layer }], &[]);
        let side = if which == SLICES as usize { MAP } else { MAP / STRIDE };
        pass.dispatch_workgroups(side.div_ceil(WORKGROUP), side.div_ceil(WORKGROUP), 1);
    }

    /// `Globals::sky_cu` for a view whose camera is at `cam` at the cloud time `time`: per shown layer the lookup's
    /// offset (the camera's move since the layer's, less the wind's drift), the weight of the newer layer, the
    /// reference height above the camera, the two layers' indices and the map's scale; w of the last row = 1: on.
    pub fn dome_rows(&self, cam: Vec3, time: f32) -> [[f32; 4]; 3] {
        let st = self.state.borrow();
        let (Some([a, b]), Some(p)) = (st.shown, st.params) else { return [[0.0; 4]; 3] };
        let delta = |s: &Snap| cam - s.origin - Vec3::new(p.wind[0], 0.0, p.wind[1]) * (time - s.time);
        let (da, db) = (delta(&a), delta(&b));
        let height = p.base + PARALLAX_HEIGHT.get().clamp(0.0, 1.0) * (p.top - p.base) - cam.y;
        [[da.x, da.y, da.z, st.slice as f32 / SLICES as f32], [db.x, db.y, db.z, height.max(100.0)], [a.layer as f32, b.layer as f32, 0.5 / MAP_EDGE, 1.0]]
    }

    /// `Globals::sky_shade` (and the volumetric fog's copy): where the cloud shadow map lies (its corner, 1 / its
    /// span, the height of its ground points) and how it is looked up (the slope along the sun, the strengths on lit
    /// objects and on the world). Zero (off) before a main view has marched it.
    pub fn shade_rows(&self) -> [[f32; 4]; 2] {
        let st = self.state.borrow();
        let (Some(w), Some(p)) = (st.shade, st.params) else { return [[0.0; 4]; 2] };
        let slope = shade_slope(p.sun_dir);
        [[w.corner[0], w.corner[1], 1.0 / (w.texel * SHADE as f32), w.height], [slope.x, slope.y, CLOUD_LIT.get().clamp(0.0, 1.0), CLOUD_WORLD.get().clamp(0.0, 1.0)]]
    }
}

/// takram's local weather map as RGBA rows, bottom row first (as webgpu-skyscape uploads it). A broken asset gives a
/// clear sky rather than a panic.
fn layer_map() -> Vec<u8> {
    let size = (LAYER_MAP * LAYER_MAP * 4) as usize;
    let Some((LAYER_MAP, LAYER_MAP, src)) = crate::app_icon::decode(LAYER_PNG) else {
        log::warn!(target: "render", "dynamic sky clouds: the cloud weather map would not decode, no cumulus");
        return vec![0; size];
    };
    let row = (LAYER_MAP * 4) as usize;
    src[..size].chunks_exact(row).rev().flatten().copied().collect()
}

/// A cubic noise volume (`size` texels each way, one byte each, x fastest) with its mips appended, each the 2x2x2 box
/// average of the one before, down to one texel (#631: `cumulus.wgsl` `media` reads them at the sample's footprint).
fn mip_chain(level0: &[u8], size: u32) -> Vec<u8> {
    let mut out = level0.to_vec();
    let mut prev = level0.to_vec();
    let mut n = size as usize;
    while n > 1 {
        let h = n / 2;
        let mut next = vec![0u8; h * h * h];
        for z in 0..h {
            for y in 0..h {
                for x in 0..h {
                    let mut sum = 0u32;
                    for k in 0..8 {
                        let (dx, dy, dz) = (k & 1, (k >> 1) & 1, k >> 2);
                        sum += prev[((2 * z + dz) * n + 2 * y + dy) * n + 2 * x + dx] as u32;
                    }
                    next[(z * h + y) * h + x] = ((sum + 4) / 8) as u8;
                }
            }
        }
        out.extend_from_slice(&next);
        prev = next;
        n = h;
    }
    out
}

/// The order the slices of a layer are marched in (texel offsets x + `STRIDE` y): spread out, so an unfinished layer
/// would be even (it is never shown; the order only spreads the cost of cloudy and clear parts).
const SLICE_ORDER: [u32; SLICES as usize] = [0, 10, 2, 8, 5, 15, 7, 13, 1, 11, 3, 9, 4, 14, 6, 12];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_cover_every_texel_once() {
        let mut seen = SLICE_ORDER;
        seen.sort_unstable();
        assert_eq!(seen.to_vec(), (0..SLICES).collect::<Vec<_>>());
    }

    #[test]
    fn weather_from_the_recipe() {
        let w = SkyWeather::of(&Recipe { wind_heading: 90.0, wind_speed: 10.0, cloud_cover: 2.0, ..Recipe::BASE });
        // heading 90 = the game's +x, the same in the renderer
        assert!((w.wind[0] - 10.0).abs() < 1e-4 && w.wind[1].abs() < 1e-4, "{:?}", w.wind);
        assert_eq!(w.coverage, 1.0);
        // heading 0 = the game's +z = the renderer's -z
        let w = SkyWeather::of(&Recipe { wind_heading: 0.0, wind_speed: 10.0, ..Recipe::BASE });
        assert!(w.wind[0].abs() < 1e-4 && (w.wind[1] + 10.0).abs() < 1e-4, "{:?}", w.wind);
    }

    #[test]
    fn drift_wraps_at_the_weather_tile() {
        let b = Baked { horizon: [0.0; 3], sh: [[0.0; 3]; 9], sun: [1.0; 3] };
        let w = SkyWeather { coverage: 0.5, darkness: 0.0, density: 1.0, base_height: 1500.0, wind: [10.0, -20.0] };
        let p = Params::new(&Recipe::BASE, &w, [0.0, 1.0, 0.0], &b, CloudQuality::Medium);
        // 6000 s of wind: 60 km and -120 km
        let u = CuU::new(&p, Vec3::ZERO, 6000.0);
        assert!((u.field[0] - 60000.0).abs() < 0.5 && (u.field[1] - 80000.0).abs() < 0.5, "{:?}", u.field);
        assert_eq!((u.field[2], u.field[3]), (1500.0, 4000.0));
        // the cirrus: 1.5 x |wind| along the wind, wrapped at its stretched tile
        let speed = (10.0f64 * 10.0 + 20.0 * 20.0).sqrt() * 1.5;
        assert!((u.cirrus[0] as f64 - (speed * 6000.0).rem_euclid(CIRRUS_WRAP)).abs() < 1.0, "{:?}", u.cirrus);
        assert!((glam::Vec2::new(p.cirrus_dir[0], p.cirrus_dir[1]).length() - 1.0).abs() < 1e-5);
    }

    /// #444 phase 7 stage B: in a running day the sun's place and light alone do not march a whole layer
    #[test]
    fn running_day_keeps_the_layer() {
        let w = SkyWeather { coverage: 0.5, darkness: 0.0, density: 1.0, base_height: 1500.0, wind: [3.0, 4.0] };
        let b = |k: f32| Baked { horizon: [0.0; 3], sh: [[k; 3]; 9], sun: [k; 3] };
        let p = |d: [f32; 3], k: f32, on: bool| Params::new(&Recipe::BASE, &w, d, &b(k), CloudQuality::Medium).running(on);
        let (a, moved) = (p([0.0, 1.0, 0.0], 1.0, true), p([0.1, 1.0, 0.0], 0.9, true));
        assert!(!a.renews(&moved) && !a.renews(&a));
        // a still sun's move, the day switched on or off, or anything else changed: a whole layer
        assert!(p([0.0, 1.0, 0.0], 1.0, false).renews(&p([0.1, 1.0, 0.0], 0.9, false)));
        assert!(p([0.0, 1.0, 0.0], 1.0, false).renews(&a));
        let other = Params::new(&Recipe { cloud_density: 2.0, ..Recipe::BASE }, &w, [0.1, 1.0, 0.0], &b(0.9), CloudQuality::Medium).running(true);
        assert!(a.renews(&other));
    }

    #[test]
    fn takram_layers_from_the_recipe() {
        let b = Baked { horizon: [0.0; 3], sh: [[0.0; 3]; 9], sun: [1.0; 3] };
        let w = SkyWeather { coverage: 0.5, darkness: 0.0, density: 1.0, base_height: 1500.0, wind: [3.0, 4.0] };
        let p = Params::new(&Recipe { cloud_thickness: 2000.0, cloud_density: 2.0, ..Recipe::BASE }, &w, [0.0, 1.0, 0.0], &b, CloudQuality::Medium);
        let u = CuU::new(&p, Vec3::ZERO, 0.0);
        // two overlapping layers between the recipe's base and top; lanes z, w off
        assert_eq!(u.lo, [1500.0, 1840.0, 1e6, 1e6]);
        assert_eq!(u.hi, [2400.0, 3500.0, 1e6, 1e6]);
        assert_eq!((u.field[2], u.field[3]), (1500.0, 3500.0));
        assert_eq!((u.dens[2], u.dens[3]), (0.0, 0.0));
        // CloudDensity scales the scattering coefficient
        assert_eq!(u.weather[1], 2.0);
        // the evolution: 0.2 m per metre of wind (5 m/s), wrapped at the shape tile
        let e = p.evolution(10_000.0) as f64;
        assert!((e - (5.0 * 10_000.0 * EVOLUTION).rem_euclid(SHAPE_TILE)).abs() < 0.01, "{e}");
        assert!(e < SHAPE_TILE);
    }

    #[test]
    fn cloud_quality_scales_the_march() {
        let b = Baked { horizon: [0.0; 3], sh: [[0.0; 3]; 9], sun: [1.0; 3] };
        let w = SkyWeather::of(&Recipe::BASE);
        let [lo, mid, hi] = CloudQuality::ALL.map(|q| Params::new(&Recipe::BASE, &w, [0.0, 1.0, 0.0], &b, q));
        // Medium is the tunables as they are
        assert_eq!((mid.steps[0], mid.steps[1], mid.shadow_steps, mid.slices), (STEPS.get(), LIGHT_STEPS.get(), SHADOW_STEPS.get(), 1));
        assert_eq!((lo.steps[0], lo.steps[1], lo.shadow_steps, lo.slices), (32.0, 3.0, 12.0, 1));
        assert_eq!((hi.steps[0], hi.steps[1], hi.shadow_steps, hi.slices), (96.0, 9.0, 36.0, 2));
        // a change of quality marches a whole layer (the params differ)
        assert!(lo != mid && mid != hi);
        // the slices a frame divide a layer
        assert!(CloudQuality::ALL.iter().all(|q| SLICES.is_multiple_of(q.slices())));
    }

    #[test]
    fn takram_noise_is_whole() {
        assert_eq!(SHAPE_BIN.len(), (SHAPE * SHAPE * SHAPE) as usize);
        assert_eq!(DETAIL_BIN.len(), (DETAIL * DETAIL * DETAIL) as usize);
        let m = layer_map();
        assert_eq!(m.len(), (LAYER_MAP * LAYER_MAP * 4) as usize);
        // not the blank fallback: the two cumulus channels hold weather
        assert!(m.as_chunks::<4>().0.iter().any(|t| t[0] > 128) && m.as_chunks::<4>().0.iter().any(|t| t[1] > 128));
    }

    #[test]
    fn noise_mips_down_to_one_texel() {
        // 4^3 + 2^3 + 1
        let v: Vec<u8> = (0..64u32).map(|i| (i * 4) as u8).collect();
        let m = mip_chain(&v, 4);
        assert_eq!(m.len(), 64 + 8 + 1);
        assert_eq!(&m[..64], &v[..]);
        // the first 2x2x2 block: texels 0, 1, 4, 5, 16, 17, 20, 21 (x 4)
        assert_eq!(m[64], ([0, 1, 4, 5, 16, 17, 20, 21].iter().sum::<u32>() * 4 / 8) as u8);
        let mean = v.iter().map(|&b| b as f32).sum::<f32>() / 64.0;
        assert!((m[72] as f32 - mean).abs() <= 1.0, "{} {mean}", m[72]);
        assert_eq!(mip_chain(SHAPE_BIN, SHAPE).len(), (0..=SHAPE.ilog2()).map(|k| ((SHAPE >> k) as usize).pow(3)).sum::<usize>());
    }

    /// #836: no strength or a sun under the horizon switches the god rays off (no ray passes, the march writes the layer
    /// itself: byte-identical); the player's percent is the gain, the recipe's GodRays the strength, angles in radians
    #[test]
    fn god_rays_switch() {
        let b = Baked { horizon: [0.0; 3], sh: [[0.0; 3]; 9], sun: [1.0; 3] };
        let w = SkyWeather { coverage: 0.5, darkness: 0.0, density: 1.0, base_height: 1500.0, wind: [3.0, 4.0] };
        let p = |g: f32, sun: [f32; 3]| Params::new(&Recipe { god_rays: g, ..Recipe::BASE }, &w, sun, &b, CloudQuality::Medium);
        let up = Vec3::new(0.3, 0.6, -0.2).normalize().to_array();
        assert!(p(1.0, up).shafts_on() && !p(0.0, up).shafts_on() && !p(1.0, [0.3, -0.1, 0.0]).shafts_on());
        assert_eq!(CuU::new(&p(0.0, up), Vec3::ZERO, 0.0).shaft, [0.0; 4]);
        assert!(!p(1.0, up).god_rays(0).shafts_on());
        assert_eq!(p(1.0, up).god_rays(100), p(1.0, up));
        let u = CuU::new(&p(0.5, up).god_rays(150), Vec3::ZERO, 0.0);
        assert_eq!(&u.shaft[..2], &[1.5, 0.5]);
        assert!((u.shaft[3] - SHAFT_LENGTH.get().to_radians()).abs() < 1e-6 && u.shaft_march[2] > 0.0 && u.shaft_march[2] < std::f32::consts::TAU);
        // the fan's workgroup array and the buffer agree with the shader's sizes
        let src = include_str!("cumulus.wgsl");
        assert!(src.contains(&format!("const RAY_W: u32 = {RAYS_W}u;")) && src.contains(&format!("const RAY_H: u32 = {RAYS_H}u;")));
    }

    #[test]
    fn shadow_window_in_whole_texels() {
        let a = Window::round(Vec3::new(100.0, 0.0, 200.0));
        // a small move keeps the window; the corner is a whole number of texels; the camera is inside
        assert_eq!(a, Window::round(Vec3::new(100.5, 3.0, 200.5)));
        assert_eq!(Window::round(Vec3::new(100.0, 37.0, 200.0)).height, 40.0);
        assert!((a.corner[0] / a.texel).fract().abs() < 1e-3);
        let span = a.texel * SHADE as f32;
        assert!(a.corner[0] < 100.0 && a.corner[0] + span > 100.0 && a.corner[1] < 200.0 && a.corner[1] + span > 200.0, "{a:?}");
        // the lookup's slope points away from the sun, and is held for a sun on the horizon
        let sun = Vec3::new(0.3, 0.5, -0.4).normalize();
        let s = shade_slope([sun.x, sun.y, sun.z, 0.0]);
        assert!(s.x < 0.0 && s.y > 0.0, "{s:?}");
        assert!(shade_slope([1.0, 0.0, 0.0, 0.0]).length() <= SHADE_SLOPE + 1e-3);
    }
}
