// REMASTER ray tracing (#625, re-notes/09-remaster.md 9.53): ray queries against the scene rt.rs builds. This file
// takes rt_stub.wgsl's place in the scene shader of the pipelines that trace (shaders.rs `scene_rt`, which also puts
// `enable wgpu_ray_query;` first), on a device with ray queries only. Structs, constants and signatures are the
// stub's (tests/rt_wgsl.rs holds them equal).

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

// One `scene::Vertex` of the pool (56 bytes: pos, uv, colour, layer, normal, env), as scalars so the array's stride is
// the vertex buffer's.
struct RtVert {
    px: f32,
    py: f32,
    pz: f32,
    u: f32,
    v: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    layer: f32,
    nx: f32,
    ny: f32,
    nz: f32,
    env: f32,
}

// Group 3 of the RT mesh pipelines (rt.rs `Rt::layout`): the scene, the vertex pool, and per instance
// (first vertex, kind, id, vertices), indexed by the instance's custom data; the light split pool (#625 phase 3), one
// 16-byte row per pool vertex (`SPLIT_ATTRS`: sun shares Unorm8x4, lamp shares Unorm8x4, normal + lit Snorm8x4, lift),
// zero where a mesh has no split stream.
@group(3) @binding(15) var rt_tlas: acceleration_structure;
@group(3) @binding(16) var<storage, read> rt_verts: array<RtVert>;
@group(3) @binding(17) var<storage, read> rt_inst: array<vec4<u32>>;
@group(3) @binding(18) var<storage, read> rt_split: array<vec4<u32>>;

// DEBUG (`--wgsl RT_FORCE_OPAQUE=1`): every triangle solid, no colour-key test (what the test costs)
const RT_FORCE_OPAQUE: u32 = 0u;
// DEBUG rt-match: how far the traced distance may be from the drawn one and still agree (m, plus a share of the distance)
const RT_MATCH_ABS: f32 = 0.03;
const RT_MATCH_REL: f32 = 0.002;
// DEBUG rt-match: the ray culls back faces, as the raster pass does (RT_FLAG_CULL_BACK; checked on track 2: a mesh's
// front faces are the ray query's front faces too, with 32 = RT_FLAG_CULL_FRONT the one-sided ground is all misses)
const RT_MATCH_CULL: u32 = 16u;
// DEBUG rt-dist: the distance that is black (m; log scale, white at the eye)
const RT_DIST_FAR: f32 = 2000.0;

fn rt_available() -> bool {
    return true;
}

fn rt_pos(v: RtVert) -> vec3<f32> {
    return vec3<f32>(v.px, v.py, v.pz);
}

// A triangle's texture density, uv units per metre: the square root of its uv area over its object-space area.
// APPROX: an instance's own scale is left out, the traced instances are rigid.
fn tri_uv_per_m(a: RtVert, b: RtVert, c: RtVert) -> f32 {
    let uv_area = abs(cross(vec3<f32>(b.u - a.u, b.v - a.v, 0.0), vec3<f32>(c.u - a.u, c.v - a.v, 0.0)).z);
    let area = length(cross(rt_pos(b) - rt_pos(a), rt_pos(c) - rt_pos(a)));
    return sqrt(uv_area / max(area, 1e-12));
}

// Is the candidate triangle solid where the ray along unit `dir` crosses it: untextured, or its texel's alpha (the
// colour key, scene.rs `resample`) is at least 0.5 there, as the raster pass's cut-out. The alpha is read at the level
// of the ray's cone there (`cone` as `rt_trace`'s, #740: at level 0 far keyed foliage in a reflection was a random keep
// or drop per pixel, speckle); a zero cone reads level 0. APPROX: the layer's own texel, clamped as the layer is; a
// texture pack's replacement (shader.wgsl `remaster`) may cut a slightly different edge.
fn rt_solid(c: RayIntersection, dir: vec3<f32>, cone: vec2<f32>) -> bool {
    let first = rt_inst[c.instance_custom_data].x + c.primitive_index * 3u;
    let layer = rt_verts[first].layer;
    if (layer < 0.0) {
        return true;
    }
    let va = rt_verts[first];
    let vb = rt_verts[first + 1u];
    let vc = rt_verts[first + 2u];
    let w = vec3<f32>(1.0 - c.barycentrics.x - c.barycentrics.y, c.barycentrics);
    let uv = w.x * vec2<f32>(va.u, va.v) + w.y * vec2<f32>(vb.u, vb.v) + w.z * vec2<f32>(vc.u, vc.v);
    var lod = 0.0;
    if (cone.x + cone.y > 0.0) {
        // (the cone's width at the candidate onto the face it meets at an angle, as shader.wgsl `rt_hit_colour`; the
        // ray in object space, where the face is: the instances are rigid)
        let n = cross(rt_pos(vb) - rt_pos(va), rt_pos(vc) - rt_pos(va));
        let d = c.world_to_object * vec4<f32>(dir, 0.0);
        let cosine = abs(dot(n, d)) * inverseSqrt(max(dot(n, n) * dot(d, d), 1e-20));
        let foot = (cone.x + cone.y * c.t) / max(cosine, 0.2) * tri_uv_per_m(va, vb, vc);
        lod = log2(max(foot * f32(textureDimensions(tex).x), 1.0));
    }
    let l = i32(layer + 0.5);
    let wrap = textureSampleLevel(tex, samp_hq, uv, l, lod).a;
    let clamped = textureSampleLevel(tex, samp_hq_clamp, uv, l, lod).a;
    return select(wrap, clamped, layer_clamps(layer)) >= 0.5;
}

