// REMASTER Dynamic sky (#439, atmosphere.rs) [design choice]: a physically based clear sky after Hillaire 2020 ("A Scalable
// and Production Ready Sky and Atmosphere Rendering Technique"): a transmittance LUT, a multiple-scattering LUT, and the sky
// raymarched into an equirectangular capture in the HDRI's layout (`dome_radiance` in shader.wgsl: u = atan2(x, -z) / 2pi
// + 0.5, v = polar angle / pi), so the dome, reflections, sky ambient and fog colour read it like an HDRI. Rebuilt only when
// the recipe or the track changes (the sun is the track's and stays put). Units: km; the planet's centre is under the
// camera, y up. No sun disc in the capture: `fs_sky_dynamic` draws it.

struct A {
    // rgb Rayleigh scattering per km, w 1 / scale height
    rayleigh: vec4<f32>,
    // x Mie scattering per km, y 1 / scale height, z phase g, w ozone scale
    mie: vec4<f32>,
    // rgb Mie absorption per km
    mie_absorb: vec4<f32>,
    // rgb ground albedo, w sun illuminance
    albedo: vec4<f32>,
    // rgb grade, w camera altitude (km)
    tint: vec4<f32>,
    // xyz towards the sun (the renderer's world space)
    sun_dir: vec4<f32>,
    // capture width, height
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> a: A;
@group(0) @binding(1) var trans_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var trans_lut: texture_2d<f32>;
@group(0) @binding(3) var lut_samp: sampler;
@group(0) @binding(4) var ms_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var ms_lut: texture_2d<f32>;
@group(0) @binding(6) var cap_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<storage, read_write> sun_out: vec4<f32>;
@group(0) @binding(8) var mip_src: texture_2d<f32>;
@group(0) @binding(9) var mip_dst: texture_storage_2d<rgba16float, write>;

const PI: f32 = 3.1415927;
// planet and atmosphere top radius (km), Hillaire's Earth
const R_GROUND: f32 = 6360.0;
const R_TOP: f32 = 6460.0;
// standard ozone absorption per km and its tent profile (centre, half width, km)
const OZONE: vec3<f32> = vec3<f32>(0.000650, 0.001881, 0.000085);
const OZONE_CENTRE: f32 = 25.0;
const OZONE_HALF: f32 = 15.0;
const TRANS_STEPS: f32 = 40.0;
const MS_STEPS: f32 = 20.0;
// directions per multiple-scattering texel: MS_DIRS x MS_DIRS
const MS_DIRS: u32 = 8u;
const SKY_STEPS: f32 = 40.0;
// the sun's shadow test runs against a ground this much lower (km), so a point on the ground does not shadow itself
// (Hillaire's PLANET_RADIUS_OFFSET)
const SHADOW_OFFSET: f32 = 0.01;

struct Medium {
    scattering: vec3<f32>,
    // Rayleigh and Mie scattering apart, for their phase functions
    rayleigh: vec3<f32>,
    mie: vec3<f32>,
    extinction: vec3<f32>,
};

fn medium(h: f32) -> Medium {
    let dr = exp(-max(h, 0.0) * a.rayleigh.w);
    let dm = exp(-max(h, 0.0) * a.mie.y);
    let doz = max(0.0, 1.0 - abs(h - OZONE_CENTRE) / OZONE_HALF);
    var m: Medium;
    m.rayleigh = a.rayleigh.rgb * dr;
    m.mie = vec3<f32>(a.mie.x * dm);
    m.scattering = m.rayleigh + m.mie;
    m.extinction = m.scattering + a.mie_absorb.rgb * dm + OZONE * a.mie.w * doz;
    return m;
}

// Distance along `d` from `o` to the sphere of radius `r` round the origin: the nearest hit ahead, or -1. In f32 the
// textbook roots lose the 0.1 km between the camera and a 6360 km ground (stray rays went through the planet), so c is
// (|o| - r)(|o| + r) and the small root comes from the product of the roots (Numerical Recipes 5.6).
fn ray_sphere(o: vec3<f32>, d: vec3<f32>, r: f32) -> f32 {
    let b = dot(o, d);
    let len = length(o);
    let c = (len - r) * (len + r);
    let disc = b * b - c;
    if (disc < 0.0) {
        return -1.0;
    }
    let q = -b - select(-1.0, 1.0, b >= 0.0) * sqrt(disc);
    var t0 = q;
    var t1 = select(c / q, t0, q == 0.0);
    if (t0 > t1) {
        let t = t0;
        t0 = t1;
        t1 = t;
    }
    if (t0 >= 0.0) {
        return t0;
    }
    if (t1 >= 0.0) {
        return t1;
    }
    return -1.0;
}

// Transmittance LUT parametrisation (Bruneton 2017 / Hillaire 2020).
fn trans_uv(r: f32, mu: f32) -> vec2<f32> {
    let hh = sqrt(R_TOP * R_TOP - R_GROUND * R_GROUND);
    let rho = sqrt(max(0.0, r * r - R_GROUND * R_GROUND));
    let disc = r * r * (mu * mu - 1.0) + R_TOP * R_TOP;
    let d = max(0.0, -r * mu + sqrt(max(disc, 0.0)));
    let d_min = R_TOP - r;
    let d_max = rho + hh;
    return vec2<f32>((d - d_min) / max(d_max - d_min, 1e-6), rho / hh);
}

fn transmittance(p: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let r = length(p);
    let mu = dot(p / r, dir);
    return textureSampleLevel(trans_lut, lut_samp, trans_uv(r, mu), 0.0).rgb;
}

// 1 where the sun is above the planet's horizon seen from `p`
fn sun_lit_dir(p: vec3<f32>, sun: vec3<f32>) -> f32 {
    return select(1.0, 0.0, ray_sphere(p, sun, R_GROUND - SHADOW_OFFSET) >= 0.0);
}

fn sun_lit(p: vec3<f32>) -> f32 {
    return sun_lit_dir(p, a.sun_dir.xyz);
}

fn multi_scattering(p: vec3<f32>) -> vec3<f32> {
    let r = length(p);
    let uv = vec2<f32>(dot(p / r, a.sun_dir.xyz) * 0.5 + 0.5, clamp((r - R_GROUND) / (R_TOP - R_GROUND), 0.0, 1.0));
    return textureSampleLevel(ms_lut, lut_samp, uv, 0.0).rgb;
}

@compute @workgroup_size(8, 8)
fn cs_transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(trans_out);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(dim);
    let hh = sqrt(R_TOP * R_TOP - R_GROUND * R_GROUND);
    let rho = hh * uv.y;
    let r = sqrt(rho * rho + R_GROUND * R_GROUND);
    let d_min = R_TOP - r;
    let d_max = rho + hh;
    let d = d_min + uv.x * (d_max - d_min);
    var mu = 1.0;
    if (d > 0.0) {
        mu = clamp((hh * hh - rho * rho - d * d) / (2.0 * r * d), -1.0, 1.0);
    }
    let o = vec3<f32>(0.0, r, 0.0);
    let dir = vec3<f32>(sqrt(max(0.0, 1.0 - mu * mu)), mu, 0.0);
    let t_max = max(ray_sphere(o, dir, R_TOP), 0.0);
    var depth = vec3<f32>(0.0);
    let dt = t_max / TRANS_STEPS;
    for (var i = 0.0; i < TRANS_STEPS; i += 1.0) {
        let q = o + dir * ((i + 0.5) * dt);
        depth += medium(length(q) - R_GROUND).extinction * dt;
    }
    textureStore(trans_out, id.xy, vec4<f32>(exp(-depth), 1.0));
}

