// REMASTER Dynamic sky clouds (#439 phase 2, cumulus.rs) [design choice, not in the original]: volumetric cumulus.
// The cloud model (#629) is takram's: `layer_weather`, `media` and `multiple_scattering` below are ported from
// @takram/three-clouds 0.7.6 (MIT, Copyright (c) 2024 Shota Matsuda) by way of the WGSL port in webgpu-skyscape
// (src/clouds/wgsl/, MIT, Copyright (c) 2026 nagoya0); its precomputed noise is assets/sky/clouds/ (licences there).
// Two cumulus layers, one per channel of takram's weather map, rounded by a semi-circle height scale and shaped by
// takram's shape and detail volumes; lit by eight octaves of multiple scattering on a dual-lobe Henyey-Greenstein
// phase, the sky's light by a crude height gradient, the powder term, and integrated over a step in the energy-
// conserving way (Frostbite 2016, 5.6.3).
// They are not marched into the screen but into a sky map by direction, one for every view: stereographic, the zenith
// in the middle, the horizon a circle (p = d.xz / (1 + d.y)). A texel holds the finished sky towards its direction
// (clear sky x transmittance + cloud light, before the exposure) and the clouds' transmittance (not faded by the haze)
// in alpha, for the sun and moon discs. The clouds stand 1.5 km and more above the track, behind everything drawn, so no depth is read.
// Left out of takram on purpose: the screen-space march and its temporal upscaling, the cascaded beer shadow maps (the
// sun's optical depth is marched here, `light_depth` [APPROX]), turbulence, and the sun's light by height. Light shafts
// came back as the god rays (#836 phase 3): radial streaks from the sun through the finished layer, `cs_rays` below.
// REMASTER #631: with no temporal average a sample stands alone, so the shape and detail noise are read at the mip
// of the sample's footprint (a map texel across the ray, a fine step along it) instead of takram's mip cut-off of the
// detail; at mip 0 the 5 m detail made dots and rows of dots in thin clouds.
// 1. cs_weather: the cirrus' fibres, once (the cumulus noise is takram's, uploaded by cumulus.rs).
// 2. cs_march: one slice of the map's texels (or all of them) for the layer's camera and cloud time.
// 3. cs_compose: the clear capture with the clouds of a finished layer, in the HDRI's layout, for the reflections.
// 4. cs_shadow (#439 phase 3): what the clouds let through of the sun over the ground round the camera, every frame,
//    for the light of the scene (shader.wgsl `cloud_sun`).
// 5. God rays (#836 phase 3), when a layer is finished: cs_rays, cs_ray_fan, cs_ray_apply.
// A thin cirrus layer (phase 3) sits on a plane high above the cumulus, in the map behind them.
// The world is flat with the planet's fall added to the height (alt = y + r^2 / 2R): the layer dips to the horizon.

struct U {
    // xyz: the layer's camera (the renderer's world space, m)
    origin: vec4<f32>,
    // xy: how far the wind has carried the clouds (m, wrapped at the weather tile), z: the lowest layer's base, w: the
    // highest layer's top (m)
    field: vec4<f32>,
    // x: takram's coverage 0..1, y: the scattering coefficient (extinction per metre at density 1), z: darkness 0..1,
    // w: 1 / the haze distance (m)
    weather: vec4<f32>,
    // xyz: towards the sun
    sun_dir: vec4<f32>,
    // rgb: the sun's light at the camera (before the exposure), w: its gain on the clouds
    sun: vec4<f32>,
    // rgb: the sky's irradiance from above, w: takram's sky light scale
    amb_up: vec4<f32>,
    // rgb: the irradiance from below (the ground's bounce)
    amb_down: vec4<f32>,
    // x: forward g, y: backward g, z: the backward lobe's share, w: the shape's evolution along the up axis (m, wrapped
    // at the shape tile)
    phase: vec4<f32>,
    // x: march steps (fine steps = this x COARSE over the ray's way through the layer), y: light steps, z: the light
    // march's reach (m), w: the farthest cloud (m)
    steps: vec4<f32>,
    // x: the map's size (texels), y: the stereographic radius at the map's edge
    map: vec4<f32>,
    // cirrus: x how far the wind has carried it along `cirrus_dir` (m, wrapped at its stretched tile), z its height (m),
    // w its cover 0..1
    cirrus: vec4<f32>,
    // xy: the wind's direction (renderer x, z), z: the cirrus' opacity at its densest, w: how much of the sun disc it veils
    cirrus_dir: vec4<f32>,
    // takram's layers, one per lane (x, y the cumulus; z, w off: heights 1e6, density 0): base and top heights (m),
    // density scale, shape and detail amounts, weather exponent, shape-altering bias, coverage filter width
    lo: vec4<f32>,
    hi: vec4<f32>,
    dens: vec4<f32>,
    shape_amt: vec4<f32>,
    detail_amt: vec4<f32>,
    wexp: vec4<f32>,
    bias: vec4<f32>,
    filt: vec4<f32>,
    // x, y: the density profile over a layer's height (linear, constant), z: powder scale, w: powder exponent
    profile: vec4<f32>,
    // rgb: a city's glow on the cloud bases (#439 phase 4; 0 off)
    glow: vec4<f32>,
    // god rays (#836, `cs_rays`): x the player's percent / 100, y the recipe's GodRays, z the gaps' glow round the sun
    // (rad), w how far a streak runs on (rad)
    shaft: vec4<f32>,
    // x: the beams' light, y: the streaks' darkening, z: the fan's sector (rad), w: their share over a cloud
    shaft_march: vec4<f32>,
};

