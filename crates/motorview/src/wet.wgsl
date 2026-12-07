// ---------------------------------------------------------------------------------------------
// REMASTER rain (#201 phase 2): the wet road [design choice, not in the original; re-notes/09-remaster.md 9.47].
// Appended after water.wgsl (render.rs `water_texts`), so it shares the water pass's group 3 (the scene copy, its
// depth, the fog volume) and its helpers. The paved world triangles (procgen/road.rs) are drawn again over the road
// by `vs_remaster`, so their depth is the road's own: the cars, walls and tunnels in front keep them out (render.rs
// `Pass::Wet`, z bias as the skid marks). `fs_wet` returns what is added (rgb) and how much of the pixel under it is
// kept (a), for the blend `src + dst * src_alpha`: the road darkens, loses the light it now reflects, and mirrors the
// sky (the HDRI, or the Dynamic capture with its clouds), the scene where the screen-space ray finds it (`wet_ssr`)
// and glints of the sun, the street lamps and the car lights, stretched along the road as wet asphalt does.
// Puddles and streams come from the sim's water map (#744 phase 2, `wet_pool`): puddles mirror sharply, streams run
// along the road edge and down slopes with ripples. `g.weather`: x wet, z intensity, w the rain (mm/h).
// APPROX: the fog already in the pixel is darkened with the road (by the part of the road that shows through it).
// ---------------------------------------------------------------------------------------------