// Hillaire 2020 section 5.5: the light scattered twice and more at a point, for an isotropic phase, from the
// second-order light over the sphere of directions and its transfer factor f_ms (L = L2 / (1 - f_ms)). Sun illuminance 1.
@compute @workgroup_size(8, 8)
fn cs_multiscatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(ms_out);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(dim);
    let mu_s = uv.x * 2.0 - 1.0;
    let sun = vec3<f32>(sqrt(max(0.0, 1.0 - mu_s * mu_s)), mu_s, 0.0);
    let o = vec3<f32>(0.0, R_GROUND + uv.y * (R_TOP - R_GROUND) + 0.001, 0.0);
    var l2 = vec3<f32>(0.0);
    var fms = vec3<f32>(0.0);
    let phase = 1.0 / (4.0 * PI);
    for (var i = 0u; i < MS_DIRS; i++) {
        for (var j = 0u; j < MS_DIRS; j++) {
            let theta = 2.0 * PI * (f32(i) + 0.5) / f32(MS_DIRS);
            let phi = acos(1.0 - 2.0 * (f32(j) + 0.5) / f32(MS_DIRS));
            let dir = vec3<f32>(cos(theta) * sin(phi), cos(phi), sin(theta) * sin(phi));
            let t_ground = ray_sphere(o, dir, R_GROUND);
            let t_top = ray_sphere(o, dir, R_TOP);
            let t_max = select(max(t_top, 0.0), t_ground, t_ground > 0.0);
            let dt = t_max / MS_STEPS;
            var through = vec3<f32>(1.0);
            var l = vec3<f32>(0.0);
            var f = vec3<f32>(0.0);
            for (var k = 0.0; k < MS_STEPS; k += 1.0) {
                let q = o + dir * ((k + 0.5) * dt);
                let m = medium(length(q) - R_GROUND);
                let ext = max(m.extinction, vec3<f32>(1e-9));
                let step_t = exp(-ext * dt);
                let lit = sun_lit_dir(q, sun);
                let s = m.scattering * phase * transmittance(q, sun) * lit;
                l += through * (s - s * step_t) / ext;
                f += through * (m.scattering - m.scattering * step_t) / ext;
                through *= step_t;
            }
            if (t_ground > 0.0) {
                let q = o + dir * t_ground;
                let n = normalize(q);
                l += through * transmittance(q, sun) * sun_lit_dir(q, sun) * max(dot(n, sun), 0.0) * a.albedo.rgb / PI;
            }
            l2 += l;
            fms += f;
        }
    }
    let n = f32(MS_DIRS * MS_DIRS);
    // the mean over the sphere times the isotropic phase's 4 pi / (4 pi)
    l2 /= n;
    fms /= n;
    textureStore(ms_out, id.xy, vec4<f32>(l2 / max(vec3<f32>(1.0) - fms, vec3<f32>(1e-3)), 1.0));
}