// xy: the first texel of this slice, z: its stride (1 = every texel)
struct Slice {
    v: vec4<u32>,
};

@group(0) @binding(1) var weather_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> u: U;
// the cirrus' fibres (b; `cs_weather`)
@group(0) @binding(3) var weather_tex: texture_2d<f32>;
// takram's shape (128^3) and shape detail (32^3) noise, r8
@group(0) @binding(4) var shape_tex: texture_3d<f32>;
@group(0) @binding(5) var detail_tex: texture_3d<f32>;
// takram's local weather (512^2): one channel per layer
@group(0) @binding(11) var layers_tex: texture_2d<f32>;
// linear, repeating
@group(0) @binding(6) var rep_samp: sampler;
// the clear sky's capture (atmosphere.wgsl `cs_capture`)
@group(0) @binding(7) var clear_tex: texture_2d<f32>;
// linear, clamped
@group(0) @binding(8) var clamp_samp: sampler;
@group(0) @binding(9) var map_in: texture_2d<f32>;
@group(0) @binding(10) var composed_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(0) var<uniform> sl: Slice;
@group(2) @binding(0) var map_out: texture_storage_2d<rgba16float, write>;

// cs_shadow's own: the window over the ground and this frame's drift (cumulus.rs `ShadeU`)
struct Shade {
    // xy: the window's corner (renderer x, z; m), z: a texel (m), w: the height the ground points stand at (m)
    area: vec4<f32>,
    // xy: the cumulus' drift now (m), z: march steps, w: the longest way marched towards the sun (m)
    march: vec4<f32>,
    // x: the share of the extinction the sun's beam sees, y: how much of the sun the cirrus takes at its densest,
    // z: the cirrus' drift now (m), w: the shape's evolution now (m)
    light: vec4<f32>,
};
@group(1) @binding(1) var<uniform> sh: Shade;
@group(2) @binding(1) var shade_out: texture_storage_2d<rgba8unorm, write>;
// god rays (#836 phase 3): the ray map round the sun, x the angle round it, y the angle from it (`RAY_W` x `RAY_H`):
// `cs_rays` writes the smeared openness (x) and whether the texel is above the horizon (y), `cs_ray_fan` the streaks
// (r of `rays_out`), `cs_ray_apply` reads them (`rays_tex`)
@group(0) @binding(12) var<storage, read_write> rays_buf: array<vec2<f32>>;
@group(0) @binding(13) var rays_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(14) var rays_tex: texture_2d<f32>;

const PI: f32 = 3.1415927;
// the planet's radius (m), atmosphere.wgsl R_GROUND
const PLANET: f32 = 6360000.0;
// what one tile of each noise covers (m): takram's repeats (shape 0.0003, detail 0.006 per metre) and webgpu-skyscape's
// 100 km weather tile, a multiple of both (30 and 600 tiles), so the wind's drift wraps there (cumulus.rs `WEATHER_TILE`)
const WEATHER_TILE: f32 = 100000.0;
const SHAPE_TILE: f32 = 3333.3333;
const DETAIL_TILE: f32 = 166.66667;
// a texel of the shape (128^3) and the detail (32^3) at mip 0 (m)
const SHAPE_TEXEL: f32 = SHAPE_TILE / 128.0;
const DETAIL_TEXEL: f32 = DETAIL_TILE / 32.0;
// #631 [design choice, tuned from shots]: a march sample's footprint, over which the noise is averaged (its mip): this
// many map texels across the ray and fine steps along it (a whole step over-softens a thick, dense layer's billows;
// half lets specks back near the horizon). Both 0: mip 0, the unfiltered look before #631.
const BLUR_ACROSS: f32 = 1.0;
const BLUR_ALONG: f32 = 0.75;
// how much of the ground's bounce reaches a cloud's base [design choice; takram's GROUND_BOUNCE marches it]
const GROUND_BOUNCE: f32 = 0.35;
// a point under this much weather density is clear air (takram)
const EMPTY: f32 = 1e-5;
// the march: a coarse step is this many fine ones; the shortest fine step (m); the most steps of both kinds a ray
// takes, times the march steps of cumulus.rs `STEPS` (#631: a ray all in thin cloud takes COARSE fine steps per march
// step and some re-entries, so 3 cut it off two thirds of the way and the clouds behind were lost); the empty fine
// steps after which the coarse ones come back
const COARSE: f32 = 4.0;
const FINE_MIN: f32 = 25.0;
const ITERATIONS: f32 = 5.0;
const MISSES: i32 = 6;
// the map hands over to the capture below the horizon between these heights of the direction (shader.wgsl CU_LOW)
const LOW: vec2<f32> = vec2<f32>(-0.04, -0.02);
// cirrus [design choice]: what one tile of its noise covers across the wind (m), how many times longer it is along the
// wind (streaks), and how soft its edge is in the noise's units
const CIRRUS_TILE: f32 = 12800.0;
const CIRRUS_STRETCH: f32 = 4.0;
const CIRRUS_SOFT: f32 = 0.3;
// God rays (#836 phase 3): the ray map's size, angles round the sun x angles from it (cumulus.rs `RAYS_W`, `RAYS_H`;
// sizes, not tuning values: `RAY_W` is the fan's workgroup array), and how far from the sun it reaches (rad, 90 degrees)
const RAY_W: u32 = 1024u;
const RAY_H: u32 = 256u;
const RAY_ARC: f32 = 1.5707964;
// the fan's threads (a ring of `RAY_W` texels, `RAY_W / RAY_FAN` each)
const RAY_FAN: u32 = 256u;
// God rays: the streaks fade out over the last share of the ray map's reach, and in over this height of the direction
// above the horizon [design choice]
const RAY_FADE: f32 = 0.7;
const RAY_HORIZON: f32 = 0.03;
// God rays: the most a beam adds, times the clear sky's own brightness behind it [design choice]
const RAY_MAX: f32 = 2.0;

