// REMASTER RT emissive lights pass (#842 phases 2-3, re-notes/09-remaster.md 9.53.13) [design choice, not in the original]:
// the light of the world's lit surfaces (signs, lit windows, glow maps: rust `emitters.rs` patches) summed at the sun mask's
// prepass texels at a fraction of the render size, read by the main pass (rt.wgsl `rt_emissive_read`). Appended to the
// glare pass's module (shaders.rs `emissive`: `scene_rt` + glare.wgsl + this file), so glare.wgsl's uniform `gl` (binding
// 30: `to_eye`, `s`), the prepass `gl_pre` (31), the output `gl_out` (32, the glare image's layout) and its helpers
// (`gl_dir`, `gl_pack`, `gl_normal_bits`, `gl_receives`) are at hand; this pass's own bindings are 35 to 39 of group 2
// (rt.rs `EM_BUF_BINDING` ..). After the prepass, render.rs `Gpu::emissive_pass`: three passes at the pass's size,
//  - `cs_emissive`: the unshadowed sum S of the cell's patches (phase 2), and (phase 3) the shadow rays (`EMIT_RAYS`, 2):
//    each to one patch picked by its share of S (the texel's place in a 4x4 tile, split by the ray's number = 32 even
//    strata of the shares; with TAA the strata turn each frame), aimed at a point of its rectangle lifted off it; S goes
//    to `gl_out`, the rays' mean V (the ratio) to `em_vis_out`;
//  - `cs_emissive_blur_h`, `cs_emissive_blur_v`: the ratio averaged over 13 taps an axis (`EM_BLUR_HALF`: the tent
//    1 2 3 4 3 2 1 twice, so every place of the 4x4 tile has the same weight and each stratum's samples, 4 texels apart,
//    are joined by a smooth curve; sunmask.wgsl `sm_blur`'s box left each stratum as a hard step and the single tent as
//    8-pixel stairs where most of the listed light is hidden), taps on the centre's surface only; the second writes
//    S x ratio in the glare image's layout, which the main pass reads.
// The mean of V over the strata is the share-weighted visibility of the patches, so S x ratio is the shadowed sum.
// APPROX: where the grid lists mostly light the world hides (NeoCity under its decks: 1 ray in 16 gets through) the
// little that remains rests on few strata and is only as fine as the filter makes it.
// Unlike the glare's, the light is stored with the receiver's face cosine in (several patches from several sides add up),
// with the luma-weighted mean direction beside it; the main pass adds it as stored. APPROX: normal maps do not shade it;
// one ratio for the three channels (a shadow takes the hue of the whole light, not of the blocked patch).
// (phase 4) A patch's colour is weighed by the time of day per kind (`EmU::k` on its own colour, `EmU::t` on its texel
// colour: render.rs `emit_weights`, so this file has no night logic), and a patch near a 1998 baked light (no world bit)
// gives nothing to the world and the fill (prepass class 0): their bake holds that light's pool already.

struct EmU {
    // x, y, z the weight of the own colour of kinds A (self-lit corners), B (painted lit), C (glow maps) (phase 4: render.rs
    // `emit_weights`); w the gain (render.rs `EMIT_GAIN`)
    k: vec4<f32>,
    // (phase 3) x the shadow rays per texel (render.rs `EMIT_RAYS`; 0 = none, `EMIT_SHADOWS` off), y 1 = the filter averages (`EMIT_FILTER`; 0: its
    // passes copy), z the least luma of a texel's light that takes a ray (`EMIT_RAY_MIN`), w 1 = the ratio takes only the
    // picked patch's own share, 1 - share x (1 - V) (`EMIT_SHARE_ONLY`, for comparisons)
    o: vec4<f32>,
    // (phase 4) x, y, z the weight of the texel colour of kinds A, B, C (only B has one: its glow at a night version)
    t: vec4<f32>,
}
// rust `emitters::pack`: the header (`EM_HEAD` words), the grid's list starts, the list, `EM_PATCH` words per patch; floats
// as their bits
@group(2) @binding(35) var<storage, read> em: array<u32>;
@group(2) @binding(36) var<uniform> eu: EmU;
// (phase 3) the ratio the pass reads (x what reaches the texel of its light, 0..1; y 1 = a ray was sent) and writes
// (`rt::SUN_VIS_FORMAT`); the unshadowed sum `cs_emissive` wrote, read by the last filter pass. Dummies where a pass
// does not use one (rt.rs `Rt::emissive_binds`)
@group(2) @binding(37) var em_vis_in: texture_2d<f32>;
@group(2) @binding(38) var em_vis_out: texture_storage_2d<rg32float, write>;
@group(2) @binding(39) var em_unshadowed: texture_2d<u32>;

