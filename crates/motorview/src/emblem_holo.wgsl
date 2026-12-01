// ---------------------------------------------------------------------------------------------
// REMASTER podium emblem, Hologram 3D (#719) [design choice after concept 6 of
// reference_materials/ui-overhaul/trophy-overhaul, `hologram3d`].
// Appended to the scene shader (shaders.rs `scene`); drawn additive with no depth by render.rs `emblem_pass` after the
// velocity blur, over the resolved scene, with the scene's bind group (world-space vertices, `g.view_proj` with the TAA
// jitter). The mesh is holo_emblem.rs `mesh`: the part in `env` (30 faces, 31 walls, 32 outline bands, 33 / 34 the red
// / blue fringes), the place's colour in `color`, the walls' depth (0 back .. 1 front) or the band's cross position
// (-1 .. 1) in `uv.y`. Phase 2: the emitter rig (35 ring bands with the core's share in `layer`, 36 dashed rings with the
// turns in `uv.x`, 37 the floor's glow disc and 38 the scan disc's fill with r / R in `uv.y`) and 39 the dark scrim
// (`fs_emblem_scrim`, its own darkening pipeline). Every element's opacity is `color.a`. Gamma space like the rest; the
// outline's core goes over 1 so the bloom takes it.
// ---------------------------------------------------------------------------------------------

// the faces' glass body (the mockup's 26 % edge slices, as light added)
const EMB_FACE_FILL: f32 = 0.22;
// the walls' glass body and their rim (1 - |n.v|)^2: the depth seen edge-on
const EMB_WALL_FILL: f32 = 0.05;
const EMB_RIM: f32 = 0.35;
// the rib lines through the depth (the mockup's slices 0, 5, .. 25 of 28) and the faint lines of every slice
const EMB_RIBS: f32 = 0.5;
const EMB_SLICES: f32 = 0.08;
// the outline band: its bright core (share of the band's half width; the mockup's 2.5 px stroke on a 9 px glow), the
// core's light and the glow's
const EDGE_CORE: f32 = 0.16;
const EMB_EDGE_CORE: f32 = 1.0;
const EMB_EDGE_GLOW: f32 = 0.7;
// the outline's core colour (the mockup's rgba(235, 248, 255)) and its glow (the mockup's #8fd0ff, more saturated: added
// light over the scene washes it out)
const EMB_CORE_RGB: vec3<f32> = vec3<f32>(0.92, 0.97, 1.0);
const EMB_ICE_RGB: vec3<f32> = vec3<f32>(0.35, 0.7, 1.0);
// the fringes: red behind (rgba(255, 70, 70, .6)), blue in front (rgba(70, 200, 255, .7))
const EMB_FRINGE_RED: vec3<f32> = vec3<f32>(0.6, 0.165, 0.165);
const EMB_FRINGE_BLUE: vec3<f32> = vec3<f32>(0.19, 0.55, 0.7);
// the rig's ring bands: the core line's light and the glow's (the mockup's box-shadows), dashes round a dashed ring
const EMB_RING_CORE: f32 = 1.0;
const EMB_RING_GLOW: f32 = 0.6;
const EMB_DASHES: f32 = 120.0;
// the floor's glow disc: rgba(230, 246, 255, .5) in the middle to rgba(143, 208, 255, .2) at 55 % to nothing at the edge
const EMB_DISC_MID: vec3<f32> = vec3<f32>(0.22, 0.24, 0.25);
const EMB_DISC_EDGE: vec3<f32> = vec3<f32>(0.06, 0.08, 0.1);
// the scan disc's fill: rgba(143, 208, 255, .18) in the middle to nothing at the edge
const EMB_SCAN_FILL: vec3<f32> = vec3<f32>(0.1, 0.15, 0.18);
// the dark scrim: where its ellipse starts to fade (share of its radius)
const EMB_SCRIM_CORE: f32 = 0.25;

struct EmblemOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) wpos: vec3<f32>,
    @location(3) wnormal: vec3<f32>,
    @location(4) @interpolate(flat) part: f32,
    @location(5) @interpolate(flat) layer: f32,
}

