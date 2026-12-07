// ---------------------------------------------------------------------------------------------
// REMASTER rain drops (#201 phase 3, reworked #774 phase 1) [design choice, not in the original; re-notes/09-remaster.md 9.47.2].
// Appended after shader.wgsl twice: in the rain module (render.rs `rain_gpu`, with spray.wgsl: `fs_rain`, no depth) and in
// the soft particles module (`soft_texts`, after soft.wgsl: `fs_rain_soft` fades the drop into the depth behind it). The main
// view draws them in its soft pass when the depth can be read, else in the overlays pass: `draw(4, count)` of a triangle
// strip, no vertex buffer (as grass.wgsl's `vs_blade`), alpha blended, depth tested and not written.
// Drop i has a fixed place in a box round a point ahead of the camera that its fall carries down and the wind sideways,
// wrapped back in at the box's edge, so there is nothing to store or step: the frame's clock (`water_t.x`, pinned for shots)
// gives every position. Two boxes: the drops before `g.rain[1].w` fill a small dense one, the rest a large sparse one (they
// stand for more drops each). Each drop has a diameter (exponential, as measured rain: many small, few large) that sets its
// fall (terminal speed), its width and so its opacity. A drop is drawn as the line it crosses during one exposure relative
// to the camera: its fall over the exposure less the camera's move over RAIN_SHUTTER_MOVE (#811: about one frame, so a
// drop's streaks of successive frames join into its path past the lens), no longer than RAIN_MAX_ANGLE of its distance,
// so rain streams past a fast car out of the point it heads for. Nearer than the focus it blurs wider and fainter.
// (#811) A camera falling faster than RAIN_SINK_MAX (render.rs) carries the drops down with it (`g.rain[3].w`, the
// height they have slid, `rain_motion`), so no drop rises past the lens on a steep downhill or after a jump.
// Light: a drop is a small wide-angle lens that shows the light round it (the sky above, the ground below), so it takes
// the haze colour of the horizon, darker looking down, and stands out against dark things, hardly against the sky; lamps and car lights
// behind it shine through it (forwards) more than those beside the camera light it; lit and fogged in the vertex stage, at
// each end of the streak (#811 phase 2). `g.rain`: [0] xyz the fall of the largest drops (m/s, world), w the exposure (s); [1] xyz the camera's
// velocity, its fall limited (m/s), w the number of drops in the near box; [3].w the drops' slide (m).
// Under cover (#641, 9.47.8) the drops fade out: their opacity takes the probes' open sky above (`local_open`).
// ---------------------------------------------------------------------------------------------

