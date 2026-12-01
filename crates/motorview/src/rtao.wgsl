// REMASTER ray-traced ambient occlusion (#742, re-notes/09-remaster.md 9.53.6) [design choice]: the SSAO's first pass
// (ssao.wgsl `fs_gtao`) with short rays against the traced scene in the place of the depth buffer's horizons. Appended to
// the traced scene module (shaders.rs `rtao`: `scene_rt` + this file, AO_DEPTH_TEX replaced per depth kind), so
// `rt_trace` and its colour-key test (`rt_solid`, which reads groups 0 and 1 of the scene) are at hand; rt.wgsl's group 3
// is the traced scene, this pass's own bindings are in group 2 (numbers free in shader.wgsl's group 2: 0-6).
// Output as `fs_gtao`'s, (visibility, linear depth) at half size: the SSAO's blur, strength, distance fade and multiply
// follow unchanged (render.rs `ssao_passes`).
// Keep the pixel's position and normal in step with `fs_gtao` (the smaller depth difference on each axis).

struct AoU {
    // as ssao.wgsl's `U` (the same buffer): proj[0][0], proj[1][1], near, far
    p: vec4<f32>,
    // radius (m), fade start (m), fade end (m), strength
    q: vec4<f32>,
    // full-size width, height; z: 1 when the scene is in linear light
    s: vec4<f32>,
    // the lens shift (in `to_eye` here)
    o: vec4<f32>,
    // clip -> the world relative to the eye (the inverse of proj x view without the eye's translation: small numbers)
    to_eye: mat4x4<f32>,
    // xyz: the eye in the world
    eye: vec4<f32>,
}
@group(2) @binding(20) var<uniform> ao_u: AoU;
@group(2) @binding(21) var ao_depth: AO_DEPTH_TEX;

// rays per half-size pixel, cosine-weighted round the depth's normal (the blur averages a 9 x 9 neighbourhood of them)
const RTAO_RAYS: u32 = 4u;
// where a ray starts off the surface: m, plus m per m of distance (the depth's precision, the normal from it)
const RTAO_BIAS: f32 = 0.02;
const RTAO_BIAS_DIST: f32 = 0.001;
// the rays' flags: 16 = RT_FLAG_CULL_BACK, a one-sided wall that the raster pass does not draw from behind does not
// shade the ground in front of it (NeoCity, Olympos; as the probes' bake, 9.36); 0 = it does
const RTAO_CULL: u32 = 16u;
// the share of the radius over which a hit's occlusion falls off to none at the radius (GTAO's 0.615, `fs_gtao`)
const RTAO_FALLOFF: f32 = 0.615;

@vertex
fn vs_rtao(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn ao_clamp(px: vec2<i32>) -> vec2<i32> {
    return clamp(px, vec2<i32>(0), vec2<i32>(ao_u.s.xy) - 1);
}

// a full-size pixel's place relative to the eye (xyz, m) and its linear depth (w)
fn ao_pos(px: vec2<i32>) -> vec4<f32> {
    let q = ao_clamp(px);
    let d = textureLoad(ao_depth, q, 0);
    let ndc = (vec2<f32>(q) + 0.5) / ao_u.s.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let r = ao_u.to_eye * vec4<f32>(ndc, d, 1.0);
    let z = ao_u.p.z * ao_u.p.w / (ao_u.p.w - d * (ao_u.p.w - ao_u.p.z));
    return vec4<f32>(r.xyz / r.w, z);
}

fn ao_ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_rtao(@builtin(position) frag: vec4<f32>) -> @location(0) vec2<f32> {
    let px = vec2<i32>(frag.xy) * 2;
    let d = textureLoad(ao_depth, ao_clamp(px), 0);
    if (d >= 1.0) {
        return vec2<f32>(1.0, ao_u.p.w);
    }
    let pc = ao_pos(px);
    // past the distance fade there is nothing to trace
    if (pc.w >= ao_u.q.z) {
        return vec2<f32>(1.0, pc.w);
    }
    // the normal from the smaller depth difference on each axis, turned to the eye
    let pl = ao_pos(px + vec2<i32>(-1, 0));
    let pr = ao_pos(px + vec2<i32>(1, 0));
    let pu = ao_pos(px + vec2<i32>(0, -1));
    let pd = ao_pos(px + vec2<i32>(0, 1));
    let dx = select(pc.xyz - pl.xyz, pr.xyz - pc.xyz, abs(pr.w - pc.w) < abs(pl.w - pc.w));
    let dy = select(pc.xyz - pu.xyz, pd.xyz - pc.xyz, abs(pd.w - pc.w) < abs(pu.w - pc.w));
    let c = cross(dx, dy);
    var n = -pc.xyz * inverseSqrt(max(dot(pc.xyz, pc.xyz), 1e-12));
    if (dot(c, c) > 1e-20) {
        n = c * inverseSqrt(dot(c, c));
        if (dot(n, pc.xyz) > 0.0) {
            n = -n;
        }
    }
    let t = normalize(cross(n, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
    let b = cross(n, t);
    // the noise is the pixel's own, not the frame's (as `fs_gtao`): a shot is the same every time
    let noise = vec2<f32>(ao_ign(frag.xy), ao_ign(frag.xy + vec2<f32>(5.588238, 5.588238)));
    let radius = ao_u.q.x;
    let o = ao_u.eye.xyz + pc.xyz + n * (RTAO_BIAS + RTAO_BIAS_DIST * pc.w);
    var occ = 0.0;
    for (var k = 0u; k < RTAO_RAYS; k++) {
        // cosine-weighted: stratified in the square of the disc's radius, the angle on by the golden ratio
        let e = (f32(k) + noise.y) / f32(RTAO_RAYS);
        let phi = 6.2831853 * fract(noise.x + f32(k) * 0.61803399);
        let s = sqrt(e);
        let dir = normalize(t * (s * cos(phi)) + b * (s * sin(phi)) + n * sqrt(max(1.0 - e, 0.0)));
        let h = rt_trace(o, dir, 0.0, radius, RT_ALL, RTAO_CULL, vec2<f32>(0.0));
        if (h.hit) {
            occ += clamp((radius - h.t) / (RTAO_FALLOFF * radius), 0.0, 1.0);
        }
    }
    let vis = 1.0 - occ / f32(RTAO_RAYS);
    let fade = 1.0 - smoothstep(ao_u.q.y, ao_u.q.z, pc.w);
    return vec2<f32>(mix(1.0, vis, fade), pc.w);
}