// ---- noise -----------------------------------------------------------------------------------
fn pcg3(v: vec3<u32>) -> vec3<u32> {
    var x = v * 1664525u + vec3<u32>(1013904223u);
    x.x += x.y * x.z;
    x.y += x.z * x.x;
    x.z += x.x * x.y;
    x ^= x >> vec3<u32>(16u);
    x.x += x.y * x.z;
    x.y += x.z * x.x;
    x.z += x.x * x.y;
    return x;
}

// three numbers in 0..1 for a point of a lattice that repeats every `period` cells
fn lattice(c: vec3<i32>, period: i32, seed: u32) -> vec3<f32> {
    let w = (c % period + period) % period;
    return vec3<f32>(pcg3(vec3<u32>(w) + vec3<u32>(seed, seed * 7u + 3u, seed * 13u + 5u))) * (1.0 / 4294967295.0);
}

// gradient noise, about -0.7..0.7, `freq` cells to the tile
fn perlin(p: vec3<f32>, freq: i32, seed: u32) -> f32 {
    let q = p * f32(freq);
    let c = vec3<i32>(floor(q));
    let f = q - floor(q);
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var v: array<f32, 8>;
    for (var k = 0; k < 8; k++) {
        let o = vec3<i32>(k & 1, (k >> 1u) & 1, (k >> 2u) & 1);
        let grad = normalize(lattice(c + o, freq, seed) * 2.0 - 1.0 + vec3<f32>(1e-4));
        v[k] = dot(grad, f - vec3<f32>(o));
    }
    let a = mix(mix(v[0], v[1], w.x), mix(v[2], v[3], w.x), w.y);
    let b = mix(mix(v[4], v[5], w.x), mix(v[6], v[7], w.x), w.y);
    return mix(a, b, w.z);
}

// 0..1
fn perlin_fbm(p: vec3<f32>, freq: i32, octaves: i32, seed: u32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    var fr = freq;
    for (var o = 0; o < octaves; o++) {
        sum += amp * perlin(p, fr, seed + u32(o));
        norm += amp;
        amp *= 0.5;
        fr *= 2;
    }
    return clamp(sum / norm * 0.9 + 0.5, 0.0, 1.0);
}

// The cirrus' map: b its fibres (ridged: where the fBm crosses its middle, in patches). r and g are unused since the
// cumulus read takram's weather map (#629).
@compute @workgroup_size(8, 8)
fn cs_weather(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(weather_out);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let p = vec3<f32>((vec2<f32>(id.xy) + 0.5) / vec2<f32>(dim), 0.37);
    let ridge = 1.0 - abs(perlin_fbm(p, 8, 5, 90u) * 2.0 - 1.0);
    // in patches: whole stretches of sky without any, others streaked
    let patches = smoothstep(0.35, 0.7, perlin_fbm(p, 2, 3, 91u));
    let fibres = ridge * ridge * patches;
    textureStore(weather_out, id.xy, vec4<f32>(0.0, 0.0, fibres, 1.0));
}

// ---- takram's cloud model (#629) -------------------------------------------------------------
// From @takram/three-geospatial (MIT, Copyright (c) 2024 Shota Matsuda), by way of webgpu-skyscape remapClamped4.wgsl.
fn remap4(x: vec4<f32>, a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return saturate((x - a) / max(b - a, vec4<f32>(1e-7)));
}

// Port of sampleWeather() from @takram/three-clouds 0.7.6 (src/shaders/clouds.glsl), MIT, Copyright (c) 2024 Shota
// Matsuda, by way of webgpu-skyscape cloudWeather.wgsl (MIT, Copyright (c) 2026 nagoya0). Changes: the uniforms come
// from `u`; the weather map is looked up at `xz` (the wind's drift taken out) over the ground, at mip 0; `h` is the
// altitude with the planet's fall. Returns each layer's height fraction (column 0) and its coverage-modulated density
// (column 1).
fn layer_weather(xz: vec2<f32>, h: f32) -> mat2x4<f32> {
    let height_fraction = remap4(vec4<f32>(h), u.lo, u.hi);
    let local = pow(textureSampleLevel(layers_tex, rep_samp, xz / WEATHER_TILE, 0.0), u.wexp);
    // round the clouds towards the top with a semi-circle transform
    let biased = pow(height_fraction, u.bias);
    let x = clamp(biased * 2.0 - 1.0, vec4<f32>(-1.0), vec4<f32>(1.0));
    let height_scale = 1.0 - x * x;
    // coverage modulation, after Skybolt's clouds
    let factor = 1.0 - u.weather.x * height_scale;
    let density = remap4(mix(local, vec4<f32>(1.0), u.filt), factor, factor + u.filt);
    return mat2x4<f32>(height_fraction, density);
}