// rust `emitters::PACK_HEAD` / `PACK_PATCH`
const EM_HEAD: u32 = 8u;
const EM_PATCH: u32 = 20u;
// the most list entries one texel reads (the grid caps a cell at `EMIT_CELL_MAX`, 24 by default; this only bounds a bad
// buffer)
const EM_LIST_MAX: u32 = 64u;
// how far off its face a texel's point is lifted (m), and how close to a patch a point counts as on it (m²: no light)
const EM_LIFT: f32 = 0.02;
const EM_ON_PATCH: f32 = 1e-4;
// (phase 3) how far off its patch the shadow ray's end is lifted (m, to the receiver's side): the world is one instance,
// so the ray must end before the patch's own wall and frame
const EM_AIM_LIFT: f32 = 0.15;
// (phase 3) the share of the patch's rectangle the ray's ends are spread over (its edges round the glowing texels)
const EM_AIM_SPAN: f32 = 0.9;
// (phase 3) a filter tap counts when its point lies this close to the centre texel's plane (m, plus a share of the
// distance) and its normal is within this cosine of the centre's (looser than the sun mask's: only visibility is averaged)
const EM_BLUR_ABS: f32 = 0.06;
const EM_BLUR_REL: f32 = 0.01;
const EM_BLUR_COS: f32 = 0.7;
// (phase 3) the filter's taps each side of the centre: 3 = the tent 1 2 3 4 3 2 1 (a box over the 4-texel tile twice),
// 6 = that tent twice (1 4 10 20 31 40 44 ..: a cubic over the strata's samples)
const EM_BLUR_HALF: i32 = 6;

// the weight of the filter's tap `a` texels from the centre (`EM_BLUR_HALF`)
fn em_tap(a: i32) -> f32 {
    if (EM_BLUR_HALF <= 3) {
        return f32(EM_BLUR_HALF + 1 - a);
    }
    return select(select(select(select(select(select(1.0, 4.0, a == 5), 10.0, a == 4), 20.0, a == 3), 31.0, a == 2), 40.0, a == 1), 44.0, a == 0);
}
const EM_NONE: u32 = 0xffffffffu;

fn em_f(i: u32) -> f32 {
    return bitcast<f32>(em[i]);
}

fn em_v(i: u32) -> vec3<f32> {
    return vec3<f32>(em_f(i), em_f(i + 1u), em_f(i + 2u));
}

struct EmSum {
    // the light (linear, the face cosine in)
    e: vec3<f32>,
    // its luma-weighted mean direction (not normalised; 0 without light)
    dir: vec3<f32>,
    // (phase 3) the patches' lumas summed (before the gain): what `em_pick` walks
    w: f32,
}

// One patch's light and the unit direction to it; no light out of its reach or on it.
struct EmTerm {
    e: vec3<f32>,
    l: vec3<f32>,
}

// The list entries of the grid cell holding `p`: x the first, y one past the last (`EM_LIST_MAX` at most); none outside
// the grid.
fn em_cell(p: vec3<f32>) -> vec2<u32> {
    let dims = vec2<u32>(em[4], em[5]);
    let cell = em_f(2u);
    if (dims.x == 0u || cell <= 0.0) {
        return vec2<u32>(0u);
    }
    let c = floor((p.xz - vec2<f32>(em_f(0u), em_f(1u))) / cell);
    if (any(c < vec2<f32>(0.0)) || any(c >= vec2<f32>(dims))) {
        return vec2<u32>(0u);
    }
    let k = u32(c.y) * dims.x + u32(c.x);
    let a = em[EM_HEAD + k];
    return vec2<u32>(a, min(em[EM_HEAD + k + 1u], a + EM_LIST_MAX));
}

