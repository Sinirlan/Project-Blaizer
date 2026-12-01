// ---------------------------------------------------------------------------------------------
// REMASTER rain streaks (#201 phase 3) [design choice, not in the original; re-notes/09-remaster.md 9.47.2].
// Appended after shader.wgsl (render.rs `rain_text`), so it shares `Globals`, the light helpers and the fog. Drawn in the
// main overlays pass after the smoke, depth tested and not written: `draw(4, count)` of a triangle strip, no vertex buffer
// (as grass.wgsl's `vs_blade`). Drop i has a fixed place in a box round the camera that its fall carries down and the
// wind sideways, wrapped back in at the box's edge, so there is nothing to store or step: the frame's clock (`water_t.x`,
// pinned for shots) gives every position. A drop is drawn as the line it crosses during one exposure, relative to the
// camera (the drop's fall less the camera's own motion), so rain streams past a fast car. `g.rain`: [0] xyz the fall
// (m/s, world), w the exposure (s); [1] xyz the camera's velocity (m/s).
// Under cover (#641, 9.47.8) the drops fade out: their opacity takes the probes' open sky above (`local_open`).
// APPROX: the drops fall through the ground to the depth test.
// ---------------------------------------------------------------------------------------------

// the box of drops round the camera: its side and height (m), and the share of the height below the camera
const RAIN_BOX: f32 = 32.0;
const RAIN_HEIGHT: f32 = 16.0;
const RAIN_BELOW: f32 = 0.25;
// a drop's own speed varies by this much either way (a share of the fall)
const RAIN_SPEED_VARY: f32 = 0.15;
// the streak's width (m), and the least width on the screen (pixels): a thinner one fades instead of vanishing
const RAIN_WIDTH: f32 = 0.014;
const RAIN_MIN_PX: f32 = 1.0;
// the opacity of a streak of RAIN_REF_LEN (m); a longer one is spread thinner, down to RAIN_LONG_MIN of it
const RAIN_ALPHA: f32 = 0.55;
const RAIN_REF_LEN: f32 = 0.45;
const RAIN_LONG_MIN: f32 = 0.12;
// fades: nearer than RAIN_NEAR_FULL (m) a drop thins out to nothing at RAIN_NEAR_MIN, and the outer share of the box
// (from RAIN_EDGE of its half size) fades where the drops wrap round
const RAIN_NEAR_MIN: f32 = 0.5;
const RAIN_NEAR_FULL: f32 = 2.0;
const RAIN_EDGE: f32 = 0.55;
// how much of the sun a drop catches, and its tint (clear water takes the sky's grey-blue)
const RAIN_SUN: f32 = 0.3;
const RAIN_TINT: vec3<f32> = vec3<f32>(0.86, 0.91, 1.0);
// the brightness of the drops in the light of the lamps and the car lights (they scatter it forwards)
const RAIN_LIGHT_GAIN: f32 = 1.4;
// the shelter test of a drop higher than this above the camera (m) is taken at this height, inside the probe bricks
// (they reach about one brick over the road): a high roof still keeps its drops off (#641) [design choice]. The test
// takes the lower of the drop's place and one probe step under it: the probes' 2 m step would otherwise blend the open
// air over a thin tunnel roof into the tunnel's top metre (a drop over a roof is hidden by the depth test anyway).
const RAIN_SHELTER_UP: f32 = 3.0;

struct RainOut {
    @builtin(position) clip: vec4<f32>,
    // across the streak -1 .. 1, along it 0 (head) .. 1 (tail)
    @location(0) uv: vec2<f32>,
    @location(1) wpos: vec3<f32>,
    // the opacity of the whole streak
    @location(2) alpha: f32,
};

fn rain_hash(n: u32) -> u32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

fn rain_h3(i: u32) -> vec3<f32> {
    let a = rain_hash(i);
    let b = rain_hash(a ^ 0x9e3779b9u);
    let c = rain_hash(b + 0x85ebca6bu);
    return vec3<f32>(f32(a), f32(b), f32(c)) * (1.0 / 4294967296.0);
}

