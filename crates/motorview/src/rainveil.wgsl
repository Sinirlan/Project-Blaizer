// ---------------------------------------------------------------------------------------------
// REMASTER distant rain (#774 phase 2) [design choice, not in the original; re-notes/09-remaster.md 9.47.2 "Distant rain"].
// Appended after rain.wgsl in the soft particles module (render.rs `soft_texts`): it reads the scene depth (`s_depth`,
// soft.wgsl) and shares the drops' hash, shelter test and light constants. One full-screen triangle (`vs_sky`), the first
// draw of the main view's soft pass in a wet race (`Gpu::soft_veil_pipe`), premultiplied alpha.
// The near drops (rain.wgsl) end about 25 m from the camera; from there on the rain is drawn on RAINVEIL_SHELLS upright
// cylinders round the camera, the usual rain-cylinder method. Shell i has the radius RAINVEIL_R0 x RAINVEIL_STEP^i and
// stands for the slab of distance from r / sqrt(STEP) to r x sqrt(STEP), so the slabs join; it shows by the share of its
// slab that lies in front of the scene (the horizontal distance from the depth buffer). The rain in front of a wall or a
// car so grows evenly with its distance and nothing pops when it crosses a shell.
// A shell's pattern: columns round the camera (a whole number, so there is no seam), each with its own fall speed and
// phase, cut along the fall into cells of which a share holds a streak. The columns scroll with the fall (`g.rain[0]`,
// the frame's clock `water_t.x`): the same fall is a fast sweep on a near shell and a slow one on a far shell. They lean
// by the rain's sideways speed relative to the camera (the wind, and a share of the camera's own motion, `g.rain[1]`),
// no more than RAINVEIL_SLANT_MAX so the pattern never folds. (#811) The shells stand round the camera, so their streaks
// cannot stream past a moving car: they fade out with the camera's speed (RAINVEIL_FADE_FROM..TO, a far shell later),
// leaving the fine rain and the wet air to the distance and the moving drops (rain.wgsl) to the streaks; and they slide
// down with a falling camera as the drops do (`g.rain[3].w`), so they never climb the screen. Far shells have finer columns and longer streaks
// [APPROX: a curtain's texture, not single drops], and a share of rain too fine to see as streaks (RAINVEIL_BODY). A streak
// is brightest at its head, as the drops (#811 phase 2, `RAIN_TAIL`).
// Gusts: value noise over the ground, drifting with the wind, thins and thickens each shell (`g.rain[2].y`).
// Light: the drops' sky-lens colour (rain.wgsl `rain_light`) without the lamps and car lights [design choice: their
// loops cost too much per pixel; the near drops carry those glints], fogged at each shell. Under cover a shell is gone
// (`veil_open`). `g.rain[2].x` = the strength (`RAIN_VEIL` x the track's rain intensity).
// Wet air (#774 phase 3) [design choice], behind the shells, from the same depth: the rain's own wash, an even grey with
// the optical depth 3.912 d / visibility (`g.rain[2].z`, Koschmieder: 2 % of the contrast left at the visibility), and a
// low mist whose density falls as exp(-h / H) with the height h over the ground under the camera (`g.rain[2].w` at the
// ground, `g.rain[3]` the ground and 1 / H), integrated along the ray in closed form as if the ground were flat [APPROX:
// a hill above the camera's ground stands out of the mist, a road below it sinks in, at most RAINMIST_SINK]. On the sky
// both take the way up to RAINAIR_TOP over the camera, so they grey the horizon and leave the clouds. Colour: the haze
// colour of the ray, as the fine rain's, with a share of the flash; none where both the camera and the scene are under cover, none
// with the fog switched off. The halos and the lamps' glow are drawn after this pass and keep their light.
// Splashes (#774 phase 4) [design choice], over the rest: on up-facing surfaces (the road, kerbs, car roofs; the normal
// from the depth's screen derivatives) nearer than SPLASH_RANGE. The ground is cut into SPLASH_CELL cells; each cell
// has its own clock and throws one splash per period at a hashed place, a crown that grows out and rises for SPLASH_LIFE
// seconds and breaks into flecks round its rim. A pixel tests the cell its ray hits and the one where the ray passes the
// crowns' middle height (a crown stands up out of the cell behind it in a low view) [APPROX: a crown near a third cell is
// cut]. A crown is its rim (a thin ring at its height: an ellipse in a low view) and a few droplets thrown off over it, each
// measured by the ray's distance from it, so it keeps its width on the screen at any angle. Lit as a
// drop (`rain_light`, with the lamps and car lights: only where a crown is), none under cover; `g.rain[3].z` = the
// strength (`RAIN_SPLASH` x the rain's intensity): the share of the cells that splash, and more than 1 brighter.
// DEBUG `--debug-view rain-veil` (spot_n.y 25): the shells alone, each in its own colour, over the wash (grey) and the
// mist (blue) on black, the splashes white.
// ---------------------------------------------------------------------------------------------

