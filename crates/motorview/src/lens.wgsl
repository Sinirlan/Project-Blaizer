// REMASTER rain camera droplets (#201 phase 6c; render.rs `LensGpu`, grime.rs `Lens`) [design choice, own design; the look
// measured in a driving game's rain footage, 09-remaster 9.47.6]. One water drop on the camera's lens per instance, drawn
// over the main view's scene before the post pass. A drop is a little lens with a flat middle and a steep edge: its middle
// shows the scene behind it, barely moved; towards its edge it bends the view further and further, upside down, so its
// lower edge shows the sky above it (a bright band curving up its sides on the ground, as in the reference) and its upper
// edge the ground below (a dark cap on the sky). Crisp but anti-aliased outline, slightly uneven.

// x, y: the scene's size in pixels
@group(0) @binding(0) var<uniform> u: vec4<f32>;
// the scene's mips from half size down (render.rs `LensTargets`)
@group(0) @binding(1) var mips: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

// how far (screen heights) the drop's edge looks: its lower edge sees the scene this far above it, its sides DROP_SIDE times
// this to the other side, its upper edge DROP_LOW times this below
const DROP_FIELD: f32 = 0.45;
const DROP_SIDE: f32 = 1.0;
const DROP_LOW: f32 = 0.5;
// a big drop is flat in its middle: its view bends from the middle to the edge as DROP_FIELD x (DROP_FLAT + (1 - DROP_FLAT)
// x r^DROP_STEEP) at r = 0 (middle) .. 1 (edge), and its middle covers the scene only DROP_MID_ALPHA (it is see-through
// there). A small drop is round: a ball lens that sees further (DROP_FIELD_SMALL), as far down as up, its view bending
// evenly (x r), the whole drop a miniature. Between radius DROP_DOME_LO and DROP_DOME_HI (1080p px) one turns into the other.
const DROP_FIELD_SMALL: f32 = 0.6;
const DROP_FLAT: f32 = 0.08;
const DROP_STEEP: f32 = 1.5;
const DROP_MID_ALPHA: f32 = 0.5;
const DROP_DOME_LO: f32 = 5.0;
const DROP_DOME_HI: f32 = 16.0;
// the drop's view against the scene round it, this many times as strong: brighter bands, darker caps (a rain sky is
// darker than the reference's, so the drops would hardly read)
const DROP_CONTRAST: f32 = 1.3;
// the view's mip: + softer, - sharper than its scale at the edge
const DROP_LOD_BIAS: f32 = 0.5;
// the outline: anti-aliased over this many 1080p pixels, uneven by a wobble of three and five lobes
const DROP_EDGE: f32 = 4.5;
const DROP_IRREG: f32 = 0.08;
// a darker rim: strength, width (share of the radius)
const DROP_RIM_DARK: f32 = 0.3;
const DROP_RIM_WIDTH: f32 = 0.25;
// how much a drop covers the scene
const DROP_OPACITY: f32 = 0.85;

struct DropIn {
    // its middle (screen heights from the screen's middle, y down), radius (screen heights), opacity
    @location(0) a: vec4<f32>,
    // seed 0..1, how much longer than wide, turned by (radians), unused
    @location(1) b: vec4<f32>,
};

struct DropOut {
    @builtin(position) clip: vec4<f32>,
    // pixels from the drop's middle
    @location(0) d: vec2<f32>,
    // its middle (uv), radius (px), opacity
    @location(1) @interpolate(flat) c: vec4<f32>,
    // seed, aspect, turn, the view's mip
    @location(2) @interpolate(flat) s: vec4<f32>,
    // 0 a small round drop .. 1 a big one, flat in its middle
    @location(3) @interpolate(flat) dome: f32,
};

@vertex
fn vs_drop(v: DropIn, @builtin(vertex_index) i: u32) -> DropOut {
    var corner = array<vec2<f32>, 6>(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let size = u.xy;
    let rad = v.a.z * size.y;
    let centre = size * 0.5 + v.a.xy * size.y;
    let reach = rad * max(v.b.y, 1.0) * (1.0 + DROP_IRREG) + 2.0 * max(size.y / 1080.0, 1.0);
    let d = corner[i] * reach;
    let px = centre + d;
    var o: DropOut;
    o.clip = vec4<f32>(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0, 0.0, 1.0);
    o.d = d;
    o.c = vec4<f32>(centre / size, rad, v.a.w);
    o.dome = smoothstep(DROP_DOME_LO, DROP_DOME_HI, v.a.z * 1080.0);
    // near its edge the drop squeezes its field (x DROP_STEEP when flat) screen heights into each radius: full-size texels
    // per drop pixel there, as a mip of the chain that starts at half size
    let field = mix(DROP_FIELD_SMALL, DROP_FIELD * DROP_STEEP, o.dome);
    let lod = log2(max(field * size.y / max(rad, 0.5), 1.0)) - 1.0 + DROP_LOD_BIAS;
    o.s = vec4<f32>(v.b.x, max(v.b.y, 1.0), v.b.z, max(lod, 0.0));
    return o;
}

@fragment
fn fs_drop(v: DropOut) -> @location(0) vec4<f32> {
    let size = u.xy;
    let rad = v.c.z;
    // in the drop's own frame: turned, longer along x
    let cs = vec2<f32>(cos(v.s.z), sin(v.s.z));
    let q = vec2<f32>(dot(v.d, cs) / (rad * v.s.y), dot(v.d, vec2<f32>(-cs.y, cs.x)) / rad);
    let ang = atan2(q.y, q.x);
    let outline = 1.0 + DROP_IRREG * (0.6 * sin(3.0 * ang + 6.283 * v.s.x) + 0.4 * sin(5.0 * ang + 17.0 * v.s.x));
    // 0 at the middle, 1 on the outline
    let w = length(q) / outline;
    let cover = clamp((1.0 - w) * rad / (DROP_EDGE * max(size.y / 1080.0, 1.0)) + 0.5, 0.0, 1.0);
    if (cover <= 0.0) {
        discard;
    }
    // where in the drop, -1..1 to its outline, back in the screen's frame
    let qn = q / outline;
    let n = vec2<f32>(qn.x * cs.x - qn.y * cs.y, qn.x * cs.y + qn.y * cs.x);
    // the view through it: upside down, bent more and more towards the edge
    let r = min(w, 1.0);
    let bend = mix(DROP_FIELD_SMALL * r, DROP_FIELD * (DROP_FLAT + (1.0 - DROP_FLAT) * pow(r, DROP_STEEP)), v.dome);
    let look = n * mix(vec2<f32>(1.0), vec2<f32>(DROP_SIDE, mix(DROP_LOW, 1.0, smoothstep(-0.25, 0.25, n.y))), v.dome);
    let at = v.c.xy - look * bend * vec2<f32>(size.y / size.x, 1.0);
    var col = textureSampleLevel(mips, samp, at, v.s.w * mix(1.0, min(w * 1.5, 1.0), v.dome)).rgb;
    // against the scene round it: stronger
    let near = textureSampleLevel(mips, samp, v.c.xy, v.s.w + 1.0).rgb;
    col = max(near + (col - near) * DROP_CONTRAST, vec3<f32>(0.0));
    col = col * (1.0 - DROP_RIM_DARK * smoothstep(1.0 - DROP_RIM_WIDTH, 1.0, w));
    let body = mix(1.0, mix(DROP_MID_ALPHA, 1.0, smoothstep(0.2, 0.8, w)), v.dome);
    return vec4<f32>(col, cover * body * v.c.w * DROP_OPACITY);
}