// The mip of a noise with texels of `texel` m that averages over a footprint of `fp` m (#631).
fn mip(fp: f32, texel: f32) -> f32 {
    return log2(max(fp / texel, 1.0));
}

// Port of sampleMedia() from @takram/three-clouds 0.7.6 (src/shaders/clouds.glsl), MIT, Copyright (c) 2024 Shota
// Matsuda, by way of webgpu-skyscape cloudMedia.wgsl (MIT, Copyright (c) 2026 nagoya0). Changes: the uniforms come from
// `u`; `q` has the wind's drift taken out and `evo` (m) moves the shape down the up axis (takram's evolution along the
// surface normal); `detail` off skips the detail noise (the light march, the shadow map, the coarse steps); `fp` the
// sample's footprint (m, #631), the noise read at its mip; no turbulence, no exponential profile term, no absorption.
// Returns (extinction per metre, sky gradient).
fn media(q: vec3<f32>, w: mat2x4<f32>, evo: f32, fp: f32, detail: bool) -> vec2<f32> {
    let hf = w[0];
    let shape = textureSampleLevel(shape_tex, rep_samp, vec3<f32>(q.x, q.y - evo, q.z) / SHAPE_TILE, mip(fp, SHAPE_TEXEL)).r;
    var density = remap4(w[1], vec4<f32>(1.0 - shape) * u.shape_amt, vec4<f32>(1.0));
    if (detail) {
        let n = textureSampleLevel(detail_tex, rep_samp, q / DETAIL_TILE, mip(fp, DETAIL_TEXEL)).r;
        // fluffy at the top and whippy at the bottom
        var modifier = mix(vec4<f32>(pow(n, 6.0)), vec4<f32>(1.0 - n), remap4(hf, vec4<f32>(0.2), vec4<f32>(0.4)));
        modifier = mix(vec4<f32>(0.0), modifier, u.detail_amt);
        density = remap4(density * 2.0, modifier * 0.5, vec4<f32>(1.0));
    }
    // density profile over each layer's height
    density = saturate(density * u.dens * (u.profile.x * hf + vec4<f32>(u.profile.y)));
    let sum = density.x + density.y + density.z + density.w;
    let weight = density / max(sum, 1e-7);
    // crude approximation of the sky gradient, for the sky light
    let gradient = dot(hf * 0.5 + 0.5, weight);
    return vec2<f32>(sum * u.weather.y, gradient);
}

// Port of henyeyGreenstein(), phaseFunction() and approximateMultipleScattering() from @takram/three-clouds 0.7.6
// (src/shaders/clouds.frag), MIT, Copyright (c) 2024 Shota Matsuda, by way of webgpu-skyscape
// cloudMultipleScattering.wgsl (MIT, Copyright (c) 2026 nagoya0). After Wrenninge et al., "Oz: The Great and
// Volumetric": each octave halves the scattering, the extinction and the phase's anisotropy. `ph`: (g1, g2, the second
// lobe's share).
fn multiple_scattering(depth: f32, cos_theta: f32, ph: vec3<f32>) -> f32 {
    var a = 1.0;
    var b = 1.0;
    var c = 1.0;
    var scattering = 0.0;
    for (var i = 0; i < 8; i++) {
        let g = ph.xy * c;
        let g2 = g * g;
        let hgv = (1.0 / (4.0 * PI)) * (1.0 - g2) / max(vec2<f32>(1e-7), pow(1.0 + g2 - 2.0 * g * cos_theta, vec2<f32>(1.5)));
        scattering += a * exp(-depth * b) * dot(hgv, vec2<f32>(1.0 - ph.z, ph.z));
        a *= 0.5;
        b *= 0.5;
        c *= 0.5;
    }
    return scattering;
}

// One light for every cloud, cumulus and cirrus alike [design choice, #632]: the sun through the multiple scattering
// octaves after `tau` of cloud (takram's clouds.frag), the sky's irradiance from above scaled by `sky_up` (the height
// gradient) plus the ground's bounce scaled by `base_share` (1 at the base, 0 at the top), all dimmed by the weather's
// darkness; then a city's glow from below (#439 phase 4), strongest at the base and fading upwards as the cloud
// swallows it [design choice], not dimmed by the darkness (a rain cloud over a city glows too). rgb, before the exposure.
fn cloud_light(tau: f32, cosv: f32, sky_up: f32, base_share: f32) -> vec3<f32> {
    let sky = (u.amb_up.rgb * sky_up + u.amb_down.rgb * (GROUND_BOUNCE * base_share)) * (u.amb_up.w / (4.0 * PI));
    return (u.sun.rgb * (u.sun.w * multiple_scattering(tau, cosv, u.phase.xyz)) + sky) * (1.0 - u.weather.z) + u.glow.rgb * (base_share * base_share);
}