// the shells: how many, the nearest one's radius (m), each next one's radius over the last
const RAINVEIL_SHELLS: i32 = 5;
const RAINVEIL_R0: f32 = 8.0;
const RAINVEIL_STEP: f32 = 1.86;
// the columns round the nearest shell, and each next shell's over the last (finer in the distance)
const RAINVEIL_COLS: f32 = 520.0;
const RAINVEIL_COLS_GROW: f32 = 1.3;
// a streak: its length on the nearest shell (m) and each next shell's over the last; the share of its cell along the
// fall that it fills; its width as a share of its column; the least width on the screen (pixels: a thinner one fades)
const RAINVEIL_LEN: f32 = 0.3;
const RAINVEIL_LEN_GROW: f32 = 1.7;
const RAINVEIL_FILL: f32 = 0.4;
const RAINVEIL_WIDTH: f32 = 0.2;
const RAINVEIL_MIN_PX: f32 = 1.2;
// the share of cells that hold a streak; the slowest column's fall over the fastest's
const RAINVEIL_DENSITY: f32 = 0.5;
const RAINVEIL_SPEED_MIN: f32 = 0.55;
// a streak's opacity at full strength, and the unseen fine rain's on the farthest shell (less on nearer ones, by their radius)
const RAINVEIL_ALPHA: f32 = 0.35;
const RAINVEIL_BODY: f32 = 0.07;
// the fine rain's brightness, times the haze colour of its ray (it scatters the sky's light as mist does; a streak is a
// drop's darker lens picture, RAIN_SKY / RAIN_GROUND)
const RAINVEIL_BODY_LIGHT: f32 = 1.0;
// the lean: the most a streak leans (sideways over down), and the share of the camera's part the farthest shell keeps
const RAINVEIL_SLANT_MAX: f32 = 0.7;
const RAINVEIL_CAM_FAR: f32 = 0.35;
// (#811) the share of the camera's velocity (`g.rain[1]`) in the nearest shell's lean (as #774's `RAIN_CAM_SHARE`)
const RAINVEIL_CAM_SHARE: f32 = 0.5;
// (#811) the streaks fade out between these camera speeds (m/s) on the nearest shell; the farthest one's speeds are
// 1 + RAINVEIL_FADE_FAR times these (far rain moves less across the view) [design choice]
const RAINVEIL_FADE_FROM: f32 = 12.0;
const RAINVEIL_FADE_TO: f32 = 32.0;
const RAINVEIL_FADE_FAR: f32 = 2.0;
// gusts: their size on the ground (m), and how fast they drift, times the drops' own sideways drift
const RAINVEIL_GUST_SIZE: f32 = 28.0;
const RAINVEIL_GUST_SPEED: f32 = 3.0;
// looking steeply up or down the cylinders stretch: no veil below this horizontal share of the ray, all of it from that one
const RAINVEIL_STEEP_MIN: f32 = 0.35;
const RAINVEIL_STEEP_FULL: f32 = 0.65;
// the shelter test is the drops' (a point higher than RAIN_SHELTER_UP over the camera is tested at that height, so a
// roof above the probe bricks still counts) up to this height over the camera (m); from the second one on a point
// counts as open: it is the sky over a tunnel's hill, not the air in a hall [design choice]
const RAINVEIL_ROOF_LOW: f32 = 10.0;
const RAINVEIL_ROOF_HIGH: f32 = 16.0;
// wet air: how high over the camera the sky's ray counts (m: the horizon greys, the clouds stay) [design choice]; the
// wash's and the mist's brightness, times the haze colour; how far (in mist heights) a point below the camera's ground
// can sink into the mist
const RAINAIR_TOP: f32 = 40.0;
const RAINAIR_LIGHT: f32 = 0.85;
const RAINMIST_LIGHT: f32 = 1.15;
const RAINMIST_SINK: f32 = 0.5;
// the share of a lightning flash the wet air takes (the drops' STORM_RAIN; more whites out the picture and hides the bolt)
const RAINAIR_FLASH: f32 = 0.3;
// splashes: how far from the camera (m), fading out from SPLASH_FADE of it; a cell's side (m); the mean time between
// two splashes in a cell and a splash's life (s); a crown's final radius and its highest rise (m); its rim's width as a
// share of its radius and the least on the screen (pixels: a thinner one fades); the flecks round the rim, the droplets
// thrown off over it and their size over the rim's width; its opacity
// and its brightness over a drop's; the surface's up share (normal y) from which it splashes, and all of it from that one
const SPLASH_RANGE: f32 = 25.0;
const SPLASH_FADE: f32 = 0.6;
const SPLASH_CELL: f32 = 0.35;
const SPLASH_PERIOD: f32 = 0.25;
const SPLASH_LIFE: f32 = 0.14;
const SPLASH_RADIUS: f32 = 0.035;
const SPLASH_HEIGHT: f32 = 0.03;
const SPLASH_RIM: f32 = 0.3;
const SPLASH_MIN_PX: f32 = 1.0;
const SPLASH_FLECKS: f32 = 7.0;
const SPLASH_DROPS: i32 = 5;
const SPLASH_DROP: f32 = 0.7;
const SPLASH_ALPHA: f32 = 0.8;
const SPLASH_LIGHT: f32 = 1.8;
const SPLASH_UP_MIN: f32 = 0.6;
const SPLASH_UP_FULL: f32 = 0.85;