// The light at point `p` on a face with normal `n` (`world`: a world or fill receiver, prepass class 0) from the patch at
// word `q` of the buffer (APPROX, a rectangle as a
// small source seen from its nearest point qp): E = L A cos_e cos_r / (pi d^2 + A), d = |qp - p| (the A keeps it finite at
// the patch), times a window (1 - (c / reach)^4)^2 on the distance c from the patch's centre, 0 at its reach: the grid
// lists a patch in every cell its reach touches (rust `emitters::grid`), so the light ends before any cell that does
// not list it and no cell border shows. cos_e on the side it shines from, or either side for a two-sided patch. (phase 4)
// None on a world receiver from a patch without the world bit (decision 3).
fn em_term(q: u32, p: vec3<f32>, n: vec3<f32>, world: bool) -> EmTerm {
    var out = EmTerm(vec3<f32>(0.0), vec3<f32>(0.0));
    let flags = em[q + 7u];
    if (world && (flags & 8u) == 0u) {
        return out;
    }
    let centre = em_v(q);
    let reach = em_f(q + 3u);
    let r = p - centre;
    let dc = length(r);
    if (dc >= reach) {
        return out;
    }
    let pn = em_v(q + 4u);
    let tg = em_v(q + 8u);
    let bt = cross(pn, tg);
    let qp = centre + tg * clamp(dot(r, tg), -em_f(q + 11u), em_f(q + 11u)) + bt * clamp(dot(r, bt), -em_f(q + 15u), em_f(q + 15u));
    let v = qp - p;
    let d2 = dot(v, v);
    if (d2 < EM_ON_PATCH) {
        return out;
    }
    let l = v * inverseSqrt(d2);
    // (the light leaves the patch along -l)
    let ce_raw = -dot(pn, l);
    let ce = select(max(ce_raw, 0.0), abs(ce_raw), (flags & 4u) != 0u);
    let cr = max(dot(n, l), 0.0);
    let x2 = dc * dc / (reach * reach);
    let w = 1.0 - x2 * x2;
    let area = em_f(q + 16u);
    let col = em_v(q + 12u) * eu.k[flags & 3u] + em_v(q + 17u) * eu.t[flags & 3u];
    out.e = col * (area * ce * cr * w * w / (3.14159265 * d2 + area));
    out.l = l;
    return out;
}