// ---- march -----------------------------------------------------------------------------------
// The clouds' optical depth between `q` and the sun, over `u.steps.y` steps that grow with the distance up to
// `u.steps.z` m, without the detail [APPROX: takram marches two steps and reads the rest from its beer shadow maps];
// the shape read at the footprint `fp` of the sample lit.
fn light_depth(q: vec3<f32>, fp: f32) -> f32 {
    var tau = 0.0;
    var t0 = 0.0;
    let n = u.steps.y;
    for (var i = 0.0; i < n; i += 1.0) {
        let f = (i + 1.0) / n;
        let t1 = u.steps.z * f * f;
        let s = q + u.sun_dir.xyz * (0.5 * (t0 + t1));
        let w = layer_weather(s.xz, s.y);
        if (any(w[1] > vec4<f32>(EMPTY))) {
            tau += media(s, w, u.phase.w, fp, false).x * (t1 - t0);
        }
        t0 = t1;
    }
    return tau;
}

// Distance along a ray that climbs `s` per metre from `h` metres under a height, on the flat world with the planet's
// fall (alt = y + (1 - s^2) t^2 / 2R): the stable root, as atmosphere.wgsl `ray_sphere`.
fn reach(h: f32, s: f32) -> f32 {
    return 2.0 * h / (s + sqrt(max(s * s + 2.0 * (1.0 - s * s) * h / PLANET, 1e-12)));
}

// What `march` finds: `c` the clouds' light (rgb) and what they let through (a), both faded into the haze with their
// distance (the look of the cloud against the sky), and `through`, what they let through of a disc behind them, not
// faded: the haze lies in front of a cloud, so a moon or a sun behind a thick one is hidden whatever its distance.
struct Cloud {
    c: vec4<f32>,
    through: f32,
}

// The clouds towards `d`: rgb their light, a what they let through, both faded into the haze with their distance.
// Coarse steps cross the clear air (the weather and the shape alone); where they find cloud, fine steps take over
// from the start of that step, and hand back after `MISSES` empty ones. `foot`: the angle a map texel spans towards
// `d` (rad); every sample, coarse or fine, reads the noise at the fine step's footprint, so the coarse test finds what
// the fine steps would (#631).
fn march(d: vec3<f32>, foot: f32) -> Cloud {
    let none = Cloud(vec4<f32>(0.0, 0.0, 0.0, 1.0), 1.0);
    let y0 = u.origin.y;
    let hb = u.field.z - y0;
    let ht = u.field.w - y0;
    // (a camera above the layer sees none: the tracks are far below it)
    if (ht <= 0.0 || u.weather.x <= 0.0) {
        return none;
    }
    let s = d.y;
    let c2 = max(1.0 - s * s, 0.0);
    var t0 = 0.0;
    if (hb > 0.0) {
        t0 = reach(hb, s);
    }
    let t1 = min(reach(ht, s), u.steps.w);
    if (t0 >= t1) {
        return none;
    }
    let dt_f = max((t1 - t0) / (u.steps.x * COARSE), FINE_MIN);
    let dt_c = dt_f * COARSE;
    let limit = i32(u.steps.x * ITERATIONS);
    let cosv = dot(d, u.sun_dir.xyz);
    let span = max(u.field.w - u.field.z, 1.0);
    var through = 1.0;
    var light = vec3<f32>(0.0);
    var tw = 0.0;
    var ws = 0.0;
    var t = t0;
    var in_cloud = false;
    var miss = 0;
    for (var i = 0; i < limit && t < t1; i++) {
        let dt = select(dt_c, dt_f, in_cloud);
        let tm = t + 0.5 * dt;
        let alt = y0 + s * tm + c2 * tm * tm / (2.0 * PLANET);
        let q = vec3<f32>(u.origin.x + d.x * tm - u.field.x, alt, u.origin.z + d.z * tm - u.field.y);
        let w = layer_weather(q.xz, alt);
        let fp = max(BLUR_ACROSS * foot * tm, BLUR_ALONG * dt_f);
        var m = vec2<f32>(0.0);
        if (any(w[1] > vec4<f32>(EMPTY))) {
            // a coarse step looks at the shape alone (the detail only takes away where the shape is nought)
            m = media(q, w, u.phase.w, fp, in_cloud);
        }
        if (!in_cloud) {
            if (m.x > 0.0) {
                in_cloud = true;
                miss = 0;
            } else {
                t += dt_c;
            }
            continue;
        }
        let ext = m.x;
        if (ext > EMPTY) {
            miss = 0;
            let tau = light_depth(q, fp);
            // takram's light at a sample (clouds.frag marchClouds): the sun through the multiple scattering octaves,
            // the sky's by the height gradient; plus the ground's bounce at the base [design choice]
            let h1 = clamp((alt - u.field.z) / span, 0.0, 1.0);
            var rad = cloud_light(tau, cosv, m.y, 1.0 - h1);
            // scattering equals extinction (no absorption); the powder darkens the thin skin
            rad *= ext * (1.0 - u.profile.z * exp(-ext * u.profile.w));
            // energy-conserving integration over the step (Frostbite 2016, 5.6.3)
            let st = exp(-ext * dt_f);
            light += through * (rad - rad * st) / max(ext, 1e-7);
            tw += through * (1.0 - st) * tm;
            ws += through * (1.0 - st);
            through *= st;
            if (through < 0.01) {
                through = 0.0;
                break;
            }
        } else {
            miss++;
            if (miss >= MISSES) {
                in_cloud = false;
            }
        }
        t += dt_f;
    }
    if (ws <= 0.0) {
        return none;
    }
    let fade = exp(-(tw / ws) * u.weather.w);
    return Cloud(vec4<f32>(light * fade, 1.0 - (1.0 - through) * fade), through);
}