// smooth value noise 0..1 over unit cells
fn veil_cell(i: vec2<i32>) -> f32 {
    return f32(rain_hash(u32(i.x) * 0x9e3779b1u ^ rain_hash(u32(i.y) + 0x7f4a7c15u))) * (1.0 / 4294967296.0);
}

fn veil_noise(p: vec2<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * (3.0 - 2.0 * f);
    let i = vec2<i32>(c);
    let a = mix(veil_cell(i), veil_cell(i + vec2<i32>(1, 0)), u.x);
    let b = mix(veil_cell(i + vec2<i32>(0, 1)), veil_cell(i + vec2<i32>(1, 1)), u.x);
    return mix(a, b, u.y);
}

// the gusts at a place on the ground: about 1 on average, 1 -/+ the depth at most
fn veil_gust(xz: vec2<f32>) -> f32 {
    let q = (xz - g.rain[0].xz * (RAINVEIL_GUST_SPEED * g.water_t.x)) / RAINVEIL_GUST_SIZE;
    let n = 0.65 * veil_noise(q) + 0.35 * veil_noise(q * 2.7 + vec2<f32>(17.0, 5.0));
    return 1.0 + clamp(g.rain[2].y, 0.0, 1.0) * (2.0 * n - 1.0);
}

// how open a shell's point is to the rain
fn veil_open(p: vec3<f32>) -> f32 {
    if (!probe_on()) {
        return 1.0;
    }
    return mix(rain_open(p), 1.0, smoothstep(RAINVEIL_ROOF_LOW, RAINVEIL_ROOF_HIGH, p.y - g.cam_pos.y));
}

// how open the air in front of the scene point `p` (normal `n`, towards the camera) is: tested one probe step off the
// surface (#775): the lattice blends the probes behind a tunnel's wall or floor (in the rock, reading the open hill above)
// into the surface itself, so the surface point read open and the wash lit the walls
fn veil_surface_open(p: vec3<f32>, n: vec3<f32>) -> f32 {
    return veil_open(p + n * IRR_STEP);
}