fn phase_rayleigh(c: f32) -> f32 {
    return 3.0 / (16.0 * PI) * (1.0 + c * c);
}

// Cornette-Shanks (Hillaire 2020's Mie phase)
fn phase_mie(c: f32, g: f32) -> f32 {
    let k = 3.0 / (8.0 * PI) * (1.0 - g * g) / (2.0 + g * g);
    return k * (1.0 + c * c) / pow(max(1.0 + g * g - 2.0 * g * c, 1e-4), 1.5);
}

// The sky towards `dir` from the camera, sun illuminance 1, without the disc. A ray that meets the ground ends on a
// Lambert ground lit by the transmitted sun (design choice: the HDRI's lower half is ground too, and the sky ambient
// reads it).
fn sky(dir: vec3<f32>) -> vec3<f32> {
    let o = vec3<f32>(0.0, R_GROUND + a.tint.w, 0.0);
    let t_ground = ray_sphere(o, dir, R_GROUND);
    let t_top = ray_sphere(o, dir, R_TOP);
    let hit = t_ground > 0.0;
    let t_max = select(max(t_top, 0.0), t_ground, hit);
    let c = dot(dir, a.sun_dir.xyz);
    let pr = phase_rayleigh(c);
    let pm = phase_mie(c, a.mie.z);
    var through = vec3<f32>(1.0);
    var l = vec3<f32>(0.0);
    var t0 = 0.0;
    for (var i = 0.0; i < SKY_STEPS; i += 1.0) {
        // denser near the camera, where the air is
        let f = (i + 1.0) / SKY_STEPS;
        let t1 = t_max * f * f;
        let dt = t1 - t0;
        let q = o + dir * (t0 + 0.5 * dt);
        t0 = t1;
        let m = medium(length(q) - R_GROUND);
        let ext = max(m.extinction, vec3<f32>(1e-9));
        let step_t = exp(-ext * dt);
        let sun_t = transmittance(q, a.sun_dir.xyz) * sun_lit(q);
        let s = (m.rayleigh * pr + m.mie * pm) * sun_t + multi_scattering(q) * m.scattering;
        l += through * (s - s * step_t) / ext;
        through *= step_t;
    }
    if (hit) {
        let q = o + dir * t_ground;
        let n = normalize(q);
        l += through * transmittance(q, a.sun_dir.xyz) * sun_lit(q) * max(dot(n, a.sun_dir.xyz), 0.0) * a.albedo.rgb / PI;
    }
    return l;
}

@compute @workgroup_size(8, 8)
fn cs_capture(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(cap_out);
    if (id.x == 0u && id.y == 0u) {
        // the sun's light at the camera (the disc's colour): x sun illuminance x grade
        let o = vec3<f32>(0.0, R_GROUND + a.tint.w, 0.0);
        sun_out = vec4<f32>(transmittance(o, a.sun_dir.xyz) * sun_lit(o) * a.albedo.w * a.tint.rgb, 1.0);
    }
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(dim);
    let az = (uv.x - 0.5) * 2.0 * PI;
    let polar = uv.y * PI;
    let dir = vec3<f32>(sin(polar) * sin(az), cos(polar), -sin(polar) * cos(az));
    textureStore(cap_out, id.xy, vec4<f32>(sky(dir) * a.albedo.w * a.tint.rgb, 1.0));
}

// One mip level of the capture from the one above: a 2x2 box (sky.rs `downsample` on the CPU for the HDRI).
@compute @workgroup_size(8, 8)
fn cs_downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = textureDimensions(mip_dst);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let src = vec2<i32>(textureDimensions(mip_src)) - vec2<i32>(1);
    let p = vec2<i32>(id.xy) * 2;
    var s = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let q = min(p + vec2<i32>(k & 1, k >> 1u), src);
        s += textureLoad(mip_src, q, 0) * 0.25;
    }
    textureStore(mip_dst, id.xy, s);
}