@vertex
fn vs_rain(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> RainOut {
    var o: RainOut;
    o.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    let h = rain_h3(ii);
    let vd = g.rain[0].xyz * (1.0 + RAIN_SPEED_VARY * (f32(rain_hash(ii + 7u)) * (2.0 / 4294967296.0) - 1.0));
    let b = vec3<f32>(RAIN_BOX, RAIN_HEIGHT, RAIN_BOX);
    let a = vec3<f32>(0.5, RAIN_BELOW, 0.5);
    // the drop's place, wrapped into the box round the camera
    let l = (fract(h + (vd * g.water_t.x - g.cam_pos.xyz) / b + a) - a) * b;
    let head = g.cam_pos.xyz + l;
    // under cover: none (the strip collapses), a soft edge at a tunnel's mouth
    var open = 1.0;
    if (probe_on()) {
        let q = vec3<f32>(head.x, min(head.y, g.cam_pos.y + RAIN_SHELTER_UP), head.z);
        open = min(local_open(q), local_open(q - vec3<f32>(0.0, IRR_STEP, 0.0)));
        if (open <= 0.002) {
            return o;
        }
    }
    // the streak: where the drop was one exposure ago, relative to the camera
    let s = (vd - g.rain[1].xyz) * g.rain[0].w;
    let len = length(s);
    let to_cam = g.cam_pos.xyz - head;
    let dist = length(to_cam);
    if (len < 1e-4 || dist < 1e-3) {
        return o;
    }
    // the width: the drop's own, no less than RAIN_MIN_PX pixels at its depth (grass_n.w: pixels per metre at 1 m)
    let px = select(dist / max(g.grass_n.w, 1.0), 0.0, g.grass_n.w <= 0.0);
    let width = max(RAIN_WIDTH, RAIN_MIN_PX * px);
    let side = normalize(cross(s, to_cam)) * (width * 0.5);
    let along = select(0.0, 1.0, vi >= 2u);
    let across = select(-1.0, 1.0, (vi & 1u) == 1u);
    let p = head - s * along + side * across;
    o.clip = g.view_proj * vec4<f32>(p, 1.0);
    o.uv = vec2<f32>(across, along);
    o.wpos = p;
    // the opacity: thinner where the width is only the screen's floor, where the streak is long (the same light over
    // more length), near the lens and at the box's edge
    let thin = clamp(RAIN_WIDTH / width, 0.0, 1.0);
    let longer = clamp(RAIN_REF_LEN / len, RAIN_LONG_MIN, 1.0);
    let near = smoothstep(RAIN_NEAR_MIN, RAIN_NEAR_FULL, dist);
    let n = abs(vec3<f32>(l.x / (0.5 * RAIN_BOX), (l.y - (0.5 - RAIN_BELOW) * RAIN_HEIGHT) / (0.5 * RAIN_HEIGHT), l.z / (0.5 * RAIN_BOX)));
    let edge = 1.0 - smoothstep(RAIN_EDGE, 1.0, max(n.x, max(n.y, n.z)));
    o.alpha = RAIN_ALPHA * thin * longer * near * edge * (0.7 + 0.3 * h.z) * open;
    return o;
}

@fragment
fn fs_rain(i: RainOut) -> @location(0) vec4<f32> {
    // soft across, brightest at the head and fading to the tail
    let across = 1.0 - i.uv.x * i.uv.x;
    let shape = across * across * (1.0 - 0.8 * i.uv.y);
    let n = normalize(g.cam_pos.xyz - i.wpos);
    var sun = 1.0;
    if (cloud_on()) {
        sun = cloud_lit(i.wpos);
    }
    var c = (g.ambient.rgb + g.sun.rgb * (RAIN_SUN * sun)) * RAIN_TINT;
    // REMASTER rain lightning (#201 phase 7): the drops catch the flash
    c += STORM_TINT * (STORM_RAIN * g.gain.w);
    c += (dynamic_light(i.wpos, n, rt_rx_off()) + lamp_light(i.wpos, n, rt_rx_off())) * (RAIN_LIGHT_GAIN * RAIN_TINT);
    c = select(mix(c, g.fog.rgb, fog_at(i.wpos)), fog_remaster(c, i.wpos), flag(1024u));
    return vec4<f32>(out_rgb(cap(c)), i.alpha * shape);
}