// the wet air's optical depth along `ray` to the scene `dist` away (`hit`, its normal `n`) or to the sky: x the wash, y
// the mist
fn veil_air(ray: vec3<f32>, dist: f32, hit: bool, n: vec3<f32>) -> vec2<f32> {
    if (g.params.w < 0.5 || g.rain[2].z + g.rain[2].w <= 0.0) {
        return vec2<f32>(0.0);
    }
    let clip = g.water_t.w;
    var l = min(dist, clip);
    if (!hit) {
        l = select(clip, min(RAINAIR_TOP / ray.y, clip), ray.y > 1e-3);
    }
    // the mist: the heights over the ground at both ends of the way, in mist heights
    let k = g.rain[3].y;
    let h0 = clamp((g.cam_pos.y - g.rain[3].x) * k, 0.0, 20.0);
    let h1 = clamp(h0 + l * ray.y * k, -RAINMIST_SINK, 20.0);
    let e0 = exp(-h0);
    var mean = e0;
    if (abs(h1 - h0) > 1e-3) {
        mean = (e0 - exp(-h1)) / (h1 - h0);
    }
    // under cover at both ends (a tunnel seen from inside it) there is no rain in the way
    var end = 1.0;
    if (hit && dist <= clip) {
        end = veil_surface_open(g.cam_pos.xyz + ray * l, n);
    } else {
        end = veil_open(g.cam_pos.xyz + ray * l);
    }
    let open = max(veil_open(g.cam_pos.xyz), end);
    return vec2<f32>(g.rain[2].z, g.rain[2].w * mean) * (l * open);
}

// a cell's splash seen along `ray`, on the plane through the scene point `p` with the normal `n`: xyz the crown's foot,
// w its opacity (0: none now). `px` is a pixel's size 1 m away, `dist` the scene's distance along the ray.
fn splash_at(c: vec2<i32>, ray: vec3<f32>, n: vec3<f32>, p: vec3<f32>, dist: f32, px: f32) -> vec4<f32> {
    let hk = rain_h3(rain_hash(u32(c.x) * 0x8da6b343u) ^ rain_hash(u32(c.y) * 0xd8163841u + 0x5bd1e995u));
    // the cell's clock: one splash per period (its own length), its life at the period's start
    let period = SPLASH_PERIOD * (0.7 + 0.6 * hk.x);
    let k = g.water_t.x / period + hk.y;
    let age = fract(k) * period / SPLASH_LIFE;
    if (age >= 1.0) {
        return vec4<f32>(0.0);
    }
    // this splash: x, y its place in the cell, z does it fall (a share of them, by the strength)
    let hs = rain_h3(rain_hash(u32(i32(floor(k))) * 0x27d4eb2du) ^ rain_hash(u32(c.x) * 0x165667b1u ^ u32(c.y)));
    if (hs.z >= g.rain[3].z) {
        return vec4<f32>(0.0);
    }
    let xz = (vec2<f32>(c) + 0.15 + 0.7 * hs.xy) * SPLASH_CELL;
    let foot = vec3<f32>(xz.x, p.y - (n.x * (xz.x - p.x) + n.z * (xz.y - p.z)) / max(n.y, 0.2), xz.y);
    // the crown grows out fast and slows down, its rim rises and sinks
    let sa = sqrt(age);
    let size = 0.6 + 0.8 * hk.z;
    let r = SPLASH_RADIUS * size * sa;
    let top = SPLASH_HEIGHT * size * sin(3.14159 * sa);
    // the rim: where the ray crosses the rim's plane, the nearest point of the rim and the ray's distance from it (so a
    // low view sees a thin ellipse, a view from above a ring)
    let b = dot(ray, n);
    if (b > -0.01) {
        return vec4<f32>(0.0);
    }
    let rim_c = foot + n * top;
    let sh = dot(rim_c - g.cam_pos.xyz, n) / b;
    // behind the scene: the ground (or a car) is in front of it
    if (sh <= 0.0 || sh > dist + 0.02) {
        return vec4<f32>(0.0);
    }
    let x = g.cam_pos.xyz + ray * sh - rim_c;
    let xl = length(x);
    let dir = select(vec3<f32>(0.0), x / xl, xl > 1e-6);
    let near = rim_c + dir * r - g.cam_pos.xyz;
    let width = r * SPLASH_RIM;
    let wd = max(width, SPLASH_MIN_PX * px * sh);
    let q = length(cross(near, ray)) / wd;
    // the rim breaks into flecks round it
    let t1 = normalize(cross(n, vec3<f32>(0.0, 0.0, 1.0)));
    let t2 = cross(n, t1);
    let ang = atan2(dot(x, t2), dot(x, t1));
    let fleck = 0.35 + 0.65 * smoothstep(0.1, 0.9, cos(ang * SPLASH_FLECKS + hk.x * 40.0));
    var a = exp(-q * q) * fleck * (width / wd);
    // the droplets it throws off, outwards and up over the rim
    let dw = max(width * SPLASH_DROP, SPLASH_MIN_PX * px * sh);
    for (var j = 0; j < SPLASH_DROPS; j++) {
        let th = (f32(j) + fract(hk.x * 23.0 + f32(j) * 0.618)) * (6.2831853 / f32(SPLASH_DROPS));
        let dp = foot + (t1 * cos(th) + t2 * sin(th)) * (r * (1.15 + 0.35 * age)) + n * (top * (1.1 + 0.5 * fract(hk.y * 31.0 + f32(j) * 0.37))) - g.cam_pos.xyz;
        let qd = length(cross(dp, ray)) / dw;
        a = max(a, exp(-qd * qd) * (width * SPLASH_DROP / dw));
    }
    return vec4<f32>(foot, a * (1.0 - age) * SPLASH_ALPHA * max(g.rain[3].z, 1.0));
}