// ---- cirrus ----------------------------------------------------------------------------------
// The cirrus' opacity at the point `xz` of its plane (renderer x, z), `drift` the wind's carry along its direction:
// the weather map's fibres, stretched along the wind, thresholded by the cover.
fn cirrus_alpha(xz: vec2<f32>, drift: f32) -> f32 {
    let cover = u.cirrus.w;
    if (cover <= 0.0) {
        return 0.0;
    }
    let w = u.cirrus_dir.xy;
    let a = vec2<f32>(dot(xz, w) - drift, dot(xz, vec2<f32>(-w.y, w.x)));
    let n = textureSampleLevel(weather_tex, rep_samp, a / (CIRRUS_TILE * vec2<f32>(CIRRUS_STRETCH, 1.0)), 0.0).b;
    let lo = 1.0 - cover;
    return smoothstep(lo - CIRRUS_SOFT * 0.5, lo + CIRRUS_SOFT * 0.5, n) * u.cirrus_dir.z;
}

// The cirrus towards `d`: rgb its light, a its opacity, both faded into the haze with their distance.
fn cirrus(d: vec3<f32>) -> vec4<f32> {
    let h = u.cirrus.z - u.origin.y;
    if (u.cirrus.w <= 0.0 || h <= 0.0) {
        return vec4<f32>(0.0);
    }
    let t = reach(h, d.y);
    let a = cirrus_alpha(u.origin.xz + d.xz * t, u.cirrus.x);
    if (a <= 0.0) {
        return vec4<f32>(0.0);
    }
    // the cumulus' own light, as at the top of a cloud: the sun unshadowed, the sky from above [design choice, #632]
    let cosv = dot(d, u.sun_dir.xyz);
    let lit = cloud_light(0.0, cosv, 1.0, 0.0);
    let fade = exp(-t * u.weather.w);
    return vec4<f32>(lit * (a * fade), a * fade);
}

// the clear sky towards `d` (shader.wgsl `dome_radiance` without the turn and the exposure)
fn clear_sky(d: vec3<f32>) -> vec3<f32> {
    let half = 0.5 / f32(textureDimensions(clear_tex).y);
    let uv = vec2<f32>(atan2(d.x, -d.z) / (2.0 * PI) + 0.5, clamp(acos(clamp(d.y, -1.0, 1.0)) / PI, half, 1.0 - half));
    return textureSampleLevel(clear_tex, rep_samp, uv, 0.0).rgb;
}

@compute @workgroup_size(8, 8)
fn cs_march(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = id.xy * sl.v.z + sl.v.xy;
    let size = u32(u.map.x);
    if (texel.x >= size || texel.y >= size) {
        return;
    }
    let p = ((vec2<f32>(texel) + 0.5) / u.map.x - 0.5) * 2.0 * u.map.y;
    let r2 = dot(p, p);
    let d = vec3<f32>(2.0 * p.x, 1.0 - r2, 2.0 * p.y) / (1.0 + r2);
    // the angle of a texel: the stereographic radius is tan(zenith angle / 2), so d(angle) = 2 dr / (1 + r^2)
    let cl = march(d, 4.0 * u.map.y / (u.map.x * (1.0 + r2)));
    let c = cl.c;
    // the cirrus behind the cumulus; it veils the sun disc a little. The map's alpha is the cumulus' own transmittance,
    // not faded by the haze: a cloud 3 km away let 7% of the moon through even when opaque (#630)
    let ci = cirrus(d);
    let sky = clear_sky(d) * (1.0 - ci.a) + ci.rgb;
    let rgb = sky * c.a + c.rgb;
    textureStore(map_out, texel, vec4<f32>(rgb, cl.through * (1.0 - ci.a * u.cirrus_dir.w)));
}

// ---- compose ---------------------------------------------------------------------------------
// The capture the reflections, the water and the dome under the horizon read (group 0 binding 5 of the scene): the
// clear capture, with a finished layer of the map above the horizon. Same size and layout as the clear one.
@compute @workgroup_size(8, 8)
fn cs_compose(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(composed_out);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(dim);
    let az = (uv.x - 0.5) * 2.0 * PI;
    let polar = uv.y * PI;
    let d = vec3<f32>(sin(polar) * sin(az), cos(polar), -sin(polar) * cos(az));
    var c = textureLoad(clear_tex, vec2<i32>(id.xy), 0).rgb;
    if (d.y > LOW.x) {
        let p = d.xz / (1.0 + d.y);
        let m = textureSampleLevel(map_in, clamp_samp, p * (0.5 / u.map.y) + 0.5, 0.0).rgb;
        c = mix(c, m, smoothstep(LOW.x, LOW.y, d.y));
    }
    textureStore(composed_out, id.xy, vec4<f32>(c, 1.0));
}

// ---- shadow ----------------------------------------------------------------------------------
// What the clouds let through of the sun at the ground point of a texel (`sh.area`: the window round the camera), on
// the sun's way up through the layers (the planet's fall as in `march`, the media as `light_depth`, no detail: a
// shadow 1.5 km down is soft anyway), times the cirrus' veil where that way crosses its plane. A point at another
// height is looked up along the sun's direction (shader.wgsl `cloud_sun`), so one map serves every height. r = that share
// of the light (soft: `SHADOW_SOFT`), g = the sun disc's own visibility (`cloud_disc`, #798 phase 2c).
@compute @workgroup_size(8, 8)
fn cs_shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(shade_out);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let t = sun_through(sh.area.xy + (vec2<f32>(id.xy) + 0.5) * sh.area.z, sh.area.w);
    textureStore(shade_out, id.xy, vec4<f32>(t.x, t.y, 0.0, 1.0));
}

