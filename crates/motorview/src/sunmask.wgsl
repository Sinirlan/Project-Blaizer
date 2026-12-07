// REMASTER soft ray-traced sun shadows without TAA (#761 phases 2-3, re-notes/09-remaster.md 9.53.11) [design choice, not
// in the original]: the sun mask. Appended to the traced scene module (shaders.rs `sun_mask`: `scene_rt` + this file), so
// `g` (the main view's Globals), `rt_trace` with its colour-key test and the sun shadow's constants of shader.wgsl are at
// hand; groups 0 and 1 are the Remaster mesh pass's, rt.wgsl's group 3 the frame's traced scene (with the dummies at 19 and
// 20), this pass's own bindings are in group 2 (rt.rs `SM_U_BINDING` ..). Four passes at the render size (render.rs
// `Gpu::sun_mask_passes`), after the prepass (shader.wgsl `fs_sun_pre`: distance, receiver class, face normal):
//  - `cs_sun_trace`: one shadow ray per pixel to a point of the sun's disk picked by the pixel's place in a 4x4 tile (a
//    fixed interleaved pattern of 16 points, no frame term), casters per receiver class as `remaster`'s `rt_sun_vis` call;
//    each 8x8 workgroup also sums its tile (phase 3): whether it holds lit and shaded pixels, the widest penumbra;
//  - `cs_sun_tiles`: those tiles widened to every tile the filter can reach from them (`SUN_BLUR_MAX`);
//  - `cs_sun_blur_h`, `cs_sun_blur_v`: a separable depth / normal-aware box over 4m + 1 taps, the ends weighted 1/2, so
//    every place of the 4x4 tile has the weight m on each axis: the 16 directions average to the soft edge, centred. m
//    follows the penumbra's width on screen (phase 3), so wide penumbrae lose the steps of the 16 copies; a pixel whose
//    widened tile is all lit or all shaded is copied.
// The main pass reads the result at rt.wgsl's binding 20 (`rt_sun_mask`) where its fragment finds its texel in the prepass.

struct SmU {
    // clip -> the world relative to the eye (the inverse of the main view's proj x view without the eye's translation)
    to_eye: mat4x4<f32>,
    // x, y the render size; z a pixel's width in m per m of distance (the colour key's level, as `fwidth(wpos)`);
    // w the mode: 0 filtered, 1 the trace as it is (`--debug-view sun-vis-raw`), 2 the filter's radius (`sun-blur`)
    s: vec4<f32>,
}
@group(2) @binding(24) var<uniform> sm: SmU;
// the prepass's image (x the distance from the eye, y the class, zw the face normal; 0 = sky)
@group(2) @binding(25) var sm_pre: texture_2d<f32>;
// the pass's input (x visibility, y the nearest blocker's distance, 0 = none); the trace's is a dummy
@group(2) @binding(26) var sm_in: texture_2d<f32>;
@group(2) @binding(27) var sm_out: texture_storage_2d<rg32float, write>;
// (phase 3) the 8x8 tiles, one texel each: x the kinds of pixel in it (1 lit, 2 shaded, 3 both), y the widest penumbra (m);
// the trace writes them (`sm_tile_out`), `cs_sun_tiles` widens them, the filter reads the widened ones (`sm_tile_in`)
@group(2) @binding(28) var sm_tile_in: texture_2d<f32>;
@group(2) @binding(29) var sm_tile_out: texture_storage_2d<rg32float, write>;

// rays per pixel: the pixel's own point of the 16 and, past 1, the points 16 / n on from it
const SUN_MASK_RAYS: u32 = 1u;
// 1 = the ray finds the closest blocker (the penumbra's width follows it, phase 3), 0 = the first hit will do
const SUN_MASK_CLOSEST: u32 = 1u;
// a filter tap counts when its point lies this close to the centre pixel's plane (m, plus a share of the distance) and its
// normal is within `SUN_MASK_COS` of the centre's
const SUN_BLUR_ABS: f32 = 0.03;
const SUN_BLUR_REL: f32 = 0.005;
// (phase 3) the filter's radius on an axis, a share of the penumbra's width there in pixels (0.3-0.5 hide the 16 copies'
// steps on track 2's car shadows at 1440p; 1 smears)
const SUN_BLUR_SCALE: f32 = 0.4;
// (phase 3) the widest radius of the filter (pixels, even; 2 = phase 2's filter everywhere)
const SUN_BLUR_MAX: u32 = 24u;
const SM_TILE: u32 = 8u;