// the shells' colours in the debug view, near to far
fn veil_debug(i: i32) -> vec3<f32> {
    switch i {
        case 0: {
            return vec3<f32>(1.0, 0.25, 0.2);
        }
        case 1: {
            return vec3<f32>(1.0, 0.8, 0.2);
        }
        case 2: {
            return vec3<f32>(0.3, 1.0, 0.3);
        }
        case 3: {
            return vec3<f32>(0.2, 0.8, 1.0);
        }
        default: {
            return vec3<f32>(0.6, 0.4, 1.0);
        }
    }
}

@fragment
fn fs_rainveil(i: SkyOut) -> @location(0) vec4<f32> {
    let debug = u32(g.spot_n.y + 0.5) == 25u;
    let strength = g.rain[2].x;
    let ray = sky_dir(i.screen);
    let hlen = length(ray.xz);
    let steep = smoothstep(RAINVEIL_STEEP_MIN, RAINVEIL_STEEP_FULL, hlen);
    // the scene behind the pixel: its horizontal distance (the sky: none)
    let size = vec2<i32>(textureDimensions(s_depth));
    let d = textureLoad(s_depth, clamp(vec2<i32>(i.clip.xy), vec2<i32>(0), size - 1), 0);
    let fwd = -vec3<f32>(g.view[0].z, g.view[1].z, g.view[2].z);
    let hit = d < 1.0;
    var dist = 1e9;
    if (hit) {
        dist = soft_view_z(d) / max(dot(ray, fwd), 1e-3);
    }
    // (#774 phase 4) the scene point and its normal for the splashes, from the depth's screen derivatives (here, before
    // anything branches)
    let wp = g.cam_pos.xyz + ray * min(dist, 1e4);
    var nrm = normalize(cross(dpdx(wp), dpdy(wp)) + vec3<f32>(0.0, 1e-9, 0.0));
    nrm = select(nrm, -nrm, dot(nrm, ray) > 0.0);
    let px = 1.0 / max(g.grass_n.w, 1.0);
    // DEBUG `--debug-view rain-open` (#775, spot_n.y 26): the shelter the wash reads at the scene point (`veil_surface_open`),
    // red covered to green open, blue outside the probe bricks, shaded by its facing
    if (u32(g.spot_n.y + 0.5) == 26u) {
        if (!hit) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        let shade = 0.35 + 0.65 * abs(dot(nrm, ray));
        let a = wp + nrm * IRR_STEP;
        let q = vec3<f32>(a.x, min(a.y, g.cam_pos.y + RAIN_SHELTER_UP), a.z);
        var c = vec3<f32>(0.15, 0.35, 1.0);
        if (probe_on() && local_uvw(q).w > 0.5) {
            c = mix(vec3<f32>(1.0, 0.15, 0.1), vec3<f32>(0.2, 1.0, 0.2), veil_surface_open(wp, nrm));
        }
        return vec4<f32>(out_rgb(c * shade), 1.0);
    }
    var splash = vec4<f32>(0.0);
    let up = smoothstep(SPLASH_UP_MIN, SPLASH_UP_FULL, nrm.y);
    if (g.rain[3].z > 0.0 && hit && dist < SPLASH_RANGE && up > 0.0) {
        let c0 = vec2<i32>(floor(wp.xz / SPLASH_CELL));
        splash = splash_at(c0, ray, nrm, wp, dist, px);
        // the cell where the ray passes the crowns' middle height
        let mid = wp - ray * min(0.5 * SPLASH_HEIGHT / max(-dot(ray, nrm), 0.02), 2.0 * SPLASH_CELL);
        let c1 = vec2<i32>(floor(mid.xz / SPLASH_CELL));
        if (any(c1 != c0)) {
            let s1 = splash_at(c1, ray, nrm, wp, dist, px);
            if (s1.w > splash.w) {
                splash = s1;
            }
        }
        splash.w *= up * (1.0 - smoothstep(SPLASH_FADE * SPLASH_RANGE, SPLASH_RANGE, dist));
        if (splash.w > 0.002) {
            splash.w *= rain_open(splash.xyz + vec3<f32>(0.0, 0.3, 0.0));
        }
    }
    let scene = dist * hlen;
    let half = sqrt(RAINVEIL_STEP);
    let shells = strength > 0.0 && steep > 0.0 && scene > RAINVEIL_R0 / half;
    let air = veil_air(ray, dist, hit, nrm);
    let tau = air.x + air.y;
    if (!debug && !shells && tau <= 1e-4 && splash.w <= 0.002) {
        discard;
    }
    // the light, as a drop's (rain.wgsl `rain_light`), once for the pixel
    var sun = 1.0;
    if (cloud_on()) {
        sun = cloud_lit(g.cam_pos.xyz);
    }
    let toward = max(dot(ray, g.sun_dir.xyz), 0.0);
    let toward4 = toward * toward * toward * toward;
    let env = pow(max(fog_colour(ray), vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
    var lit = env * mix(RAIN_GROUND, RAIN_SKY, 0.5 + 0.5 * ray.y) + g.sun.rgb * (sun * (RAIN_SUN + RAIN_SUN_FWD * toward4 * toward4));
    let flash = STORM_TINT * (STORM_RAIN * g.gain.w);
    lit = lit * RAIN_TINT + flash;
    let lit_body = env * (RAINVEIL_BODY_LIGHT * RAIN_TINT) + flash;

    let h = max(hlen, 1e-3);
    let turn = atan2(ray.x, ray.z) / 6.2831853;
    // the way the angle grows, on the ground
    let tangent = vec2<f32>(ray.z, -ray.x) / h;
    let fall = max(-g.rain[0].y, 0.1);
    let speed = length(g.rain[1].xz);
    var acc = vec3<f32>(0.0);
    var through = 1.0;
    // the wet air, behind the shells
    if (debug) {
        acc = vec3<f32>(0.5) * (1.0 - exp(-air.x)) + vec3<f32>(0.15, 0.45, 1.0) * (1.0 - exp(-air.y));
    } else if (tau > 1e-4) {
        let a = 1.0 - exp(-tau);
        let c = env * ((RAINAIR_LIGHT * air.x + RAINMIST_LIGHT * air.y) / tau) * RAIN_TINT + flash * RAINAIR_FLASH;
        acc = out_rgb(cap(c)) * a;
        through = 1.0 - a;
    }
    for (var s = RAINVEIL_SHELLS - 1; s >= 0 && shells; s--) {
        let fs = f32(s);
        let r = RAINVEIL_R0 * pow(RAINVEIL_STEP, fs);
        let lo = r / half;
        let share = clamp((scene - lo) / (r * half - lo), 0.0, 1.0);
        if (share <= 0.0) {
            continue;
        }
        let t = r / h;
        let p = g.cam_pos.xyz + ray * t;
        let open = veil_open(p);
        if (open <= 0.002) {
            continue;
        }
        let far = fs / f32(RAINVEIL_SHELLS - 1);
        let moving = smoothstep(RAINVEIL_FADE_FROM, RAINVEIL_FADE_TO, speed / (1.0 + RAINVEIL_FADE_FAR * far));
        let cols = floor(RAINVEIL_COLS * pow(RAINVEIL_COLS_GROW, fs));
        let colw = 6.2831853 * r / cols;
        // the lean: the rain's sideways speed past the camera over its fall
        var rel = g.rain[0].xz - g.rain[1].xz * (RAINVEIL_CAM_SHARE * mix(1.0, RAINVEIL_CAM_FAR, far));
        let most = RAINVEIL_SLANT_MAX * fall;
        let rl = length(rel);
        if (rl > most) {
            rel *= most / rl;
        }
        let uc = turn * cols + (p.y - g.cam_pos.y) * dot(rel, tangent) / (fall * colw);
        let cf = floor(uc);
        let n = i32(cols);
        let col = u32(((i32(cf) % n) + n) % n);
        // the column: x its fall, y its phase, z its brightness
        let hc = rain_h3(col * 2654435761u + u32(s) * 0x632be5abu + 17u);
        let len = RAINVEIL_LEN * pow(RAINVEIL_LEN_GROW, fs) * (0.7 + 0.6 * fract(hc.y * 13.0));
        let cell = len / RAINVEIL_FILL;
        let a = (p.y - g.rain[3].w + fall * mix(RAINVEIL_SPEED_MIN, 1.0, hc.x) * g.water_t.x) / cell + hc.y * 64.0;
        let af = floor(a);
        // the streak of this cell: x is there one, y its place across the column, z its width
        let hs = rain_h3((col + u32(s) * 7919u) ^ (u32(i32(af)) * 0x9e3779b1u));
        var streak = 0.0;
        if (hs.x < RAINVEIL_DENSITY && moving < 1.0) {
            let width = colw * RAINVEIL_WIDTH * (0.6 + 0.8 * hs.z);
            let hw = 0.5 * max(width, RAINVEIL_MIN_PX * px * t);
            let x = (uc - cf - (0.5 + 0.6 * (hs.y - 0.5))) * colw / hw;
            let y = (a - af) / RAINVEIL_FILL;
            if (abs(x) < 1.0 && y < 1.0) {
                let ends = smoothstep(0.0, 0.3, y) * smoothstep(0.0, 0.3, 1.0 - y);
                // (#811 phase 2) brightest at the head (y 0, the streak's lower end), as the drops (`RAIN_TAIL`)
                let head = mix(1.0, RAIN_TAIL, y) * (2.0 / (1.0 + RAIN_TAIL));
                streak = (1.0 - x * x) * ends * head * (0.5 * width / hw) * RAINVEIL_ALPHA * (0.5 + 0.5 * hc.z) * (1.0 - moving);
            }
        }
        let body = RAINVEIL_BODY * pow(RAINVEIL_STEP, fs - f32(RAINVEIL_SHELLS - 1));
        let k = veil_gust(p.xz) * share * open * steep;
        if (debug) {
            acc += veil_debug(s) * min((streak + body) * k * 2.5, 1.0);
            continue;
        }
        let alpha = min((streak + body) * k * strength, 0.9);
        let own = (lit * streak + lit_body * body) / max(streak + body, 1e-5);
        let c = select(mix(own, g.fog.rgb, fog_at(p)), fog_remaster(own, p), flag(1024u));
        acc = acc * (1.0 - alpha) + out_rgb(cap(c)) * alpha;
        through *= 1.0 - alpha;
    }
    // the splashes, in front of the rest
    if (splash.w > 0.002) {
        let a = min(splash.w, 0.9);
        if (debug) {
            acc = mix(acc, vec3<f32>(1.0), a);
        } else {
            let c = rain_light(splash.xyz, ray) * SPLASH_LIGHT;
            acc = acc * (1.0 - a) + out_rgb(cap(c)) * a;
            through *= 1.0 - a;
        }
    }
    if (debug) {
        return vec4<f32>(out_rgb(min(acc, vec3<f32>(1.0))), 1.0);
    }
    return vec4<f32>(acc, 1.0 - through);
}