// What the clouds let through of the sun at the ground point `g0` (renderer x, z) standing at `y0`: x the soft share
// (`sh.light.x` of the extinction), y the beam (the sun disc's own visibility).
fn sun_through(g0: vec2<f32>, y0: f32) -> vec2<f32> {
    let s = u.sun_dir.y;
    let c2 = max(1.0 - s * s, 0.0);
    var through = 1.0;
    // (#798 phase 2c) the direct beam too, for the glass glare and the panes' sun glint (shader.wgsl `cloud_disc`): the
    // sun disc's own visibility, full extinction (the soft `through` keeps the forward-scattered light a diffuse surface
    // still gets, a mirror image of the sun does not)
    var beam = 1.0;
    let hb = u.field.z - y0;
    let ht = u.field.w - y0;
    if (ht > 0.0 && u.weather.x > 0.0) {
        var t0 = 0.0;
        if (hb > 0.0) {
            t0 = reach(hb, s);
        }
        let t1 = min(reach(ht, s), sh.march.w);
        if (t1 > t0) {
            let n = sh.march.z;
            let dt = (t1 - t0) / n;
            var tau = 0.0;
            for (var i = 0.0; i < n; i += 1.0) {
                let tm = t0 + (i + 0.5) * dt;
                let alt = y0 + s * tm + c2 * tm * tm / (2.0 * PLANET);
                let q = vec3<f32>(g0.x + u.sun_dir.x * tm - sh.march.x, alt, g0.y + u.sun_dir.z * tm - sh.march.y);
                let w = layer_weather(q.xz, alt);
                if (any(w[1] > vec4<f32>(EMPTY))) {
                    // mip 0 as before #631 (the shadow is soft by its distance anyway)
                    tau += media(q, w, sh.light.w, 0.0, false).x * dt;
                }
            }
            through = exp(-tau * sh.light.x);
            beam = exp(-tau);
        }
    }
    let hc = u.cirrus.z - y0;
    if (u.cirrus.w > 0.0 && hc > 0.0) {
        let t = min(reach(hc, s), sh.march.w);
        let ca = cirrus_alpha(g0 + u.sun_dir.xz * t, sh.light.z);
        through *= 1.0 - ca * sh.light.y;
        // (the veil over the sun disc, as `cs_march` gives the map's alpha)
        beam *= 1.0 - ca * u.cirrus_dir.w;
    }
    return vec2<f32>(through, beam);
}

// ---- god rays --------------------------------------------------------------------------------
// REMASTER god rays (#836 phase 3) [design choice, not in the original; APPROX, not physical]: crepuscular rays as radial
// streaks round the sun, made from a finished layer of the map (`map_in`, its alpha what the clouds let through) and
// written into the layer (`map_out`), so the reflections and the water get them through `cs_compose`. Not on the screen
// but by direction, so a sun off the picture casts them as well. In a ray map of polar angles round the sun:
// 1. `cs_rays` smears the clouds' openness outward from the sun along each angle round it (a running mean that forgets
//    over `u.shaft.w`), an open sky weighted by its nearness to the sun (`u.shaft.z`): a gap near the sun throws a long
//    bright streak, a cloud a dark one;
// 2. `cs_ray_fan` takes from each texel the mean over a sector of angles round it (`u.shaft_march.z`): whatever is even
//    round the sun (an open sky, a glow round it, a sun behind one big cloud) cancels, only the streaks stay;
// 3. `cs_ray_apply` adds the bright streaks in the sun's tint (relative to the clear sky behind, `u.shaft_march.x`) and
//    darkens the dark ones (`u.shaft_march.y`), less over a cloud (`u.shaft_march.w`).
// Replaced phase 1's haze march under the cloud base (a beam seen end-on, a 117 m air map: soft patches, not beams).

// the sun's frame: x, y across it, z towards it
fn sun_frame() -> mat3x3<f32> {
    let s = u.sun_dir.xyz;
    var a = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(s.y) > 0.99) {
        a = vec3<f32>(1.0, 0.0, 0.0);
    }
    let e1 = normalize(cross(a, s));
    return mat3x3<f32>(e1, cross(s, e1), s);
}

// the direction `th` (rad) from the sun at the angle `phi` round it
fn ray_dir(f: mat3x3<f32>, phi: f32, th: f32) -> vec3<f32> {
    return f[2] * cos(th) + (f[0] * cos(phi) + f[1] * sin(phi)) * sin(th);
}

// the ray map's uv of `d` (x repeats; y over 1 is past its reach)
fn ray_uv(f: mat3x3<f32>, d: vec3<f32>) -> vec2<f32> {
    let th = acos(clamp(dot(d, f[2]), -1.0, 1.0));
    let phi = atan2(dot(d, f[1]), dot(d, f[0]));
    return vec2<f32>(phi / (2.0 * PI) + 0.5, th / RAY_ARC);
}

// the sky map's uv of `d` (as `cs_compose`)
fn map_uv(d: vec3<f32>) -> vec2<f32> {
    return d.xz / (1.0 + d.y) * (0.5 / u.map.y) + 0.5;
}