// the place of a pixel in a 4x4 ordered-dither (Bayer) tile, 0..15: neighbours get points far apart in the sequence
fn sm_bayer(p: vec2<u32>) -> u32 {
    let v = (p.x ^ p.y) & 3u;
    return ((v & 1u) << 3u) | ((p.y & 1u) << 2u) | ((v >> 1u) << 1u) | ((p.y >> 1u) & 1u);
}

// point `k` of 16 on the disk of radius `r` across the unit direction `l`: a golden-angle spiral, even in area
fn sm_disk(k: u32, l: vec3<f32>, r: f32) -> vec3<f32> {
    let t = normalize(cross(l, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(l.y) > 0.9)));
    let b = cross(l, t);
    let a = f32(k) * 2.39996323;
    return (t * cos(a) + b * sin(a)) * (r * sqrt((f32(k) + 0.5) / 16.0));
}

// the unit direction from the eye through the centre of pixel `p`
fn sm_dir(p: vec2<i32>) -> vec3<f32> {
    let ndc = (vec2<f32>(p) + 0.5) / sm.s.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let r = sm.to_eye * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(r.xyz / r.w);
}

// the penumbra's width (m) per metre between a receiver and its blocker: the sun disk's diameter as an angle
fn sm_pen_k() -> f32 {
    return 2.0 * RT_SUN_CONE * g.rt_tune.x;
}

// the trace's rays from the receiver `m` (its prepass texel) at pixel `id`: (visibility, the nearest blocker's distance)
fn sm_trace(id: vec2<u32>, m: vec4<f32>) -> vec2<f32> {
    let p = g.cam_pos.xyz + sm_dir(vec2<i32>(id)) * m.x;
    let n = oct_decode(m.zw);
    // the casters `remaster` passes `rt_sun_vis`: the world (class 0) only the cars and, past the cascades, the scene
    // objects; the scenery and the car parts everything
    let mask = select(RT_ALL, select(RT_CAR | RT_PROP, RT_CAR, cascade_on()), m.y < 0.5);
    let r = RT_SUN_CONE * g.rt_tune.x;
    let foot = m.x * sm.s.z;
    let k0 = sm_bayer(id);
    let flags = select(RT_FLAG_FIRST_HIT, RT_FLAG_NONE, SUN_MASK_CLOSEST != 0u);
    var sum = 0.0;
    var near = 0.0;
    // (one call site of the ray in a loop, as `rt_sun_vis`)
    for (var j = 0u; j < SUN_MASK_RAYS; j++) {
        let l = normalize(g.sun_dir.xyz + sm_disk((k0 + j * 16u / SUN_MASK_RAYS) % 16u, g.sun_dir.xyz, r));
        let ndl = clamp(dot(n, l), 0.0, 1.0);
        let o = p + n * (RT_SHADOW_BIAS + RT_SHADOW_SLOPE * (1.0 - ndl));
        let h = rt_trace(o, l, 0.0, RT_SHADOW_FAR, mask, flags, vec2<f32>(foot, 0.0));
        if (h.hit) {
            near = select(h.t, min(near, h.t), near > 0.0);
        } else {
            sum += 1.0;
        }
    }
    return vec2<f32>(sum / f32(SUN_MASK_RAYS), near);
}

// (phase 3) the workgroup's tile: the kinds of its pixels, its widest penumbra (f32 bits: positive, so the order holds)
var<workgroup> sm_wg_kinds: atomic<u32>;
var<workgroup> sm_wg_pen: atomic<u32>;

