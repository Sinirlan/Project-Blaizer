// REMASTER glass glare pass (#801, re-notes/09-remaster.md 9.53.12) [design choice, not in the original]: the sun the glass
// throws and the headlights it bounces (shader.wgsl `rt_glare`, `rt_bounce`), traced here once per texel at a fraction of
// the render size instead of in every main-pass fragment: their code in the main fragment shader cost ~0.9 ms at 1440p
// even where every mirror was rejected early (#798 phase 3, the #773 pattern). Appended to the traced scene module
// (shaders.rs `glare`: `scene_rt` + this file), so `g` (the main view's Globals: the mirrors, the bounces), `rt_trace` and the
// colour key are at hand; groups 0 and 1 are the Remaster mesh pass's, rt.wgsl's group 3 the frame's traced scene (with
// the dummies), this pass's own bindings are in group 2 (rt.rs `GL_U_BINDING` ..). After the sun mask's prepass
// (shader.wgsl `fs_sun_pre`: distance, receiver class, face normal), render.rs `Gpu::glare_pass`.
// Texel h takes the prepass texel at h x scale (`gl.s.w`), its point rebuilt from that pixel's ray, its face normal for
// the facing tests; the light is stored without the receiver's cosine, with its dominant direction, so the main pass puts
// its own (normal-mapped) normal's cosine back (rt.wgsl `rt_glare_read`, which also does the depth- and normal-aware
// upsample: the face normal rides along).
// (Phase 2) With a scale over 1 and `GLARE_REFINE`, `cs_glare_refine` then makes a full-size image (traced along edges,
// upsampled elsewhere) at the pixels with a lit texel round them, which the main pass reads there (`g.mirror_n.w` negative).
// Both run only over the screen rectangle the
// kept mirrors' light can reach (`gl.r`, render.rs `glare_rect`).
// APPROX: two patches from different directions on one texel share one direction; a lit stripe thinner than a texel on
// one plane (a ledge's top row) falls between the texels and stays dark (scale 1 has it).

struct GlU {
    // clip -> the world relative to the eye (as sunmask.wgsl `SmU::to_eye`)
    to_eye: mat4x4<f32>,
    // x, y the render size (the prepass's); z a pixel's width in m per m of distance; w the scale (render pixels per texel)
    s: vec4<f32>,
    // (phase 2) the screen rectangle the kept mirrors' light can reach, render pixels [x0, y0, x1, y1) (render.rs
    // `glare_rect`): `cs_glare` and `cs_glare_refine` run only over it, the main pass reads nothing outside it
    r: vec4<f32>,
    // (phase 2) xy the first texel `cs_glare` traces (its dispatch's origin; #809: a tile's corner); z the refinement's
    // luma ratio (`GLARE_REFINE_RATIO`); w 1 where `cs_glare` writes the tile flags (`gl_flags`), else 0
    o: vec4<f32>,
}
@group(2) @binding(30) var<uniform> gl: GlU;
// the sun mask's prepass image (x the distance from the eye, y the class, zw the face normal; 0 = sky)
@group(2) @binding(31) var gl_pre: texture_2d<f32>;
// rt.wgsl `rt_glare_tex`'s layout: `cs_glare` writes the image at the scale, `cs_glare_refine` the full-size one
@group(2) @binding(32) var gl_out: texture_storage_2d<rgba32uint, write>;
// (phase 2) `cs_glare_refine`: the image `cs_glare` wrote (a 1x1 dummy in `cs_glare`'s group)
@group(2) @binding(33) var gl_half: texture_2d<u32>;
// (#809) `cs_glare`'s tile flags: the image's mip rt.rs `GLARE_FLAG_MIP` (3), texel t's x non-zero where a texel of the 8x8
// tile t has light (`gl_has_light`); rt.wgsl `rt_glare_read` reads nothing more where its texels' tiles have none. A 1x1
// dummy in the refinement's group
@group(2) @binding(34) var gl_flags: texture_storage_2d<rgba32uint, write>;

// the unit direction from the eye through the centre of render pixel `p`
fn gl_dir(p: vec2<i32>) -> vec3<f32> {
    let ndc = (vec2<f32>(p) + 0.5) / gl.s.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let r = gl.to_eye * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(r.xyz / r.w);
}

// how far render pixel `p`'s ray meets the plane through `x` (relative to the eye) with normal `n` from `x` (relative), at
// most `cap` m: a step of the main pass's `dpdx` / `dpdy`
fn gl_plane_step(p: vec2<i32>, x: vec3<f32>, n: vec3<f32>, cap: f32) -> vec3<f32> {
    let d = gl_dir(p);
    let dn = dot(d, n);
    let t = dot(x, n) / select(dn, 1e-6, abs(dn) < 1e-6);
    let v = d * max(t, 0.0) - x;
    let l = length(v);
    return select(v, v * (cap / l), l > cap);
}

// the face normal in z's high half (2 x 8 bits, for the read's crease test; b's half float goes below it)
fn gl_normal_bits(n: vec3<f32>) -> u32 {
    return (pack4x8snorm(vec4<f32>(oct_encode(n), 0.0, 0.0)) & 0xffffu) << 16u;
}