// the near box (dense) and the far box (sparse): side and height (m); the share of the height below the camera, and how far
// ahead of the camera (along its heading) the box's centre stands, as a share of its side
const RAIN_NEAR_BOX: f32 = 14.0;
const RAIN_NEAR_HEIGHT: f32 = 10.0;
const RAIN_FAR_BOX: f32 = 50.0;
const RAIN_FAR_HEIGHT: f32 = 24.0;
const RAIN_BELOW: f32 = 0.3;
const RAIN_AHEAD: f32 = 0.3;
// drop diameters (mm): the smallest drawn, the mean of the share above it (exponential), the largest
const RAIN_D_MIN: f32 = 0.8;
const RAIN_D_MEAN: f32 = 0.8;
const RAIN_D_MAX: f32 = 5.0;
// the terminal speed of a 4 mm drop (m/s): `g.rain[0].y` is that drop's fall, smaller ones fall slower (Atlas' curve
// 9.65 - 10.3 exp(-0.6 d))
const RAIN_VT_REF: f32 = 8.72;
// a streak's width over its drop's diameter, and the least width on the screen (pixels): a thinner one fades instead
const RAIN_WIDTH_SCALE: f32 = 3.0;
const RAIN_MIN_PX: f32 = 1.5;
// the lens: a drop nearer than the focus (m) blurs to the aperture (m) times (1 - distance / focus), its light spread over it
// (#811 phase 2: the focus was 6 m, which smeared every drop within a few metres into a faint wide bar; the drops 1.5-6 m
// away are crisp now, those by the lens still blur [design choice: sharper there they read as bright sticks])
const RAIN_APERTURE: f32 = 0.012;
const RAIN_FOCUS: f32 = 3.0;
// (#811 phase 2) a drop is a small lens: across its streak a narrow core (its half width, as a share of the streak's) is
// up to RAIN_CORE_GAIN brighter than the rim (more and the core outshines the sky again, #774); shown from RAIN_CORE_PX_MIN to RAIN_CORE_PX_FULL pixels of width (a thinner streak
// is all core), and only as far as the drop is drawn at its own width (a blurred one has none) [design choice]
const RAIN_CORE_W: f32 = 0.35;
const RAIN_CORE_GAIN: f32 = 0.6;
const RAIN_CORE_PX_MIN: f32 = 2.5;
const RAIN_CORE_PX_FULL: f32 = 5.0;
// (#811 phase 2) a drop drawn that wide and sharp is clear glass: this share of its opacity (else it reads as a solid stick)
const RAIN_GLASS: f32 = 0.45;
// (#811 phase 2) along the streak: the head (where the drop is now) is brightest, the tail RAIN_TAIL of it, the mean kept
// [design choice: shows which way the drop moves]
const RAIN_TAIL: f32 = 0.35;
// (#811 phase 2) each drop falls a little off the others (gusts within the air): a hashed sideways speed of up to this
// share of its fall, so the streaks are not all parallel [design choice]
const RAIN_JITTER: f32 = 0.1;
// the opacity of a sharp streak of RAIN_REF_LEN (m) across the view; a longer one is spread thinner, down to RAIN_LONG_MIN
// of it (#811: its length across the ray, so a drop coming straight at the lens stays a bright dot); the far box's drops
// stand for this many each
const RAIN_ALPHA: f32 = 0.8;
const RAIN_REF_LEN: f32 = 0.15;
const RAIN_LONG_MIN: f32 = 0.08;
const RAIN_FAR_ALPHA: f32 = 1.6;
// a streak is no longer than this share of its distance (rad) [APPROX: keeps drops by the lens from crossing the screen]
const RAIN_MAX_ANGLE: f32 = 0.35;
// (#811) the exposure of the camera's own motion in a streak (s): about one frame at 60 fps, so at speed a drop's streaks
// of successive frames join into one path past the lens [design choice: the fall keeps its own longer exposure, `g.rain[0].w`]
const RAIN_SHUTTER_MOVE: f32 = 0.0167;
// fades: nearer than RAIN_NEAR_FULL (m) a drop thins out to nothing at RAIN_NEAR_MIN, and the outer share of a box (from
// RAIN_EDGE of its half size) fades where the drops wrap round
const RAIN_NEAR_MIN: f32 = 0.2;
const RAIN_NEAR_FULL: f32 = 0.6;
const RAIN_EDGE: f32 = 0.55;
// light: a drop shows the light of the sky round the horizon (the haze colour, `fog_colour`) above it and the darker ground
// below it, upside down: RAIN_SKY of the haze looking straight up, RAIN_GROUND of it looking straight down, half and half
// looking level. Then the sun it catches (more looking towards it: a drop throws the sun forwards), its tint, and the
// lamps' and car lights' brightness through it (behind the drop) and on it (beside the camera)
const RAIN_SKY: f32 = 0.75;
const RAIN_GROUND: f32 = 0.45;
const RAIN_SUN: f32 = 0.05;
const RAIN_SUN_FWD: f32 = 0.5;
const RAIN_TINT: vec3<f32> = vec3<f32>(0.9, 0.94, 1.0);
const RAIN_LIGHT_FWD: f32 = 1.0;
const RAIN_LIGHT_BACK: f32 = 1.0;
// the shelter test of a drop higher than this above the camera (m) is taken at this height, inside the probe bricks
// (they reach about one brick over the road): a high roof still keeps its drops off (#641) [design choice]. The test
// takes the lower of the drop's place and one probe step under it: the probes' 2 m step would otherwise blend the open
// air over a thin tunnel roof into the tunnel's top metre (a drop over a roof is hidden by the depth test anyway).
const RAIN_SHELTER_UP: f32 = 3.0;