@compute @workgroup_size(8, 8)
fn cs_sun_trace(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32, @builtin(workgroup_id) wg: vec3<u32>) {
    // (no early return: the barrier below needs every invocation)
    if (all(id.xy < vec2<u32>(sm.s.xy))) {
        let px = vec2<i32>(id.xy);
        let m = textureLoad(sm_pre, px, 0);
        var out = vec2<f32>(1.0, 0.0);
        if (m.x > 0.0) {
            out = sm_trace(id.xy, m);
            atomicOr(&sm_wg_kinds, select(0u, 1u, out.x > 0.0) | select(0u, 2u, out.x < 1.0));
            if (out.y > 0.0) {
                atomicMax(&sm_wg_pen, bitcast<u32>(out.y * sm_pen_k()));
            }
        }
        textureStore(sm_out, px, vec4<f32>(out, 0.0, 0.0));
    }
    workgroupBarrier();
    if (li == 0u) {
        textureStore(sm_tile_out, vec2<i32>(wg.xy), vec4<f32>(f32(atomicLoad(&sm_wg_kinds)), bitcast<f32>(atomicLoad(&sm_wg_pen)), 0.0, 0.0));
    }
}

// the tile grid's size
fn sm_tiles() -> vec2<i32> {
    return (vec2<i32>(sm.s.xy) + i32(SM_TILE) - 1) / i32(SM_TILE);
}

// (phase 3) one tile widened to the tiles the filter reaches from its pixels (`SUN_BLUR_MAX` from its far side): the kinds
// joined, the widest penumbra
@compute @workgroup_size(8, 8)
fn cs_sun_tiles(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = sm_tiles();
    let t = vec2<i32>(id.xy);
    if (any(t >= size)) {
        return;
    }
    let reach = i32((SUN_BLUR_MAX + SM_TILE - 1u) / SM_TILE);
    var kinds = 0u;
    var pen = 0.0;
    for (var y = max(t.y - reach, 0); y <= min(t.y + reach, size.y - 1); y++) {
        for (var x = max(t.x - reach, 0); x <= min(t.x + reach, size.x - 1); x++) {
            let v = textureLoad(sm_tile_in, vec2<i32>(x, y), 0);
            kinds |= u32(v.x + 0.5);
            pen = max(pen, v.y);
        }
    }
    textureStore(sm_tile_out, t, vec4<f32>(f32(kinds), pen, 0.0, 0.0));
}

// the widened tiles' penumbra at pixel `px`, bilinear between the tiles' centres (no seams where the radius changes)
fn sm_tile_pen(px: vec2<i32>) -> f32 {
    let last = sm_tiles() - 1;
    let f = (vec2<f32>(px) + 0.5) / f32(SM_TILE) - 0.5;
    let t0 = vec2<i32>(floor(f));
    let fr = f - floor(f);
    let a = textureLoad(sm_tile_in, clamp(t0, vec2<i32>(0), last), 0).y;
    let b = textureLoad(sm_tile_in, clamp(t0 + vec2<i32>(1, 0), vec2<i32>(0), last), 0).y;
    let c = textureLoad(sm_tile_in, clamp(t0 + vec2<i32>(0, 1), vec2<i32>(0), last), 0).y;
    let d = textureLoad(sm_tile_in, clamp(t0 + vec2<i32>(1, 1), vec2<i32>(0), last), 0).y;
    return mix(mix(a, b, fr.x), mix(c, d, fr.x), fr.y);
}