// The nearest hit of the ray `origin + t * dir` (t in tmin .. tmax, `dir` a unit vector) among the instances whose
// kind is in `mask` (RT_WORLD ..), with the ray `flags` (RT_FLAG_*). Colour-keyed texels let the ray through, tested
// at the level of the ray's `cone` (x its width at the origin in m, y its spread in rad; zero: level 0).
fn rt_trace(origin: vec3<f32>, dir: vec3<f32>, tmin: f32, tmax: f32, mask: u32, flags: u32, cone: vec2<f32>) -> RtHit {
    var rq: ray_query;
    rayQueryInitialize(&rq, rt_tlas, RayDesc(flags | select(0u, RT_FLAG_OPAQUE, RT_FORCE_OPAQUE != 0u), mask, tmin, tmax, origin, dir));
    while (rayQueryProceed(&rq)) {
        let c = rayQueryGetCandidateIntersection(&rq);
        if (c.kind == RAY_QUERY_INTERSECTION_TRIANGLE && rt_solid(c, dir, cone)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let h = rayQueryGetCommittedIntersection(&rq);
    var o: RtHit;
    o.hit = h.kind != RAY_QUERY_INTERSECTION_NONE;
    o.t = select(tmax, h.t, o.hit);
    o.inst = h.instance_custom_data;
    o.prim = h.primitive_index;
    o.bary = h.barycentrics;
    o.front = h.front_face;
    o.to_object = h.world_to_object;
    return o;
}

// Is anything in `mask` on the ray `origin + t * dir` (t in 0 .. tmax) apart from the instance `skip` (its kind and id,
// as the instance table: a light's own car or scene object, #625 phase 5; kind 0 = none)? A shadow ray: the first solid
// hit ends it (colour key at the level of `cone`, as `rt_trace`); `flags` adds ray flags (RT_FLAG_CULL_BACK: the fog's
// beams, #743).
fn rt_blocked(origin: vec3<f32>, dir: vec3<f32>, tmax: f32, mask: u32, cone: vec2<f32>, skip: vec2<u32>, flags: u32) -> bool {
    var rq: ray_query;
    rayQueryInitialize(&rq, rt_tlas, RayDesc(RT_FLAG_FIRST_HIT | flags, mask, 0.0, tmax, origin, dir));
    while (rayQueryProceed(&rq)) {
        let c = rayQueryGetCandidateIntersection(&rq);
        let row = rt_inst[c.instance_custom_data];
        if (c.kind == RAY_QUERY_INTERSECTION_TRIANGLE && !(row.y == skip.x && row.z == skip.y) && rt_solid(c, dir, cone)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    return rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
}

// The surface at the hit `h` of a ray along `dir`.
fn rt_surface(h: RtHit, dir: vec3<f32>) -> RtSurf {
    let row = rt_inst[h.inst];
    let first = row.x + h.prim * 3u;
    let a = rt_verts[first];
    let b = rt_verts[first + 1u];
    let c = rt_verts[first + 2u];
    let w = vec3<f32>(1.0 - h.bary.x - h.bary.y, h.bary);
    var s: RtSurf;
    s.uv = w.x * vec2<f32>(a.u, a.v) + w.y * vec2<f32>(b.u, b.v) + w.z * vec2<f32>(c.u, c.v);
    s.uv_per_m = tri_uv_per_m(a, b, c);
    s.dp1 = rt_pos(b) - rt_pos(a);
    s.dp2 = rt_pos(c) - rt_pos(a);
    s.duv1 = vec2<f32>(b.u - a.u, b.v - a.v);
    s.duv2 = vec2<f32>(c.u - a.u, c.v - a.v);
    s.color = w.x * vec4<f32>(a.r, a.g, a.b, a.a) + w.y * vec4<f32>(b.r, b.g, b.b, b.a) + w.z * vec4<f32>(c.r, c.g, c.b, c.a);
    s.layer = a.layer;
    s.env = a.env;
    var n = w.x * vec3<f32>(a.nx, a.ny, a.nz) + w.y * vec3<f32>(b.nx, b.ny, b.nz) + w.z * vec3<f32>(c.nx, c.ny, c.nz);
    if (dot(n, n) < 1e-8) {
        n = cross(rt_pos(b) - rt_pos(a), rt_pos(c) - rt_pos(a));
    }
    // a normal goes through the inverse transpose of the model matrix: n x (world -> object)
    let nw = n * mat3x3<f32>(h.to_object[0], h.to_object[1], h.to_object[2]);
    let unit = nw * inverseSqrt(max(dot(nw, nw), 1e-20));
    s.normal = select(unit, -unit, dot(unit, dir) > 0.0);
    s.kind = row.y;
    s.id = row.z;
    if (s.kind == RT_WORLD || s.kind == RT_FILL) {
        let sa = rt_split[first];
        let sb = rt_split[first + 1u];
        let sc = rt_split[first + 2u];
        s.split_sun = w.x * unpack4x8unorm(sa.x) + w.y * unpack4x8unorm(sb.x) + w.z * unpack4x8unorm(sc.x);
        s.split_lamp = w.x * unpack4x8unorm(sa.y) + w.y * unpack4x8unorm(sb.y) + w.z * unpack4x8unorm(sc.y);
        s.lit = unpack4x8snorm(sa.z).w;
    }
    return s;
}

// DEBUG a colour per instance: the kind picks the family (world grey-blue, fill green, cars warm, objects violet),
// the id the shade within it
fn rt_inst_colour(kind: u32, id: u32) -> vec3<f32> {
    let k = fract(f32(id) * 0.61803399);
    if (kind == RT_WORLD) {
        return vec3<f32>(0.45, 0.55, 0.7);
    }
    if (kind == RT_FILL) {
        return vec3<f32>(0.3, 0.75, 0.4);
    }
    if (kind == RT_CAR) {
        return mix(vec3<f32>(1.0, 0.25, 0.1), vec3<f32>(1.0, 0.9, 0.2), k);
    }
    return mix(vec3<f32>(0.55, 0.25, 0.9), vec3<f32>(0.95, 0.4, 0.8), k);
}

// DEBUG (motorview `--debug-view rt-match | rt-dist | rt-inst`, render.rs `DebugShade`; `mode` 0 / 1 / 2): the traced
// scene along the eye's ray through this pixel, in the place of the pixel's colour.
//  rt-match: green where the ray hits at the drawn distance; red where something traced lies in front of the drawn
//            surface; yellow where the drawn surface is not in the traced scene (the ray goes on); blue where the ray
//            hits nothing
//  rt-dist:  the hit distance, white at the eye to black at RT_DIST_FAR
//  rt-inst:  a colour per instance (`rt_inst_colour`)
// each but the mismatches shaded by the hit normal against the ray.
fn rt_debug(i: VsOut, mode: u32) -> vec3<f32> {
    let eye = g.cam_pos.xyz;
    let to = i.wpos - eye;
    let dist = max(length(to), 1e-4);
    let dir = to / dist;
    let h = rt_trace(eye, dir, 0.01, 1.0e5, RT_ALL, select(RT_FLAG_NONE, RT_MATCH_CULL, mode == 0u), vec2<f32>(0.0));
    if (!h.hit) {
        return vec3<f32>(0.0, 0.1, 1.0);
    }
    let s = rt_surface(h, dir);
    let facing = 0.35 + 0.65 * abs(dot(s.normal, dir));
    if (mode == 0u) {
        let err = h.t - dist;
        if (abs(err) <= RT_MATCH_ABS + RT_MATCH_REL * dist) {
            return vec3<f32>(0.1, 0.8, 0.2) * facing;
        }
        return select(vec3<f32>(1.0, 0.85, 0.0), vec3<f32>(1.0, 0.05, 0.05), err < 0.0);
    }
    if (mode == 1u) {
        return vec3<f32>(1.0 - clamp(log2(1.0 + h.t) / log2(1.0 + RT_DIST_FAR), 0.0, 1.0)) * facing;
    }
    return rt_inst_colour(s.kind, s.id) * facing;
}