@vertex
fn vs_emblem(v: VsIn) -> EmblemOut {
    var o: EmblemOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.uv = v.uv;
    o.color = v.color;
    o.wpos = v.pos;
    o.wnormal = v.normal;
    o.part = v.env;
    o.layer = v.layer;
    return o;
}

// a line of about `px` pixels across where the coordinate `x` is a whole number (anti-aliased by its screen rate)
fn emb_lines(x: f32, px: f32) -> f32 {
    let d = abs(fract(x + 0.5) - 0.5);
    return 1.0 - smoothstep(0.5 * px, 0.5 * px + 1.0, d / max(fwidth(x), 1e-5));
}

@fragment
fn fs_emblem(i: EmblemOut) -> @location(0) vec4<f32> {
    let tint = i.color.rgb;
    // (the screen rates before any branch: derivatives need uniform control flow) 27 slice gaps over the walls' depth,
    // a rib every 5th slice
    let ribs = emb_lines(i.uv.y * 27.0 / 5.0, 1.2);
    let slices = emb_lines(i.uv.y * 27.0, 0.8);
    let px = fwidth(i.uv.y);
    let dash_q = fract(i.uv.x * EMB_DASHES);
    let dash_w = fwidth(i.uv.x * EMB_DASHES);
    var c = vec3<f32>(0.0);
    if (i.part < 30.5) {
        c = tint * EMB_FACE_FILL;
    } else if (i.part < 31.5) {
        let facing = abs(dot(normalize(i.wnormal), normalize(g.cam_pos.xyz - i.wpos)));
        let rim = (1.0 - facing) * (1.0 - facing);
        c = tint * (EMB_WALL_FILL + EMB_RIM * rim + EMB_SLICES * slices) + EMB_CORE_RGB * EMB_RIBS * ribs;
    } else if (i.part < 32.5) {
        let a = abs(i.uv.y);
        let core = 1.0 - smoothstep(0.6 * EDGE_CORE, EDGE_CORE, a);
        let glow = (1.0 - a) * (1.0 - a);
        c = EMB_CORE_RGB * EMB_EDGE_CORE * core + EMB_ICE_RGB * EMB_EDGE_GLOW * glow;
    } else if (i.part < 34.5) {
        let line = 1.0 - smoothstep(0.5, 1.0, abs(i.uv.y));
        c = select(EMB_FRINGE_BLUE, EMB_FRINGE_RED, i.part < 33.5) * line;
    } else if (i.part < 36.5) {
        // a ring band: a core line at least a pixel wide (thinner ones keep their light) and its glow
        let a = abs(i.uv.y);
        let cs = i.layer;
        let w = max(cs, 0.5 * px);
        let core = (1.0 - smoothstep(w - 0.5 * px, w + 0.5 * px, a)) * cs / max(w, 1e-5);
        let glow = select(0.0, (1.0 - a) * (1.0 - a), cs < 0.999);
        var dash = 1.0;
        if (i.part > 35.5) {
            dash = clamp((0.25 - abs(dash_q - 0.25)) / max(dash_w, 1e-5) + 0.5, 0.0, 1.0);
        }
        c = tint * (EMB_RING_CORE * core + EMB_RING_GLOW * glow) * dash;
    } else if (i.part < 37.5) {
        let r = i.uv.y;
        c = mix(EMB_DISC_MID, EMB_DISC_EDGE, smoothstep(0.0, 0.55, r)) * (1.0 - smoothstep(0.55, 1.0, r));
    } else {
        c = EMB_SCAN_FILL * (1.0 - i.uv.y);
    }
    return vec4<f32>(c * i.color.a, 1.0);
}

// the dark scrim (#719): darkens the scene behind the numeral by its alpha (blend: dst * (1 - a)), a soft ellipse
@fragment
fn fs_emblem_scrim(i: EmblemOut) -> @location(0) vec4<f32> {
    let r = length(i.uv);
    return vec4<f32>(0.0, 0.0, 0.0, i.color.a * (1.0 - smoothstep(EMB_SCRIM_CORE, 1.0, r)));
}