struct RainOut {
    @builtin(position) clip: vec4<f32>,
    // across the streak -1 .. 1, along it 0 (head) .. 1 (tail)
    @location(0) uv: vec2<f32>,
    // the drop's light, fogged
    @location(1) colour: vec3<f32>,
    // the opacity of the whole streak, and the share of its length each round end takes
    @location(2) alpha: f32,
    @location(3) ends: f32,
    // (#811 phase 2) how much of the lens core it shows (0: none, a blurred or sub-pixel drop)
    @location(4) core: f32,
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

// the camera's heading on the ground (unit xz; the view's forward is -z, its row 2)
fn rain_heading() -> vec2<f32> {
    let f = -vec2<f32>(g.view[0].z, g.view[2].z);
    let l = length(f);
    return select(vec2<f32>(0.0), f / l, l > 1e-4);
}

// how open `p` is to the rain (`RAIN_SHELTER_UP`): 0 under cover, 1 in the open and with the probe volume off
fn rain_open(p: vec3<f32>) -> f32 {
    if (!probe_on()) {
        return 1.0;
    }
    let q = vec3<f32>(p.x, min(p.y, g.cam_pos.y + RAIN_SHELTER_UP), p.z);
    // (#775) and one probe step towards the camera on the ground (never past it): beside a tunnel's wall the lattice
    // blends in the probes behind it in the rock, which read the open hill above, so a wall and the air along it read
    // open; the camera's side of the point is the road's air [APPROX: a shelter's soft edge widens by up to a step]
    let h = g.cam_pos.xz - q.xz;
    let hl = length(h);
    let k = select(vec2<f32>(0.0), h * (min(IRR_STEP, hl) / hl), hl > 1e-3);
    let side = local_open(vec3<f32>(q.x + k.x, q.y, q.z + k.y));
    return min(min(local_open(q), local_open(q - vec3<f32>(0.0, IRR_STEP, 0.0))), side);
}

// a drop's light at p seen along `ray` (from the camera), fogged
fn rain_light(p: vec3<f32>, ray: vec3<f32>) -> vec3<f32> {
    var sun = 1.0;
    if (cloud_on()) {
        sun = cloud_lit(p);
    }
    let toward = max(dot(ray, g.sun_dir.xyz), 0.0);
    let toward4 = toward * toward * toward * toward;
    let env = pow(max(fog_colour(ray), vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
    var c = env * mix(RAIN_GROUND, RAIN_SKY, 0.5 + 0.5 * ray.y) + g.sun.rgb * (sun * (RAIN_SUN + RAIN_SUN_FWD * toward4 * toward4));
    c *= RAIN_TINT;
    // REMASTER rain lightning (#201 phase 7): the drops catch the flash
    c += STORM_TINT * (STORM_RAIN * g.gain.w);
    // the lights take the ray as the normal (their wrapped N.L is 1 for a light behind the drop) and its reverse
    let rx = rt_rx_off();
    c += (dynamic_light(p, ray, rx) + lamp_light(p, ray, rx)) * (RAIN_LIGHT_FWD * RAIN_TINT);
    c += (dynamic_light(p, -ray, rx) + lamp_light(p, -ray, rx)) * (RAIN_LIGHT_BACK * RAIN_TINT);
    return select(mix(c, g.fog.rgb, fog_at(p)), fog_remaster(c, p), flag(1024u));
}

@vertex
fn vs_rain(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> RainOut {
    var o: RainOut;
    o.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    let far = f32(ii) >= g.rain[1].w;
    let h = rain_h3(ii);
    let k = rain_h3(ii ^ 0x5bd1e995u);
    // the drop's diameter (mm) and its fall
    let dmm = min(RAIN_D_MIN - RAIN_D_MEAN * log(max(1.0 - k.x, 1e-6)), RAIN_D_MAX);
    let vt = max(9.65 - 10.3 * exp(-0.6 * dmm), 0.5) / RAIN_VT_REF;
    // (#811 phase 2) its own sideways jitter, the same in its place and its streak
    let jk = rain_hash(ii ^ 0x2545f491u);
    let ja = f32(jk & 0xffffu) * (6.2831853 / 65536.0);
    let jr = RAIN_JITTER * sqrt(f32(jk >> 16u) * (1.0 / 65536.0)) * abs(g.rain[0].y) * vt;
    let vd = vec3<f32>(g.rain[0].x + jr * cos(ja), g.rain[0].y * vt, g.rain[0].z + jr * sin(ja));
    // the drop's place, wrapped into its box
    let side = select(RAIN_NEAR_BOX, RAIN_FAR_BOX, far);
    let b = vec3<f32>(side, select(RAIN_NEAR_HEIGHT, RAIN_FAR_HEIGHT, far), side);
    let a = vec3<f32>(0.5, RAIN_BELOW, 0.5);
    let hd = rain_heading() * (RAIN_AHEAD * side);
    let centre = g.cam_pos.xyz + vec3<f32>(hd.x, 0.0, hd.y);
    // (#811) slid down with a falling camera
    let slide = vec3<f32>(0.0, g.rain[3].w, 0.0);
    let l = (fract(h + (vd * g.water_t.x + slide - centre) / b + a) - a) * b;
    let head = centre + l;
    // under cover: none (the strip collapses), a soft edge at a tunnel's mouth
    let open = rain_open(head);
    if (open <= 0.002) {
        return o;
    }
    let to_cam = g.cam_pos.xyz - head;
    let dist = length(to_cam);
    // the streak: where the drop was one exposure ago, relative to the camera, no longer than its angle allows
    var s = vd * g.rain[0].w - g.rain[1].xyz * RAIN_SHUTTER_MOVE;
    var len = length(s);
    if (len < 1e-4 || dist < 1e-3) {
        return o;
    }
    let most = RAIN_MAX_ANGLE * dist;
    if (len > most) {
        s *= most / len;
        len = most;
    }
    // the width: the drop's own, blurred nearer than the focus, no less than RAIN_MIN_PX pixels at its depth (grass_n.w:
    // pixels per metre at 1 m); its light spreads over the wider of them
    let px = select(dist / max(g.grass_n.w, 1.0), 0.0, g.grass_n.w <= 0.0);
    let sharp = dmm * 0.001 * RAIN_WIDTH_SCALE;
    let blur = RAIN_APERTURE * max(1.0 - dist / RAIN_FOCUS, 0.0);
    let width = max(max(sharp, blur), RAIN_MIN_PX * px);
    let dir = s / len;
    let view = to_cam / dist;
    // (#811) a streak along the ray (a drop straight ahead at speed) takes any side across it
    var side_v = cross(dir, view);
    if (dot(side_v, side_v) < 1e-8) {
        side_v = cross(vec3<f32>(0.36, 0.48, 0.8), view);
    }
    let across_v = normalize(side_v) * (width * 0.5);
    // the strip runs from half a width before the head to half a width past the tail (round ends)
    let along = select(0.0, 1.0, vi >= 2u);
    let across = select(-1.0, 1.0, (vi & 1u) == 1u);
    let p = head + dir * (0.5 * width) - (s + dir * width) * along + across_v * across;
    o.clip = g.view_proj * vec4<f32>(p, 1.0);
    o.uv = vec2<f32>(across, along);
    o.ends = min(width / (len + width), 0.5);
    // the opacity: spread over the width and the length, thin near the lens and at the box's edge
    let thin = sharp / width;
    o.core = thin * smoothstep(RAIN_CORE_PX_MIN, RAIN_CORE_PX_FULL, width / max(px, 1e-6));
    let len_x = length(s - view * dot(s, view));
    let longer = clamp(RAIN_REF_LEN / max(len_x, 1e-4), RAIN_LONG_MIN, 1.0);
    let near = smoothstep(RAIN_NEAR_MIN, RAIN_NEAR_FULL, dist);
    let n = abs(vec3<f32>(l.x / (0.5 * b.x), (l.y - (0.5 - RAIN_BELOW) * b.y) / (0.5 * b.y), l.z / (0.5 * b.z)));
    let edge = 1.0 - smoothstep(RAIN_EDGE, 1.0, max(n.x, max(n.y, n.z)));
    let many = select(1.0, RAIN_FAR_ALPHA, far);
    let glass = 1.0 - (1.0 - RAIN_GLASS) * o.core;
    o.alpha = min(RAIN_ALPHA * thin * longer * near * edge * many * glass * (0.6 + 0.4 * k.y) * open, 1.0);
    // (#811 phase 2) each end of the strip lit where it is: a long streak glows only where it passes a lamp or a car light
    // (lit at the head, a streak past the tail lights shone red along its whole length)
    let lp = head - s * along;
    o.colour = rain_light(lp, normalize(lp - g.cam_pos.xyz));
    return o;
}

// the streak at a pixel: rgb its light (the lens core brighter, #811 phase 2), a its coverage: soft across, round ends,
// brightest at the head
fn rain_shape(i: RainOut) -> vec4<f32> {
    let x2 = i.uv.x * i.uv.x;
    let across = 1.0 - x2;
    let e = max(i.ends, 1e-3);
    let ends = smoothstep(0.0, e, i.uv.y) * smoothstep(0.0, e, 1.0 - i.uv.y);
    let head = mix(1.0, RAIN_TAIL, i.uv.y) * (2.0 / (1.0 + RAIN_TAIL));
    let core = exp(-x2 / (RAIN_CORE_W * RAIN_CORE_W));
    let light = 1.0 + RAIN_CORE_GAIN * i.core * (core - RAIN_CORE_W);
    return vec4<f32>(out_rgb(cap(i.colour * light)), i.alpha * across * ends * head);
}

@fragment
fn fs_rain(i: RainOut) -> @location(0) vec4<f32> {
    return rain_shape(i);
}
