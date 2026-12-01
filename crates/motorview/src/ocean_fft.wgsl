// REMASTER water (#682, ocean_fft.rs; re-notes/16-water.md "FFT waves as built"): the Tessendorf FFT ocean's
// per-frame half. `cs_spectrum` moves each active body's spectrum to its time (h(k, t) = h0(k) e^{iωt} +
// conj(h0(-k)) e^{-iωt}) and builds the seven real fields' spectra, packed two per complex number (both are Hermitian,
// so the inverse transform of A + iB is a + ib): (height, chop x), (chop z, slope x), (slope z, full slope x), (full
// slope z, 0), the first five low-passed for the mesh. `cs_rows` / `cs_cols` run a radix-2 inverse FFT in workgroup
// memory along each row, then each column, in place (a workgroup owns its line). `cs_finish` undoes the centred
// spectrum's (-1)^(x+z), applies the chop and writes the two output layers of the body's slot.

const N: u32 = 256u;
const LOG_N: u32 = 8u;
const PI: f32 = 3.14159265;

struct Spec {
    // h0(k), conj(h0(-k))
    h: vec4<f32>,
    // kx, kz, ω, displacement low-pass
    k: vec4<f32>,
}

struct U {
    // per active body: (time, chop, slot, 0)
    bodies: array<vec4<f32>, 4>,
    count: vec4<u32>,
}

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> spec: array<Spec>;
// per slot two layers of N*N: layer 0 = (c0, c1), layer 1 = (c2, c3), each complex as (re, im)
@group(0) @binding(2) var<storage, read_write> work: array<vec4<f32>>;
@group(0) @binding(3) var waves: texture_storage_2d_array<rgba16float, write>;

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

// i * a
fn ci(a: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(-a.y, a.x);
}

fn work_at(slot: u32, layer: u32, x: u32, z: u32) -> u32 {
    return ((slot * 2u + layer) * N + z) * N + x;
}

@compute @workgroup_size(8, 8, 1)
fn cs_spectrum(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= N || id.y >= N || id.z >= u.count.x) {
        return;
    }
    let body = u.bodies[id.z];
    let slot = u32(body.z);
    let s = spec[(slot * N + id.y) * N + id.x];
    let ph = s.k.z * body.x;
    let e = vec2<f32>(cos(ph), sin(ph));
    let h = cmul(s.h.xy, e) + cmul(s.h.zw, vec2<f32>(e.x, -e.y));
    let kx = s.k.x;
    let kz = s.k.y;
    let k = max(length(vec2<f32>(kx, kz)), 1e-6);
    let hl = h * s.k.w;
    // chop D = -i k/|k| h, slope = i k h
    let dx = -ci(hl) * (kx / k);
    let dz = -ci(hl) * (kz / k);
    let sxl = ci(hl) * kx;
    let szl = ci(hl) * kz;
    let sx = ci(h) * kx;
    let sz = ci(h) * kz;
    let c0 = hl + ci(dx);
    let c1 = dz + ci(sxl);
    let c2 = szl + ci(sx);
    let c3 = sz;
    work[work_at(slot, 0u, id.x, id.y)] = vec4<f32>(c0, c1);
    work[work_at(slot, 1u, id.x, id.y)] = vec4<f32>(c2, c3);
}

var<workgroup> fa: array<vec4<f32>, 256>;
var<workgroup> fb: array<vec4<f32>, 256>;

fn reverse_bits(i: u32) -> u32 {
    return reverseBits(i) >> (32u - LOG_N);
}

// one butterfly output of stage `s` (half = 2^s) of the inverse transform, from `src` (two complex values per entry)
fn butterfly(src: vec4<f32>, other: vec4<f32>, w: vec2<f32>, top: bool) -> vec4<f32> {
    if (top) {
        return src + vec4<f32>(cmul(w, other.xy), cmul(w, other.zw));
    }
    return src - vec4<f32>(cmul(w, other.xy), cmul(w, other.zw));
}

// the inverse FFT of the line `fa` (loaded in bit-reversed order); the result ends in `fa` (LOG_N is even)
fn fft_line(i: u32) {
    for (var s = 0u; s < LOG_N; s++) {
        let half = 1u << s;
        let j = i & (2u * half - 1u);
        let base = i - j;
        let m = j & (half - 1u);
        let top = j < half;
        let a = base + m;
        let b = a + half;
        let ang = PI * f32(m) / f32(half);
        let w = vec2<f32>(cos(ang), sin(ang));
        if ((s & 1u) == 0u) {
            let v = butterfly(fa[a], fa[b], w, top);
            workgroupBarrier();
            fb[i] = v;
        } else {
            let v = butterfly(fb[a], fb[b], w, top);
            workgroupBarrier();
            fa[i] = v;
        }
        workgroupBarrier();
    }
}

// workgroup (line, 0, active body × 2 + layer)
@compute @workgroup_size(256, 1, 1)
fn cs_rows(@builtin(local_invocation_id) l: vec3<u32>, @builtin(workgroup_id) wg: vec3<u32>) {
    let slot = u32(u.bodies[wg.z / 2u].z);
    let layer = wg.z & 1u;
    let line = wg.x;
    fa[l.x] = work[work_at(slot, layer, reverse_bits(l.x), line)];
    workgroupBarrier();
    fft_line(l.x);
    work[work_at(slot, layer, l.x, line)] = fa[l.x];
}

@compute @workgroup_size(256, 1, 1)
fn cs_cols(@builtin(local_invocation_id) l: vec3<u32>, @builtin(workgroup_id) wg: vec3<u32>) {
    let slot = u32(u.bodies[wg.z / 2u].z);
    let layer = wg.z & 1u;
    let line = wg.x;
    fa[l.x] = work[work_at(slot, layer, line, reverse_bits(l.x))];
    workgroupBarrier();
    fft_line(l.x);
    work[work_at(slot, layer, line, l.x)] = fa[l.x];
}

@compute @workgroup_size(8, 8, 1)
fn cs_finish(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= N || id.y >= N || id.z >= u.count.x) {
        return;
    }
    let body = u.bodies[id.z];
    let slot = u32(body.z);
    let sign = select(1.0, -1.0, ((id.x + id.y) & 1u) == 1u);
    let a = work[work_at(slot, 0u, id.x, id.y)] * sign;
    let b = work[work_at(slot, 1u, id.x, id.y)] * sign;
    // a = (h, chop x, chop z, slope x), b = (slope z, full slope x, full slope z, 0)
    let chop = body.y;
    textureStore(waves, vec2<i32>(id.xy), i32(slot * 2u), vec4<f32>(a.y * chop, a.x, a.z * chop, 0.0));
    textureStore(waves, vec2<i32>(id.xy), i32(slot * 2u + 1u), vec4<f32>(a.w, b.x, b.y, b.z));
}