// The light at point `p` (the vertices' space, as `Scene::tris` and `g.cam_pos`) on a face with normal `n` from the patches
// of its grid cell, unshadowed (`world`: `em_term`).
fn em_sum(p: vec3<f32>, n: vec3<f32>, world: bool) -> EmSum {
    var out = EmSum(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    let ab = em_cell(p);
    let list_at = em[6];
    let patch_at = em[7];
    for (var j = ab.x; j < ab.y; j++) {
        let t = em_term(patch_at + em[list_at + j] * EM_PATCH, p, n, world);
        let lum = glare_luma(t.e);
        out.e += t.e;
        out.dir += t.l * lum;
        out.w += lum;
    }
    out.e *= eu.k.w;
    return out;
}

// (phase 3) The patch (its word in the buffer) at `at` of the running sum of the lumas `em_sum` summed (0 .. its `w`),
// and that patch's own luma; `EM_NONE` without light. The terms again, not kept from the first loop: a dynamically
// indexed local array was slow on RADV (#625 phase 5).
fn em_pick(p: vec3<f32>, n: vec3<f32>, world: bool, at: f32) -> vec2<u32> {
    let ab = em_cell(p);
    let list_at = em[6];
    let patch_at = em[7];
    var acc = 0.0;
    var pick = vec2<u32>(EM_NONE, 0u);
    for (var j = ab.x; j < ab.y; j++) {
        let q = patch_at + em[list_at + j] * EM_PATCH;
        let lum = glare_luma(em_term(q, p, n, world).e);
        if (lum <= 0.0) {
            continue;
        }
        acc += lum;
        // (the last one with light where rounding leaves the sum short of `at`)
        pick = vec2<u32>(q, bitcast<u32>(lum));
        if (acc >= at) {
            break;
        }
    }
    return pick;
}

// (phase 3) Where the shadow ray from `p` ends for the patch at word `q`: the point `s` (0..1 on each axis) of its
// rectangle, lifted off it to the side it shines from (a two-sided patch: `p`'s side).
fn em_aim(q: u32, p: vec3<f32>, s: vec2<f32>) -> vec3<f32> {
    let centre = em_v(q);
    let pn = em_v(q + 4u);
    let tg = em_v(q + 8u);
    let bt = cross(pn, tg);
    let d = (s * 2.0 - 1.0) * EM_AIM_SPAN * vec2<f32>(em_f(q + 11u), em_f(q + 15u));
    let back = (em[q + 7u] & 4u) != 0u && dot(p - centre, pn) < 0.0;
    return centre + tg * d.x + bt * d.y + pn * select(EM_AIM_LIFT, -EM_AIM_LIFT, back);
}

// the place of a texel in a 4x4 ordered-dither (Bayer) tile, 0..15 (sunmask.wgsl `sm_bayer`)
fn em_bayer(p: vec2<u32>) -> u32 {
    let v = (p.x ^ p.y) & 3u;
    return ((v & 1u) << 3u) | ((p.y & 1u) << 2u) | ((v >> 1u) << 1u) | ((p.y >> 1u) & 1u);
}

// One texel per invocation at `gl.s.w` render pixels per texel (as `cs_glare`): the prepass texel at h x scale, its point
// rebuilt from that pixel's ray, lifted off its face; the unshadowed sum written in the glare image's layout (rt.wgsl
// `rt_matched_read`), (phase 3) the ratio of one shadow ray beside it.
@compute @workgroup_size(8, 8)
fn cs_emissive(@builtin(global_invocation_id) id: vec3<u32>) {
    let osz = textureDimensions(gl_out);
    if (any(id.xy >= osz)) {
        return;
    }
    let h = vec2<i32>(id.xy);
    let sc = u32(gl.s.w + 0.5);
    let rp = min(vec2<i32>(id.xy * sc), vec2<i32>(gl.s.xy) - 1);
    let m = textureLoad(gl_pre, rp, 0);
    let n = oct_decode(m.zw);
    let nb = gl_normal_bits(n);
    if (!gl_receives(m)) {
        textureStore(gl_out, h, vec4<u32>(bitcast<u32>(m.x), 0u, nb, 0u));
        textureStore(em_vis_out, h, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let p = g.cam_pos.xyz + gl_dir(rp) * m.x;
    let pl = p + n * EM_LIFT;
    // (phase 4: the world and the fill are class 0, `fs_sun_pre`)
    let world = m.y < 0.5;
    let s = em_sum(pl, n, world);
    // (`gl_pack` stores no light without a direction: two equal lights from opposite sides take the face's)
    let dir = select(s.dir, n, dot(s.dir, s.dir) < 1e-20);
    textureStore(gl_out, h, gl_pack(m.x, s.e, dir, nb));
    // (phase 3) the shadow rays (`eu.o.x` of them, 0 = none): each one's patch by its stratum of the shares (the texel's
    // place in the 4x4 tile, split again by the ray's number), its end by the R2 sequence on the same index (the points one
    // patch gets are spread over it); the frame turns both with TAA (`g.fade.y`, 0 without)
    let rays = u32(eu.o.x + 0.5);
    var vis = vec2<f32>(1.0, 0.0);
    if (rays > 0u && s.w > 0.0 && glare_luma(s.e) >= eu.o.z) {
        let frame = f32(u32(g.fade.y) % 256u);
        let k = f32(em_bayer(id.xy));
        let cone = vec2<f32>(m.x * gl.s.z * gl.s.w, 0.0);
        var sum = 0.0;
        // (one call site of the ray in a loop, #743)
        for (var j = 0u; j < rays; j++) {
            let kj = k * f32(rays) + f32(j);
            let pick = em_pick(pl, n, world, fract((kj + 0.5) / (16.0 * f32(rays)) + frame * 0.61803399) * s.w);
            if (pick.x == EM_NONE) {
                sum += 1.0;
                continue;
            }
            let aim = em_aim(pick.x, p, fract(vec2<f32>(0.5) + (kj + 16.0 * f32(rays) * frame) * vec2<f32>(0.75487766, 0.56984029)));
            let ndl = clamp(dot(n, normalize(aim - p)), 0.0, 1.0);
            let origin = p + n * (RT_SHADOW_BIAS + RT_SHADOW_SLOPE * (1.0 - ndl));
            let to = aim - origin;
            let tmax = length(to);
            var v = 1.0;
            if (tmax > 1e-3 && rt_blocked(origin, to / tmax, tmax, RT_ALL, cone, vec2<u32>(0u), RT_FLAG_NONE)) {
                v = 0.0;
            }
            let share = clamp(bitcast<f32>(pick.y) / s.w, 0.0, 1.0);
            sum += select(v, 1.0 - share * (1.0 - v), eu.o.w > 0.5);
        }
        vis = vec2<f32>(sum / f32(rays), 1.0);
    }
    textureStore(em_vis_out, h, vec4<f32>(vis, 0.0, 0.0));
}

// (phase 3) One axis of the filter at texel `id` (`axis` (1, 0) or (0, 1)): the ratio averaged over the taps that took
// a ray and lie on the centre's surface (same class, near its plane, a like normal), weighted as a tent, weights
// renormalised. A texel without a ray keeps its 1. `last`: the second pass, which writes the unshadowed sum times the
// ratio in the glare image's layout (the sum's own bits where the ratio is 1).
fn em_blur(id: vec2<u32>, axis: vec2<i32>, last: bool) {
    let osz = vec2<i32>(textureDimensions(em_vis_in));
    let h = vec2<i32>(id);
    if (any(h >= osz)) {
        return;
    }
    let own = textureLoad(em_vis_in, h, 0).xy;
    var r = own.x;
    if (own.y > 0.5 && eu.o.y > 0.5) {
        let sc = i32(gl.s.w + 0.5);
        let rsz = vec2<i32>(gl.s.xy);
        let rp = min(h * sc, rsz - 1);
        let c = textureLoad(gl_pre, rp, 0);
        let pc = gl_dir(rp) * c.x;
        let nc = oct_decode(c.zw);
        let tol = EM_BLUR_ABS + EM_BLUR_REL * c.x;
        var sum = 0.0;
        var w = 0.0;
        for (var k = -EM_BLUR_HALF; k <= EM_BLUR_HALF; k++) {
            let q = h + axis * k;
            if (any(q < vec2<i32>(0)) || any(q >= osz)) {
                continue;
            }
            let t = textureLoad(em_vis_in, q, 0).xy;
            if (t.y < 0.5) {
                continue;
            }
            let rq = min(q * sc, rsz - 1);
            let m = textureLoad(gl_pre, rq, 0);
            if (m.x <= 0.0 || abs(m.y - c.y) > 0.5) {
                continue;
            }
            if (abs(dot(gl_dir(rq) * m.x - pc, nc)) > tol || dot(oct_decode(m.zw), nc) < EM_BLUR_COS) {
                continue;
            }
            let wk = em_tap(abs(k));
            sum += wk * t.x;
            w += wk;
        }
        if (w > 0.0) {
            r = sum / w;
        }
    }
    if (!last) {
        textureStore(em_vis_out, h, vec4<f32>(r, own.y, 0.0, 0.0));
        return;
    }
    let t = textureLoad(em_unshadowed, h, 0);
    if (r >= 1.0) {
        textureStore(gl_out, h, t);
        return;
    }
    let u = vec3<f32>(unpack2x16float(t.y), unpack2x16float(t.z).x) * max(r, 0.0);
    if (any(u > vec3<f32>(0.0))) {
        textureStore(gl_out, h, vec4<u32>(t.x, pack2x16float(u.rg), (pack2x16float(vec2<f32>(u.b, 0.0)) & 0xffffu) | (t.z & 0xffff0000u), t.w));
    } else {
        textureStore(gl_out, h, vec4<u32>(t.x, 0u, t.z & 0xffff0000u, 0u));
    }
}

@compute @workgroup_size(8, 8)
fn cs_emissive_blur_h(@builtin(global_invocation_id) id: vec3<u32>) {
    em_blur(id.xy, vec2<i32>(1, 0), false);
}

@compute @workgroup_size(8, 8)
fn cs_emissive_blur_v(@builtin(global_invocation_id) id: vec3<u32>) {
    em_blur(id.xy, vec2<i32>(0, 1), true);
}