// one texel of the image: the distance `d`, the light `u` (no receiver cosine), its direction `dir` (unit or 0), the face
// normal's bits `nb` (`gl_normal_bits`); no light where `dir` is 0
fn gl_pack(d: f32, u: vec3<f32>, dir: vec3<f32>, nb: u32) -> vec4<u32> {
    let dl = dot(dir, dir);
    if (dl > 1e-20 && any(u > vec3<f32>(0.0))) {
        return vec4<u32>(bitcast<u32>(d), pack2x16float(u.rg), (pack2x16float(vec2<f32>(u.b, 0.0)) & 0xffffu) | nb, pack2x16snorm(oct_encode(dir * inverseSqrt(dl))));
    }
    return vec4<u32>(bitcast<u32>(d), 0u, nb, 0u);
}

// (#800 phase 3) whether prepass texel `m` is a surface the glare lights: the world, the scene objects and the car parts
// (classes 0, 1, 2; not the sky)
fn gl_receives(m: vec4<f32>) -> bool {
    return m.x > 0.0 && m.y < 2.5;
}

// (#800 phase 3) the car slot of a car part's prepass texel `m` (shader.wgsl `fs_sun_pre`: 2 + (slot + 1) / 256), else
// `RT_NO_CAR`
fn gl_rx_car(m: vec4<f32>) -> u32 {
    let k = round((m.y - 2.0) * 256.0);
    return select(RT_NO_CAR, u32(max(k - 1.0, 0.0)), m.y > 1.5 && k > 0.5);
}

// the glare traced at render pixel `rp`, whose prepass texel is `m` (the world, the scene objects and (#800 phase 3) the
// car parts, their own windows' light left out; not the sky)
fn gl_trace(rp: vec2<i32>, m: vec4<f32>) -> vec4<u32> {
    let n = oct_decode(m.zw);
    let nb = gl_normal_bits(n);
    if (!gl_receives(m)) {
        return vec4<u32>(bitcast<u32>(m.x), 0u, nb, 0u);
    }
    let x = gl_dir(rp) * m.x;
    let p = g.cam_pos.xyz + x;
    // the ray cone as the main pass's `rt_cone` at the render pixel: x `length(fwidth(wpos))`, the next pixels' rays met
    // with the receiver's plane (grazing faces take long footprints, which blur a pane's mask); y the mirrored ray's
    // spread, a pixel's angle (APPROX: the main pass's takes the normal map's change too)
    let cap = 64.0 * m.x * gl.s.z;
    let fw = abs(gl_plane_step(rp + vec2<i32>(1, 0), x, n, cap)) + abs(gl_plane_step(rp + vec2<i32>(0, 1), x, n, cap));
    let cone = vec2<f32>(length(fw), gl.s.z);
    let px = vec2<f32>(rp) + 0.5;
    let a = rt_glare(p, n, n, cone, px, gl_rx_car(m));
    let b = rt_bounce(p, n, n, cone, px);
    return gl_pack(m.x, a.u + b.u, a.dir + b.dir, nb);
}

// (#809) whether texel `t` (`gl_pack`'s) has light: the bits rt.wgsl `rt_glare_read` takes it from (y, z's low half) are
// not all 0. [D] Where none of its 2x2 texels has, the read's light is exactly 0
fn gl_has_light(t: vec4<u32>) -> bool {
    return t.y != 0u || (t.z & 0xffffu) != 0u;
}

// (#809) any texel of this workgroup's tile with light
var<workgroup> gl_tile_lit: atomic<u32>;

// (#809) A workgroup is one 8x8 tile of the flags (the dispatch starts at a tile's corner, render.rs `glare_pass`): it
// writes the tile's flag (`gl_flags`) where the flags' mip has the tile (a part tile at the right or bottom edge has
// none; the read then reads its texels)
@compute @workgroup_size(8, 8)
fn cs_glare(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let osz = textureDimensions(gl_out);
    let h = id.xy + vec2<u32>(gl.o.xy);
    if (all(h < osz)) {
        let sc = u32(gl.s.w + 0.5);
        let rp = min(vec2<i32>(h * sc), vec2<i32>(gl.s.xy) - 1);
        let t = gl_trace(rp, textureLoad(gl_pre, rp, 0));
        textureStore(gl_out, vec2<i32>(h), t);
        if (gl_has_light(t)) {
            atomicOr(&gl_tile_lit, 1u);
        }
    }
    workgroupBarrier();
    let tile = h >> vec2<u32>(3u);
    if (li == 0u && gl.o.w > 0.5 && all(tile < textureDimensions(gl_flags))) {
        textureStore(gl_flags, vec2<i32>(tile), vec4<u32>(atomicLoad(&gl_tile_lit), 0u, 0u, 0u));
    }
}