// One angle round the sun a thread, outward from it; under the horizon a texel counts as open and as no sky (y 0).
@compute @workgroup_size(64)
fn cs_rays(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= RAY_W) {
        return;
    }
    let f = sun_frame();
    let phi = ((f32(i) + 0.5) / f32(RAY_W) - 0.5) * 2.0 * PI;
    let dth = RAY_ARC / f32(RAY_H);
    let k = exp(-dth / max(u.shaft.w, 1e-3));
    var b = 0.0;
    for (var j = 0u; j < RAY_H; j++) {
        let th = (f32(j) + 0.5) * dth;
        let d = ray_dir(f, phi, th);
        var open = 1.0;
        var sky = 0.0;
        if (d.y > 0.0) {
            open = textureSampleLevel(map_in, clamp_samp, map_uv(d), 0.0).a;
            sky = 1.0;
        }
        let l = open * exp(-th / max(u.shaft.z, 1e-3));
        b = select(mix(l, b, k), l, j == 0u);
        rays_buf[j * RAY_W + i] = vec2<f32>(b, sky);
    }
}

var<workgroup> fan_b: array<f32, RAY_W>;
var<workgroup> fan_n: array<f32, RAY_W>;
var<workgroup> part_b: array<f32, RAY_FAN>;
var<workgroup> part_n: array<f32, RAY_FAN>;

// The sum over the ring's texels 0..=x (x any whole number: the ring repeats), from the prefix sums in `fan_b`, `fan_n`.
fn fan_cum(x: i32) -> vec2<f32> {
    let w = i32(RAY_W);
    let m = ((x % w) + w) % w;
    let laps = f32((x - m) / w);
    return laps * vec2<f32>(fan_b[RAY_W - 1u], fan_n[RAY_W - 1u]) + vec2<f32>(fan_b[m], fan_n[m]);
}

// One ring (an angle from the sun) a workgroup: the smeared openness less its mean over the sector round each texel,
// the sky's texels only.
@compute @workgroup_size(256)
fn cs_ray_fan(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let j = wg.x;
    let per = RAY_W / RAY_FAN;
    var sb = 0.0;
    var sn = 0.0;
    for (var k = 0u; k < per; k++) {
        let i = li * per + k;
        let v = rays_buf[j * RAY_W + i];
        sb += v.x * v.y;
        sn += v.y;
        fan_b[i] = sb;
        fan_n[i] = sn;
    }
    part_b[li] = sb;
    part_n[li] = sn;
    workgroupBarrier();
    if (li == 0u) {
        var ab = 0.0;
        var an = 0.0;
        for (var t = 0u; t < RAY_FAN; t++) {
            let pb = part_b[t];
            let pn = part_n[t];
            part_b[t] = ab;
            part_n[t] = an;
            ab += pb;
            an += pn;
        }
    }
    workgroupBarrier();
    for (var k = 0u; k < per; k++) {
        let i = li * per + k;
        fan_b[i] += part_b[li];
        fan_n[i] += part_n[li];
    }
    workgroupBarrier();
    let h = clamp(i32(round(u.shaft_march.z / (4.0 * PI) * f32(RAY_W))), 1, i32(RAY_W / 2u) - 1);
    for (var k = 0u; k < per; k++) {
        let i = li * per + k;
        let v = rays_buf[j * RAY_W + i];
        let s = fan_cum(i32(i) + h) - fan_cum(i32(i) - h - 1);
        var c = 0.0;
        if (v.y > 0.5 && s.y > 0.5) {
            c = v.x - s.x / s.y;
        }
        textureStore(rays_out, vec2<u32>(i, j), vec4<f32>(c, 0.0, 0.0, 1.0));
    }
}

// The layer with its streaks: `map_in` the layer as marched, `map_out` the layer shown (alpha as marched: the discs).
@compute @workgroup_size(8, 8)
fn cs_ray_apply(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = u32(u.map.x);
    if (id.x >= size || id.y >= size) {
        return;
    }
    let c = textureLoad(map_in, vec2<i32>(id.xy), 0);
    var rgb = c.rgb;
    let p = ((vec2<f32>(id.xy) + 0.5) / u.map.x - 0.5) * 2.0 * u.map.y;
    let r2 = dot(p, p);
    let d = vec3<f32>(2.0 * p.x, 1.0 - r2, 2.0 * p.y) / (1.0 + r2);
    if (d.y > 0.0) {
        let uv = ray_uv(sun_frame(), d);
        if (uv.y < 1.0) {
            let hv = 0.5 / f32(RAY_H);
            let s = textureSampleLevel(rays_tex, rep_samp, vec2<f32>(uv.x, clamp(uv.y, hv, 1.0 - hv)), 0.0).r;
            let w = u.shaft.x * u.shaft.y * mix(u.shaft_march.w, 1.0, c.a) * (1.0 - smoothstep(RAY_FADE, 1.0, uv.y)) * smoothstep(0.0, RAY_HORIZON, d.y);
            let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
            if (s > 0.0) {
                let tint = u.sun.rgb / max(dot(u.sun.rgb, lum), 1e-5);
                rgb += tint * (max(dot(clear_sky(d), lum), 0.0) * min(u.shaft_march.x * s * w, RAY_MAX));
            } else {
                rgb *= max(1.0 - u.shaft_march.y * -s * w, 0.0);
            }
        }
    }
    textureStore(map_out, id.xy, vec4<f32>(rgb, c.a));
}