// the share of its own light wet asphalt loses, and a puddle
const WET_DARKEN: f32 = 0.0075;
const WET_PUDDLE_DARKEN: f32 = 0.55;
// the film's and a puddle's roughness, the film's mirror strength and Fresnel at normal incidence are live: render.rs
// `WET_ROUGH`, `WET_PUDDLE_ROUGH`, `WET_SPEC`, `WET_F0` (F11 Constants, Graphics/Rain), read here as `g.wet_look` (#201 phase 4g;
// they were consts here: 0.2 / 0.1 / 0.9 / 0.02, and 0.4 / 0.1 / 0.6 / 0.02 from phase 4f)
// REMASTER rain (#744 phase 2): puddles and streams from the sim's water map (`motor_sim::water`; roadwater.rs, render.rs
// `Gpu::road_water_pass`). The depth of the water is drawn as a puddle from WET_POOL_LO m, a full one from WET_POOL_HI (roadwater.rs
// `pool_ramp` reads both: the front wheels' spray). A map cell is the pixel's when its bed lies within WET_POOL_LAYER m of
// the pixel (another is a deck over the road or the road under one). The map's water fades out over the window's outer
// WET_POOL_EDGE (share of its side).
const WET_POOL_LO: f32 = 0.003;
const WET_POOL_HI: f32 = 0.008;
const WET_POOL_LAYER: f32 = 0.5;
const WET_POOL_EDGE: f32 = 0.08;
// streams: a cell with `acc` m² of road draining through it at `g.weather.w` mm/h runs as strong as acc x rain over the
// ramp WET_STREAM_LO .. WET_STREAM_HI (m² mm/h; heavy rain's 20 mm/h: 75 .. 400 m², about the top 2 % of the road's
// cells), and only where the road slopes (its grade over WET_STREAM_GRADE .. 2 x that: on a flat the water spreads, and the
// flood's paths across it are no streams); a full stream counts WET_STREAM_SHARE as much as a puddle (mirror, roughness, darkening). Its ripples run
// downhill at WET_STREAM_SPEED (m/s), WET_STREAM_WAVE apart (m), tilting the normal by up to WET_STREAM_SLOPE, broken up by
// noise WET_STREAM_PATCH m across that moves with them; they fade out from WET_STREAM_NEAR to WET_STREAM_FAR m.
const WET_STREAM_LO: f32 = 1500.0;
const WET_STREAM_HI: f32 = 8000.0;
const WET_STREAM_GRADE: f32 = 0.006;
const WET_STREAM_SHARE: f32 = 0.4;
const WET_STREAM_SPEED: f32 = 0.8;
const WET_STREAM_WAVE: f32 = 0.15;
const WET_STREAM_SLOPE: f32 = 0.25;
const WET_STREAM_PATCH: f32 = 0.6;
const WET_STREAM_NEAR: f32 = 8.0;
const WET_STREAM_FAR: f32 = 40.0;
// the dome's mip at roughness 1
const WET_SKY_LOD: f32 = 7.0;
// glints: the lobe's width (|l - r| at the film's roughness), its length over its width (the streak along the road), the gains
const WET_GLINT_WIDTH: f32 = 0.02;
const WET_STREAK: f32 = 14.0;
const WET_GLINT_GAIN: f32 = 8.0;
const WET_SUN_GAIN: f32 = 2.0;
// a lamp's or car light's reach in the glints, times its light's range (a linear falloff: a lamp mirrors in the wet road
// well outside its pool of light)
const WET_GLINT_REACH: f32 = 3.0;
// the screen-space ray: steps, refinement, reach (m); skipped where the reflection would add less than WET_SSR_MIN
const WET_SSR_STEPS: u32 = 24u;
const WET_SSR_REFINE: u32 = 4u;
const WET_SSR_REACH: f32 = 150.0;
const WET_SSR_MIN: f32 = 0.01;
// how far behind the depth buffer a step may land and still hit (m, and times the step): thicker than the water's
// (0.5, 1.5), as what stands on a road is mostly solid down to it, so thin beams and bodies are not stepped over
const WET_SSR_THICK: f32 = 2.0;
const WET_SSR_THICK_STEP: f32 = 3.0;
// the rough reflection's vertical smear: taps per side, the spread (screen heights) at roughness 1, and its least
// spread (#201 phase 4e: neighbouring pixels' jittered hits then sample overlapping spans, a smooth mirror, not a grain)
const WET_BLUR_TAPS: i32 = 4;
const WET_BLUR: f32 = 0.06;
const WET_BLUR_MIN: f32 = 0.006;
// how much of a step the ray's start is jittered per pixel (0: none, stairs at thin silhouettes; 1: a fine grain)
const WET_SSR_JITTER: f32 = 1.0;
// the first sample's least distance, in steps (#201 phase 4e): a start jittered to 0 sampled the road point itself and
// took it as a full hit, the dotted mirror (a dark dot wherever the pixel noise was near its top)
const WET_SSR_START: f32 = 0.25;
// a hit within WET_SSR_LIFT_STEPS first steps needs this height over the road's own plane (m, plus WET_SSR_LIFT_DIST per
// metre of distance): lower ones are the road itself (far away, where the depth buffer cannot tell a grazing ray from the
// road under it) and fade out. Later hits are left alone: the road rising beyond a dip mirrors at a grazing height too.
const WET_SSR_LIFT: f32 = 0.08;
const WET_SSR_LIFT_DIST: f32 = 0.004;
const WET_SSR_LIFT_STEPS: f32 = 3.0;
// ripples (#201 phase 3): rings of RAIN drops on the wet road. Three layers of hashed cells (side WET_RIPPLE_CELL, m) each
// hold one ring at a time: it is born at a spot in the cell, spreads to WET_RIPPLE_RADIUS (m) over WET_RIPPLE_LIFE (s)
// fading as it goes, and a new one (maybe) follows. A cell holds a ring with the chance `intensity` x WET_RIPPLE_DENSITY.
// The ring's slope (WET_RIPPLE_SLOPE at its crest) tilts the normal the reflection and the glints are taken from. The thin
// film of a plain road shows them WET_RIPPLE_FILM as strongly as a puddle; they fade out between WET_RIPPLE_NEAR and
// WET_RIPPLE_FAR (m), where a ring is smaller than a pixel.
const WET_RIPPLE_CELL: f32 = 0.5;
const WET_RIPPLE_LIFE: f32 = 1.1;
const WET_RIPPLE_RADIUS: f32 = 0.14;
const WET_RIPPLE_DENSITY: f32 = 0.5;
const WET_RIPPLE_SLOPE: f32 = 1.0;
const WET_RIPPLE_WIDTH: f32 = 0.022;
const WET_RIPPLE_WAVE: f32 = 0.045;
const WET_RIPPLE_FILM: f32 = 0.708;
const WET_RIPPLE_NEAR: f32 = 6.0;
const WET_RIPPLE_FAR: f32 = 26.0;
// tyre tracks (#201 phases 4, 4c): the wheels squeeze the water film (render.rs `Gpu::film_pass`, trail.wgsl `fs_film`; 1 fresh,
// soft towards the edge, refilled over FILM_REFILL), so the stored value tells how far a point is from the track's centre and
// how old it is. Its CORE (the value above WET_FILM_CORE_LO..HI) is squeezed dry: it keeps only (1 - WET_FILM_CUT) of the
// film's mirror, puddle and rings, loses WET_FILM_DRY of the darkening and gains a matt lift, WET_FILM_LIFT times the sky's
// ambient light: a light, dull band in the dark wet road. Its BANK (WET_FILM_BANK_LO..HI, the squeezed water piled up on both
// sides) is a little deeper water, WET_FILM_BANK_DARKEN more darkening. As the film refills the value falls, so the core
// narrows first and the track fades into its bank. The film window fades out over its outer WET_FILM_EDGE (share of its span).
const WET_FILM_CUT: f32 = 0.85;
const WET_FILM_DRY: f32 = 0.55;
const WET_FILM_LIFT: f32 = 0.08;
const WET_FILM_CORE_LO: f32 = 0.35;
const WET_FILM_CORE_HI: f32 = 0.75;
const WET_FILM_BANK_LO: f32 = 0.04;
const WET_FILM_BANK_HI: f32 = 0.25;
const WET_FILM_BANK_DARKEN: f32 = 0.06;
const WET_FILM_EDGE: f32 = 0.06;
// REMASTER ray tracing (#741 phase 2, 09-remaster 9.53.8) [design choice]: with RT reflections on (`RT_REFL_FLAG`, in the
// water module's traced flavour only) the mirror ray is traced instead of marched on screen (`wet_rt`). A hit that is on
// screen and not hidden (its view depth within WET_RT_VIS_TOL m, plus WET_RT_VIS_REL per metre, of the depth buffer's
// there; fading out to twice that) takes its colour from the blurred scene copy as the screen-space mirror did; elsewhere
// (above the frame, behind a car) it is traced, its textures blurred by a cone widened by the roughness times WET_RT_CONE
// (rad: about the copy's smear, 2 x WET_BLUR of a 60-degree frame).
const WET_RT_VIS_TOL: f32 = 0.25;
const WET_RT_VIS_REL: f32 = 0.01;
const WET_RT_CONE: f32 = 0.12;
// DEBUG views instead of the wet look: 1 the screen-space hits (red..green by trust, blue a miss), 2 the mirror's
// strength (Fresnel x spec, grey), 3 the colour mirrored (sky or scene), 4 the puddle mask, 5 how much of the road shows
// through the fog, 6 the traced mirror's source (green the screen copy, red traced, blue a miss, black not traced),
// 7 the water map (#744 phase 2: blue the depth, 1 at 2 cm; green the stream drawn; a dim red a road cell of the window)
const WET_DEBUG: f32 = 0.0;