// REMASTER glass glare pass, edge refinement (#801 phase 2, 09-remaster 9.53.12) [design choice]: after `cs_glare`, per render
// pixel of the rectangle `gl.r` with a lit texel among its 2x2 (rt.wgsl `GLARE_LIT_MIN`; the rest is left alone, the main
// pass makes the same test and reads the texels there), the full-size texel the main pass then reads. A pixel `cs_glare`
// traced itself (its texel's own pixel) copies that texel; elsewhere the 2x2 texels round it are matched to its surface as rt.wgsl
// `rt_glare_read` does (distance on the pixel's plane at the texel's pixel, face normal). Where any of them is lit and
// one does not match (a silhouette, a crease, thin scenery) or the matching ones' lumas differ by more than `gl.o.z` of
// the brightest (a patch's sharp edge), the pixel is traced itself; else the matching texels are upsampled (bilinear,
// renormalised). So the half-size trace's 2-px steps along sharp patch edges go, at the cost of tracing those edges.
@compute @workgroup_size(8, 8)
fn cs_glare_refine(@builtin(global_invocation_id) id: vec3<u32>) {
    let rp = vec2<i32>(id.xy) + vec2<i32>(gl.r.xy);
    if (any(vec2<f32>(rp) >= gl.r.zw)) {
        return;
    }
    let sc = i32(gl.s.w + 0.5);
    let q = rp / sc;
    let size = vec2<i32>(textureDimensions(gl_half));
    // (#809) nothing where the tiles of the 2x2 texels have no light (`cs_glare`'s flags, as rt.wgsl `rt_glare_read`)
    if (textureNumLevels(gl_half) > 3u) {
        let fs = vec2<i32>(textureDimensions(gl_half, 3));
        let t0 = q >> vec2<u32>(3u);
        let t1 = min(q + 1, size - 1) >> vec2<u32>(3u);
        if (all(t1 < fs)) {
            var any_lit = textureLoad(gl_half, t0, 3).x | textureLoad(gl_half, t1, 3).x;
            if (t0.x != t1.x && t0.y != t1.y) {
                any_lit = any_lit | textureLoad(gl_half, vec2<i32>(t1.x, t0.y), 3).x | textureLoad(gl_half, vec2<i32>(t0.x, t1.y), 3).x;
            }
            if (any_lit == 0u) {
                return;
            }
        }
    }
    // nothing written where the 2x2 texels are all dark (the main pass reads them there)
    var lit = false;
    for (var k = 0u; k < 4u; k++) {
        let h = q + vec2<i32>(i32(k & 1u), i32(k >> 1u));
        if (all(h < size)) {
            let t = textureLoad(gl_half, h, 0);
            lit = lit || glare_luma(vec3<f32>(unpack2x16float(t.y), unpack2x16float(t.z).x)) > GLARE_LIT_MIN;
        }
    }
    if (!lit) {
        return;
    }
    let m = textureLoad(gl_pre, rp, 0);
    // its own texel's pixel: the trace is the pixel's
    if (all(q * sc == rp) && all(q < size)) {
        textureStore(gl_out, rp, textureLoad(gl_half, q, 0));
        return;
    }
    let n = oct_decode(m.zw);
    let nb = gl_normal_bits(n);
    if (!gl_receives(m)) {
        textureStore(gl_out, rp, vec4<u32>(bitcast<u32>(m.x), 0u, nb, 0u));
        return;
    }
    let rel = gl_dir(rp) * m.x;
    let f = (vec2<f32>(rp) - vec2<f32>(q * sc)) / f32(sc);
    var u = vec3<f32>(0.0);
    var dir = vec3<f32>(0.0);
    var ws = 0.0;
    var odd = false;
    var kept = 0u;
    var lo = 1e30;
    var hi = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<i32>(i32(k & 1u), i32(k >> 1u));
        let h = q + o;
        if (any(h >= size)) {
            continue;
        }
        let t = textureLoad(gl_half, h, 0);
        let ut = vec3<f32>(unpack2x16float(t.y), unpack2x16float(t.z).x);
        let lt = glare_luma(ut);
        // the texel's surface: the pixel's plane met by the ray of the texel's own pixel
        let hp = min(h * sc, vec2<i32>(gl.s.xy) - 1);
        let d = bitcast<f32>(t.x);
        let dv = gl_dir(hp);
        let dn = dot(dv, n);
        let tp = dot(rel, n) / select(dn, 1e-6, abs(dn) < 1e-6);
        if (d <= 0.0 || abs(d - tp) > GLARE_MATCH_ABS + GLARE_MATCH_REL * tp || dot(oct_decode(unpack4x8snorm(t.z >> 16u).xy), n) < SUN_MASK_COS) {
            odd = true;
            continue;
        }
        kept += 1u;
        lo = min(lo, lt);
        hi = max(hi, lt);
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        u += ut * w;
        dir += oct_decode(unpack2x16snorm(t.w)) * (w * lt);
        ws += w;
    }
    // (a surface none of the texels has, a thin ledge's top or a post by the light, is traced too)
    if (kept == 0u || odd || ws <= 0.0 || hi - lo > gl.o.z * hi) {
        textureStore(gl_out, rp, gl_trace(rp, m));
        return;
    }
    textureStore(gl_out, rp, gl_pack(m.x, u / ws, dir, nb));
}
