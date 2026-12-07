// REMASTER ray tracing (#625, re-notes/09-remaster.md 9.53): the stand-in for rt.wgsl. Every module built from
// shader.wgsl ends with one of the two (shaders.rs `scene` / `scene_rt`): this one on a device without ray queries
// and in every pipeline that does not trace, so the callers in shader.wgsl compile either way. Same structs,
// constants and signatures as rt.wgsl (tests/rt_wgsl.rs holds the shared block and the signatures equal); nothing is
// traced here.

// --- shared: rt.wgsl and rt_stub.wgsl carry this block word for word
// What a ray may hit (rt.rs `WORLD` ..): the instance masks, which are also an instance's kind.
const RT_WORLD: u32 = 1u;
const RT_FILL: u32 = 2u;
const RT_CAR: u32 = 4u;
const RT_PROP: u32 = 8u;
const RT_ALL: u32 = 255u;
// Ray flags (the values of WGSL's RAY_FLAG_*, which exist only with ray queries on): every triangle solid (no
// colour-key test); the first hit will do (shadow rays); cull the back or the front faces.
const RT_FLAG_NONE: u32 = 0u;
const RT_FLAG_OPAQUE: u32 = 1u;
const RT_FLAG_FIRST_HIT: u32 = 4u;
const RT_FLAG_CULL_BACK: u32 = 16u;
const RT_FLAG_CULL_FRONT: u32 = 32u;
// A ray's nearest hit: `t` along the ray, `inst` the row of the instance table, `prim` the triangle in its mesh,
// `bary` the weights of its second and third corner, `to_object` the hit instance's world -> object matrix.
struct RtHit {
    hit: bool,
    t: f32,
    inst: u32,
    prim: u32,
    bary: vec2<f32>,
    front: bool,
    to_object: mat4x3<f32>,
}
// The surface at a hit: the `scene::Vertex` attributes at the hit point (layer and env of the triangle), the unit
// world normal turned to the ray's side (the face's own where the mesh has none), the instance's kind (RT_WORLD ..)
// and id (rt.rs `Inst::id`), the triangle's texture density, uv units per metre (the texel level of a ray cone), and
// for the world and the fill the light split stream at the hit (#625 phase 3, render.rs `SPLIT_ATTRS`: `split_sun` /
// `split_lamp` the shares, `split_sun.a` 1 = it has them, `lit` 1 = a texture painted lit; all 0 elsewhere). `dp1` / `dp2`
// the triangle's edges from its first corner (object space, m) and `duv1` / `duv2` their uv steps, for the glass at a
// hit (shader.wgsl `rt_glass`: its pane's derivatives).
struct RtSurf {
    uv: vec2<f32>,
    uv_per_m: f32,
    color: vec4<f32>,
    layer: f32,
    env: f32,
    normal: vec3<f32>,
    kind: u32,
    id: u32,
    split_sun: vec4<f32>,
    split_lamp: vec4<f32>,
    lit: f32,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
}
// --- end shared

// DEBUG: what the rt-* debug views show where nothing is traced
const RT_NONE: vec3<f32> = vec3<f32>(0.35, 0.0, 0.35);

fn rt_available() -> bool {
    return false;
}

fn rt_trace(origin: vec3<f32>, dir: vec3<f32>, tmin: f32, tmax: f32, mask: u32, flags: u32, cone: vec2<f32>) -> RtHit {
    var o: RtHit;
    o.hit = false;
    o.t = tmax;
    return o;
}

fn rt_blocked(origin: vec3<f32>, dir: vec3<f32>, tmax: f32, mask: u32, cone: vec2<f32>, skip: vec2<u32>, flags: u32) -> bool {
    return false;
}

fn rt_surface(h: RtHit, dir: vec3<f32>) -> RtSurf {
    var s: RtSurf;
    s.uv_per_m = 0.0;
    s.layer = -1.0;
    s.normal = -dir;
    return s;
}

fn rt_debug(i: VsOut, mode: u32) -> vec3<f32> {
    return RT_NONE;
}

fn rt_sun_mask_debug(px: vec2<f32>, rel: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    return RT_NONE;
}

fn rt_sun_mask(px: vec2<f32>, rel: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, n: vec3<f32>) -> f32 {
    return -1.0;
}

fn rt_sun_vis_debug(px: vec2<f32>, rel: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    return RT_NONE;
}

fn rt_glare_read(px: vec2<f32>, rel: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, n: vec3<f32>) -> GlareRead {
    return GlareRead(vec3<f32>(0.0), vec3<f32>(0.0), true);
}

fn rt_emissive_read(px: vec2<f32>, rel: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, n: vec3<f32>) -> GlareRead {
    return GlareRead(vec3<f32>(0.0), vec3<f32>(0.0), true);
}