@group(3) @binding(6) var w_film: texture_2d<f32>;
// REMASTER rain (#744 phase 2): the water map's window (`roadwater::Window`: per cell the bed's f32 bits, the basin word,
// the flow word) and each basin's water level (game y)
@group(3) @binding(7) var<storage, read> w_cells: array<u32>;
@group(3) @binding(8) var<storage, read> w_levels: array<f32>;
// roadwater.rs `EMPTY`, `DRY`, `RIM`
const ROADWATER_EMPTY: u32 = 0xffffffffu;
const ROADWATER_DRY: u32 = 0xfffffffeu;
const ROADWATER_RIM: u32 = 0x80000000u;

// how freshly a tyre squeezed the film at `p` (0..1; 0 outside the film window)
fn wet_film(p: vec3<f32>) -> f32 {
    if (g.film.z <= 0.0) {
        return 0.0;
    }
    let uv = (p.xz - g.film.xy) * g.film.zw;
    let edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    if (edge <= 0.0) {
        return 0.0;
    }
    return textureSampleLevel(w_film, w_clamp, uv, 0.0).r * smoothstep(0.0, WET_FILM_EDGE, edge);
}

fn wet_hash(c: vec2<f32>) -> f32 {
    return fract(sin(dot(c, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// REMASTER rain (#656): the puddle noise's lattice value of the whole cell `c` (0..1), an integer hash (pcg2d, Jarzynski
// and Olano 2020) that every GPU and the CPU (`motor_sim::water::hash_cell`: the water map's micro-relief, #744) compute alike: `wet_hash`'s
// sin(x) differs between drivers at large x, so the spray could not find the puddles drawn
fn wet_hash_cell(c: vec2<f32>) -> f32 {
    var v = bitcast<vec2<u32>>(vec2<i32>(c));
    v = v * 1664525u + 1013904223u;
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    return f32(v.x >> 8u) / 16777216.0;
}

fn wet_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = wet_hash_cell(i);
    let b = wet_hash_cell(i + vec2<f32>(1.0, 0.0));
    let c = wet_hash_cell(i + vec2<f32>(0.0, 1.0));
    let d = wet_hash_cell(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// REMASTER rain (#744 phase 2): the water of the sim's map at `p` (view space): x its depth (m; below 0 on the bank
// beside a puddle), y how strong a stream runs there (0..1), zw the way it runs (view xz, not normalised), each faded
// out at the window's edge. All 0 off the map, on another layer and without map water (`g.road_water.w` 0).
fn wet_pool(p: vec3<f32>) -> vec4<f32> {
    let rw = g.road_water;
    if (rw.w <= 0.0) {
        return vec4<f32>(0.0);
    }
    let n = u32(rw.w + 0.5);
    let side = f32(n) - 1.0;
    // the cell coordinates, from the cells' centres (game x, z: view z negated)
    let q = (vec2<f32>(p.x, -p.z) - rw.xy) * rw.z - 0.5;
    let fade = smoothstep(0.0, WET_POOL_EDGE, min(min(q.x, q.y), min(side - q.x, side - q.y)) / side);
    if (fade <= 0.0) {
        return vec4<f32>(0.0);
    }
    let base = vec2<u32>(floor(q));
    let t = fract(q);
    var depth = 0.0;
    var dw = 0.0;
    var acc = 0.0;
    var aw = 0.0;
    var dir = vec2<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<u32>(k & 1u, k >> 1u);
        let c = base + o;
        let wgt = select(1.0 - t.x, t.x, o.x == 1u) * select(1.0 - t.y, t.y, o.y == 1u);
        let i = (c.y * n + c.x) * 3u;
        let b = w_cells[i + 1u];
        if (b == ROADWATER_EMPTY) {
            continue;
        }
        let bed = bitcast<f32>(w_cells[i]);
        if (abs(p.y - bed) > WET_POOL_LAYER) {
            continue;
        }
        // the flow: its direction two i8 (game x, z), the road draining through it in quarter m²
        let f = w_cells[i + 2u];
        acc += f32(f >> 16u) * 0.25 * wgt;
        aw += wgt;
        dir += vec2<f32>(f32(bitcast<i32>(f << 24u) >> 24u), -f32(bitcast<i32>(f << 16u) >> 24u)) * wgt;
        if (b != ROADWATER_DRY) {
            var d = w_levels[b & ~ROADWATER_RIM] - bed;
            if ((b & ROADWATER_RIM) != 0u) {
                d = min(d, 0.0);
            }
            depth += d * wgt;
            dw += wgt;
        }
    }
    if (aw <= 0.0) {
        return vec4<f32>(0.0);
    }
    // (cells off the road or on another layer left out: a puddle against a wall keeps its depth up to the wall)
    let d = select(0.0, depth / dw, dw > 0.0);
    let stream = smoothstep(WET_STREAM_LO, WET_STREAM_HI, (acc / aw) * max(g.weather.w, 0.0));
    return vec4<f32>(d * fade, stream * fade, dir / 127.0);
}

// REMASTER rain (#744 phase 2): the slope (view x, z) the ripples of a stream running along `dir` give the ground at `p`
// (xz, m) at `t` (s): bands across the flow moving downhill, broken up by noise that moves with them; peak 1
fn wet_flow_ripples(p: vec2<f32>, dir: vec2<f32>, t: f32) -> vec2<f32> {
    let l = length(dir);
    if (l < 0.1) {
        return vec2<f32>(0.0);
    }
    let d = dir / l;
    let along = dot(p, d) - WET_STREAM_SPEED * t;
    let across = dot(p, vec2<f32>(-d.y, d.x));
    let blot = wet_noise(vec2<f32>(across, along * 0.4) / WET_STREAM_PATCH);
    let k = 6.2831853 / WET_STREAM_WAVE;
    return d * (cos(k * along + 6.2831853 * blot) * smoothstep(0.25, 0.75, blot));
}

// the slope (x, z) the rings of the rain give the ground at `p` (xz, m) at `t` (s); `intensity` 0..1
fn wet_ripples(p: vec2<f32>, t: f32, intensity: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    let chance = clamp(intensity * WET_RIPPLE_DENSITY, 0.0, 1.0);
    let k = 6.2831853 / WET_RIPPLE_WAVE;
    for (var l = 0; l < 3; l++) {
        let fl = f32(l);
        let q = p / WET_RIPPLE_CELL + vec2<f32>(0.37, 0.61) * fl;
        let c = floor(q);
        let tt = t / WET_RIPPLE_LIFE + wet_hash(c + vec2<f32>(fl * 17.0, 3.0));
        let n = floor(tt);
        let u = tt - n;
        // this ring's own draws: whether the cell has one, and where
        let seed = c + vec2<f32>(n * 1.7 + fl * 5.3, n * 0.9 - fl * 2.1);
        if (wet_hash(seed) < chance) {
            let ctr = vec2<f32>(0.3) + 0.4 * vec2<f32>(wet_hash(seed + vec2<f32>(11.0, 5.0)), wet_hash(seed + vec2<f32>(3.0, 19.0)));
            let d = (q - c - ctr) * WET_RIPPLE_CELL;
            let r = length(d);
            let x = r - u * WET_RIPPLE_RADIUS;
            let e = exp(-(x * x) / (WET_RIPPLE_WIDTH * WET_RIPPLE_WIDTH));
            // the wave's slope, its peak 1: d/dx of exp(-(x/w)^2) sin(kx), over k
            let shape = e * (cos(k * x) - 2.0 * x / (WET_RIPPLE_WIDTH * WET_RIPPLE_WIDTH * k) * sin(k * x));
            let fade = (1.0 - u) * (1.0 - u);
            slope += d / max(r, 1e-4) * (shape * fade * WET_RIPPLE_SLOPE);
        }
    }
    return slope;
}

// the screen-space reflection (water.wgsl `water_ssr`'s march, fewer steps, its start jittered per pixel by `jit` 0..1
// so neighbouring rows do not step together into stairs): xy the hit's screen uv, z how far to trust it (0 = no hit)
fn wet_ssr(p: vec3<f32>, n: vec3<f32>, r_in: vec3<f32>, dist: f32, jit: f32) -> vec3<f32> {
    let r = normalize(vec3<f32>(r_in.x, max(r_in.y, 0.01), r_in.z));
    let facing = smoothstep(-0.5, 0.0, dot(r, normalize(p - g.cam_pos.xyz)));
    if (facing <= 0.0) {
        return vec3<f32>(0.0);
    }
    let size = vec2<f32>(textureDimensions(w_scene));
    var step = 0.4 + dist * 0.02;
    let step0 = step;
    var t = step * (jit - 1.0 + WET_SSR_START);
    var prev = 0.0;
    var hit = -1.0;
    // a step landing near the thickness limit is half a hit (the edge fades instead of switching)
    var soft = 1.0;
    for (var i = 0u; i < WET_SSR_STEPS; i++) {
        prev = max(t, 0.0);
        t += step;
        let s = water_screen(p + r * t);
        if (t > WET_SSR_REACH || s.w < 0.0 || s.z >= 1.0 || any(s.xy < vec2<f32>(0.0)) || any(s.xy > vec2<f32>(1.0))) {
            break;
        }
        let behind = s.w - water_floor_z(vec2<i32>(s.xy * size));
        let thick = max(WET_SSR_THICK, WET_SSR_THICK_STEP * step);
        if (behind > 0.0 && behind < thick) {
            hit = t;
            soft = 1.0 - smoothstep(0.4 * thick, thick, behind);
            break;
        }
        step *= SSR_GROWTH;
    }
    if (hit < 0.0) {
        return vec3<f32>(0.0);
    }
    var lo = prev;
    var hi = hit;
    for (var i = 0u; i < WET_SSR_REFINE; i++) {
        let m = (lo + hi) * 0.5;
        let s = water_screen(p + r * m);
        if (s.w > water_floor_z(vec2<i32>(s.xy * size))) {
            hi = m;
        } else {
            lo = m;
        }
    }
    let s = water_screen(p + r * hi);
    let e = min(s.xy, 1.0 - s.xy);
    let edge = smoothstep(0.0, 0.08, min(e.x, e.y));
    let reach = 1.0 - smoothstep(0.6 * WET_SSR_REACH, WET_SSR_REACH, hi);
    let lift_min = WET_SSR_LIFT + WET_SSR_LIFT_DIST * dist;
    let lift = select(smoothstep(lift_min, 2.0 * lift_min, hi * dot(r, n)), 1.0, hi >= WET_SSR_LIFT_STEPS * step0);
    return vec3<f32>(s.xy, facing * edge * reach * soft * lift);
}

// the scene copy at `uv`, smeared vertically by `spread` (screen heights), gamma like the sky
fn wet_scene(uv: vec2<f32>, spread: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var k = -WET_BLUR_TAPS; k <= WET_BLUR_TAPS; k++) {
        let q = vec2<f32>(uv.x, clamp(uv.y + f32(k) * spread / f32(WET_BLUR_TAPS), 0.0, 1.0));
        sum += textureSampleLevel(w_scene, w_clamp, q, 0.0).rgb;
    }
    let c = sum / f32(2 * WET_BLUR_TAPS + 1);
    return select(c, pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), linear());
}

// REMASTER ray tracing (#741 phase 2): the hybrid mirror of the ray `r_in` from the road at `p` (normal `n`, `cone` the
// pixel's ray cone, `rough` the film's or puddle's roughness): xyz the colour (gamma, like the sky), w the share taken
// from the screen copy, -1 a miss (xyz is then `sky`). No `rt_lamps`: the glints draw the lamps. APPROX: a reflected road
// is shaded dry (the traced world has no wet look); the water and the wet road's own decal are not in the acceleration
// structure; the copy's part mirrors what is drawn there (a car's glass, its fog) and the traced part `rt_hit_colour`'s
// approximations, so a thing half hidden can differ in tone across the hiding edge.
fn wet_rt(p: vec3<f32>, n: vec3<f32>, r_in: vec3<f32>, cone: vec2<f32>, rough: f32, sky: vec3<f32>) -> vec4<f32> {
    // (the rippled ray kept off the road, as `wet_ssr` keeps it above the horizon)
    let r = normalize(r_in + n * max(0.01 - dot(r_in, n), 0.0));
    let o = p + n * RT_REFL_BIAS;
    let h = rt_trace(o, r, 0.0, RT_REFL_FAR * g.rt_tune.y, RT_ALL, RT_FLAG_NONE, cone);
    if (!h.hit) {
        return vec4<f32>(sky, -1.0);
    }
    let hp = o + r * h.t;
    var vis = 0.0;
    var uv = vec2<f32>(0.0);
    if (g.water_t.y > 1.5) {
        let s = water_screen(hp);
        if (s.w > 0.0 && s.z < 1.0 && all(s.xy >= vec2<f32>(0.0)) && all(s.xy <= vec2<f32>(1.0))) {
            let size = vec2<f32>(textureDimensions(w_scene));
            let tol = WET_RT_VIS_TOL + WET_RT_VIS_REL * s.w;
            let off = abs(s.w - water_floor_z(vec2<i32>(s.xy * size)));
            let e = min(s.xy, 1.0 - s.xy);
            // (the screen-edge fade of `wet_ssr`: no seam where the copy ends)
            vis = smoothstep(0.0, 0.08, min(e.x, e.y)) * (1.0 - smoothstep(tol, 2.0 * tol, off));
            uv = s.xy;
        }
    }
    var c = vec3<f32>(0.0);
    if (vis > 0.0) {
        c += wet_scene(uv, max(rough * WET_BLUR, WET_BLUR_MIN)) * vis;
    }
    if (vis < 1.0) {
        c += rt_hit_colour(h, o, r, vec2<f32>(cone.x, cone.y + rough * WET_RT_CONE)) * (1.0 - vis);
    }
    return vec4<f32>(c, vis);
}

// a glint's lobe: the light's direction `l` off the mirror ray `r` (unit vectors; e1, e2 span the plane across `r`),
// narrow across (`e1`), long along the road (`e2`, in the plane of incidence); nothing from the far side of `r`
fn wet_lobe(l: vec3<f32>, r: vec3<f32>, e1: vec3<f32>, e2: vec3<f32>, w: f32) -> f32 {
    let a = dot(l, e1) / w;
    let b = dot(l, e2) / (w * WET_STREAK);
    return exp(-(a * a + b * b)) * smoothstep(0.0, 0.2, dot(l, r));
}

// the glints of the street lamps, the car lights and the dynamic lights at `p` (gamma-space light, like theirs)
fn wet_glints(p: vec3<f32>, r: vec3<f32>, e1: vec3<f32>, e2: vec3<f32>, w: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let lamps = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < lamps; i++) {
        let a = g.lamps[2u * i];
        let d = a.xyz - p;
        let dist = length(d);
        let range = a.w * WET_GLINT_REACH;
        if (dist < range && dist > 1e-3) {
            let l = d / dist;
            // `l` points at the lamp, the cone from the lamp (#687 aimed lamps)
            let cone = lamp_cone(i, -l);
            let f = 1.0 - dist / range;
            sum += g.lamps[2u * i + 1u].rgb * cone * f * wet_lobe(l, r, e1, e2, w);
        }
    }
    let spots = u32(g.spot_n.x + 0.5);
    for (var i = 0u; i < spots; i++) {
        let a = g.spots[4u * i];
        let d = p - a.xyz;
        let dist = length(d);
        let range = a.w * WET_GLINT_REACH;
        if (dist < range && dist > 1e-3) {
            let l = d / dist;
            let axis = g.spots[4u * i + 2u].xyz;
            let z = dot(l, axis);
            if (z > 0.1) {
                let up = g.spots[4u * i + 3u].xyz;
                let c = g.spots[4u * i + 1u];
                let cone = select(headlight(dot(l, cross(axis, up)) / z, dot(l, up) / z), smoothstep(0.1, 0.6, z), c.w > 0.5);
                let f = 1.0 - dist / range;
                sum += c.rgb * cone * f * wet_lobe(-l, r, e1, e2, w);
            }
        }
    }
    let count = u32(g.env.z + 0.5);
    for (var i = 0u; i < count; i++) {
        let a = g.lights[2u * i];
        let d = a.xyz - p;
        let dist = length(d);
        let range = a.w * WET_GLINT_REACH;
        if (dist < range && dist > 1e-3) {
            let f = 1.0 - dist / range;
            sum += g.lights[2u * i + 1u].rgb * f * wet_lobe(d / dist, r, e1, e2, w);
        }
    }
    return sum;
}

@fragment
fn fs_wet(i: VsOut) -> @location(0) vec4<f32> {
    var wet = clamp(g.weather.x, 0.0, 1.0);
    if (wet <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let p = i.wpos;
    var n = normalize(i.wnormal);
    n = select(n, -n, n.y < 0.0);
    let v = normalize(g.cam_pos.xyz - p);
    // REMASTER ray tracing (#741 phase 2): the pixel's ray cone after the mirror (`wet_rt`), from the unrippled ray, here
    // before the shelter's return, in uniform control flow
    let rt_cone = vec2<f32>(length(fwidth(p)), length(fwidth(reflect(-v, n))));
    // REMASTER shelter (#641): under a roof or in a tunnel the road stays dry (all of the look below scales with
    // `wet`: the darkening, the mirror, puddles, ripples, glints and the film's lift), fading at the mouth over the
    // probes' 2 m step
    if (probe_on()) {
        wet = wet * local_open(p + n * 0.5);
        if (wet <= 0.002) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }
    let dist = distance(p, g.cam_pos.xyz);
    // what the tyres left of the film (a track mirrors and ripples less, its puddle is pushed aside)
    let film = wet_film(p);
    let core = smoothstep(WET_FILM_CORE_LO, WET_FILM_CORE_HI, film);
    let bank = smoothstep(WET_FILM_BANK_LO, WET_FILM_BANK_HI, film) * (1.0 - core);
    let soak = 1.0 - WET_FILM_CUT * core;
    // REMASTER rain (#744 phase 2): the water of the sim's map: puddles by its depth, streams where much road drains
    let pool = wet_pool(p);
    let stream = pool.y * soak * smoothstep(WET_STREAM_GRADE, 2.0 * WET_STREAM_GRADE, sqrt(max(1.0 - n.y * n.y, 0.0)));
    let puddle = max(smoothstep(WET_POOL_LO, WET_POOL_HI, pool.x) * soak, stream * WET_STREAM_SHARE);
    // the rings of the rain tilt the normal the mirror ray is taken from (flat ground, within reach)
    var nr = n;
    if (g.weather.z > 0.0 && n.y > 0.8) {
        let near = 1.0 - smoothstep(WET_RIPPLE_NEAR, WET_RIPPLE_FAR, dist);
        if (near > 0.0) {
            let rip = wet_ripples(p.xz, g.water_t.x, g.weather.z) * (near * wet * soak * mix(WET_RIPPLE_FILM, 1.0, puddle));
            nr = normalize(n + vec3<f32>(rip.x, 0.0, rip.y));
        }
    }
    // a stream's ripples running downhill
    if (stream > 0.0 && n.y > 0.8) {
        let near = 1.0 - smoothstep(WET_STREAM_NEAR, WET_STREAM_FAR, dist);
        if (near > 0.0) {
            let fl = wet_flow_ripples(p.xz, pool.zw, g.water_t.x) * (WET_STREAM_SLOPE * near * wet * stream);
            nr = normalize(nr + vec3<f32>(fl.x, 0.0, fl.y));
        }
    }
    let r = reflect(-v, nr);
    let rough = mix(g.wet_look.x, g.wet_look.y, puddle);
    let spec = mix(g.wet_look.z, 1.0, puddle) * wet * soak;
    // Schlick with roughness (Lagarde): a rough film reflects less at grazing angles
    let ndv = clamp(dot(nr, v), 0.0, 1.0);
    let f0 = g.wet_look.w;
    let fres = f0 + (max(1.0 - rough, f0) - f0) * pow(1.0 - ndv, 5.0);
    let mirror = fres * spec;
    // the sky by the mirror ray, blurred by the roughness (the track's gradient without a dome)
    var refl = mix(g.sky_bottom.rgb, g.sky_top.rgb, smoothstep(0.0, 0.7, max(r.y, 0.0)));
    if (g.fog3.z > 0.0) {
        refl = dome_gamma(dome_radiance(r, rough * WET_SKY_LOD));
    }
    refl = fog_sky_dir(refl, r);
    // the scene where the ray finds it (only the views with the copy, and where it shows)
    if (WET_DEBUG > 1.5 && WET_DEBUG < 2.5) {
        return vec4<f32>(vec3<f32>(mirror), 0.0);
    }
    if (WET_DEBUG > 3.5 && WET_DEBUG < 4.5) {
        return vec4<f32>(vec3<f32>(puddle), 0.0);
    }
    if (WET_DEBUG > 6.5) {
        return vec4<f32>(select(0.0, 0.05, length(pool.zw) > 0.0), stream, clamp(pool.x / 0.02, 0.0, 1.0), 0.0);
    }
    let traced = flag(RT_REFL_FLAG) && rt_available();
    if (traced && mirror > WET_SSR_MIN) {
        // REMASTER ray tracing (#741 phase 2): the traced mirror, the screen copy where its hit shows (`wet_rt`)
        let m = wet_rt(p, n, r, rt_cone, rough, refl);
        if (WET_DEBUG > 5.5) {
            return vec4<f32>(select(vec3<f32>(1.0 - m.w, m.w, 0.0), vec3<f32>(0.0, 0.0, 1.0), m.w < 0.0), 0.0);
        }
        refl = m.rgb;
    } else if (WET_DEBUG > 5.5) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    } else if (g.water_t.y > 1.5 && mirror > WET_SSR_MIN) {
        // interleaved gradient noise (Jimenez 2014) of the pixel
        let jit = 1.0 - WET_SSR_JITTER * fract(52.9829189 * fract(dot(i.clip.xy, vec2<f32>(0.06711056, 0.00583715))));
        let h = wet_ssr(p, n, r, dist, jit);
        if (WET_DEBUG > 0.5 && WET_DEBUG < 1.5) {
            let hp = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(h.z, 1.0 - h.z, 0.0), h.z > 0.0);
            return vec4<f32>(hp, 0.0);
        }
        if (h.z > 0.0) {
            refl = mix(refl, wet_scene(h.xy, max(rough * WET_BLUR, WET_BLUR_MIN)), h.z);
        }
    }
    if (WET_DEBUG > 2.5 && WET_DEBUG < 3.5) {
        return vec4<f32>(out_rgb(cap(refl)), 0.0);
    }
    // glints, stretched along the road: e1 across the mirror ray, e2 in the plane of incidence
    let c = cross(r, n);
    let e1 = select(vec3<f32>(1.0, 0.0, 0.0), normalize(c), dot(c, c) > 1e-8);
    let e2 = normalize(cross(e1, r));
    let w = WET_GLINT_WIDTH * max(rough / max(g.wet_look.x, 0.02), 0.15);
    var sun_rgb = g.sun.rgb;
    if (cloud_on()) {
        sun_rgb = sun_rgb * cloud_lit(p);
    }
    var glints = sun_rgb * WET_SUN_GAIN * wet_lobe(normalize(g.sun_dir.xyz), r, e1, e2, w) * step(0.0, g.sun_dir.y);
    glints += wet_glints(p, r, e1, e2, w) * WET_GLINT_GAIN;
    var add = refl * mirror + glints * fres * spec;
    // a squeezed-dry track is matt: it takes the sky's ambient light as a plain road does
    if (core > 0.0) {
        add += sky_ambient(vec3<f32>(0.0, 1.0, 0.0)) * (WET_FILM_LIFT * core * wet);
    }
    // what stays of the road under it: darker when wet (more in a puddle), less of it where it mirrors
    let k = (1.0 - wet * (1.0 - WET_FILM_DRY * core) * (mix(WET_DARKEN, WET_PUDDLE_DARKEN, puddle) + WET_FILM_BANK_DARKEN * bank)) * (1.0 - mirror);
    // how much of the road shows through the fog
    var keep = 1.0;
    if (flag(2048u)) {
        // volumetric (as `fs_water`): the volume's transmittance up to the road, times the distance ramp's
        let zs = water_view_z(i.clip.z);
        let uv = i.clip.xy / vec2<f32>(textureDimensions(w_depth));
        let s = clamp(log(zs / VOL_NEAR) / log(g.fog3.w / VOL_NEAR), 0.0, 1.0) * VOL_SLICES;
        let tex = textureSampleLevel(w_fog, w_clamp, vec3<f32>(uv, max(s - 0.5, 0.0) / VOL_SLICES), 0.0);
        let vol = mix(vec4<f32>(0.0, 0.0, 0.0, 1.0), tex, clamp(s, 0.0, 1.0));
        keep = vol.a * (1.0 - fog_ramp(dist));
    } else if (g.params.w > 0.5) {
        // Remaster fog, or the Classic distance fog (`fs_remaster`'s amount)
        keep = 1.0 - select(fog_at(p), fog_amount(p), flag(1024u));
    }
    if (WET_DEBUG > 4.5 && WET_DEBUG < 5.5) {
        return vec4<f32>(vec3<f32>(keep), 0.0);
    }
    let k_out = select(k, pow(k, GAMMA), linear());
    return vec4<f32>(out_rgb(cap(add)) * keep, 1.0 - keep * (1.0 - k_out));
}