// One axis of the filter at pixel `id` (`axis` (1, 0) or (0, 1); `last` the second pass): the taps that lie on the
// centre's surface (same class, near its plane, a like normal), weights renormalised; the blocker distance is the nearest
// of them. The radius 2m: m = 1 (phase 2's 5 taps) and wider where the penumbra is wide on screen (phase 3).
fn sm_blur(id: vec2<u32>, axis: vec2<i32>, last: bool) {
    let size = vec2<i32>(sm.s.xy);
    let px = vec2<i32>(id);
    if (any(px >= size)) {
        return;
    }
    let c = textureLoad(sm_pre, px, 0);
    let own = textureLoad(sm_in, px, 0).xy;
    if (c.x <= 0.0 || abs(sm.s.w - 1.0) < 0.5) {
        textureStore(sm_out, px, vec4<f32>(own, 0.0, 0.0));
        return;
    }
    let show_r = last && sm.s.w > 1.5;
    // (phase 3) all lit or all shaded as far as the filter reaches: nothing to average
    if (u32(textureLoad(sm_tile_in, px / i32(SM_TILE), 0).x + 0.5) != 3u) {
        textureStore(sm_out, px, vec4<f32>(select(own.x, 0.0, show_r), own.y, 0.0, 0.0));
        return;
    }
    let pc = sm_dir(px) * c.x;
    let nc = oct_decode(c.zw);
    let tol = SUN_BLUR_ABS + SUN_BLUR_REL * c.x;
    // the 5 middle taps first (the whole filter at m = 1): their sums apart from the ends', and their nearest blocker
    var sum = 0.0;
    var w = 0.0;
    var end_sum = 0.0;
    var end_w = 0.0;
    var near = 0.0;
    for (var k = -2; k <= 2; k++) {
        let q = px + axis * k;
        if (any(q < vec2<i32>(0)) || any(q >= size)) {
            continue;
        }
        let m = textureLoad(sm_pre, q, 0);
        if (m.x <= 0.0 || abs(m.y - c.y) > 0.5) {
            continue;
        }
        if (abs(dot(sm_dir(q) * m.x - pc, nc)) > tol || dot(oct_decode(m.zw), nc) < SUN_MASK_COS) {
            continue;
        }
        let s = textureLoad(sm_in, q, 0).xy;
        if (abs(k) == 2) {
            end_sum += s.x;
            end_w += 1.0;
        } else {
            sum += s.x;
            w += 1.0;
        }
        if (s.y > 0.0) {
            near = select(s.y, min(near, s.y), near > 0.0);
        }
    }
    // (phase 3) the penumbra's width here: the widened tiles', or the nearest blocker's around this pixel where that is
    // narrower (a contact shadow inside a wide one stays sharp)
    var pen = sm_tile_pen(px);
    if (near > 0.0) {
        pen = min(pen, near * sm_pen_k());
    }
    // in pixels along the axis: the next pixel's ray met with the centre's plane (a grazing floor takes fewer pixels)
    let dq = sm_dir(px + axis);
    let den = dot(dq, nc);
    var step = 1e6;
    if (abs(den) > 1e-6) {
        let t = dot(pc, nc) / den;
        if (t > 0.0) {
            step = max(length(dq * t - pc), 1e-6);
        }
    }
    let m = i32(clamp(round(SUN_BLUR_SCALE * pen / step * 0.5), 1.0, f32(SUN_BLUR_MAX / 2u)));
    if (m == 1) {
        sum += 0.5 * end_sum;
        w += 0.5 * end_w;
    } else {
        sum += end_sum;
        w += end_w;
        let r = 2 * m;
        for (var j = 3; j <= r; j++) {
            let wk = select(1.0, 0.5, j == r);
            for (var e = -1; e <= 1; e += 2) {
                let q = px + axis * (j * e);
                if (any(q < vec2<i32>(0)) || any(q >= size)) {
                    continue;
                }
                let mq = textureLoad(sm_pre, q, 0);
                if (mq.x <= 0.0 || abs(mq.y - c.y) > 0.5) {
                    continue;
                }
                if (abs(dot(sm_dir(q) * mq.x - pc, nc)) > tol || dot(oct_decode(mq.zw), nc) < SUN_MASK_COS) {
                    continue;
                }
                let s = textureLoad(sm_in, q, 0).xy;
                sum += wk * s.x;
                w += wk;
                if (s.y > 0.0) {
                    near = select(s.y, min(near, s.y), near > 0.0);
                }
            }
        }
    }
    if (show_r) {
        textureStore(sm_out, px, vec4<f32>(0.15 + 0.85 * f32(2 * m) / f32(SUN_BLUR_MAX), near, 0.0, 0.0));
        return;
    }
    if (w <= 0.0) {
        textureStore(sm_out, px, vec4<f32>(own, 0.0, 0.0));
        return;
    }
    textureStore(sm_out, px, vec4<f32>(sum / w, near, 0.0, 0.0));
}

@compute @workgroup_size(8, 8)
fn cs_sun_blur_h(@builtin(global_invocation_id) id: vec3<u32>) {
    sm_blur(id.xy, vec2<i32>(1, 0), false);
}

@compute @workgroup_size(8, 8)
fn cs_sun_blur_v(@builtin(global_invocation_id) id: vec3<u32>) {
    sm_blur(id.xy, vec2<i32>(0, 1), true);
}
