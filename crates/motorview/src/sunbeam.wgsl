// ---------------------------------------------------------------------------------------------
// REMASTER sun beams in tunnels (#839) [design choice, not in the original: its track data has no beam faces;
// re-notes/17-fog-rework.md "Sun beams under cover"].
// Appended after rainveil.wgsl in the soft particles module (render.rs `soft_texts`): it reads the scene depth (`s_depth`,
// `soft_view_z`, soft.wgsl), the world sun cascades (group 2, `cs_map`, `cs_u`), the probes' open sky above (`irr_sun`.g)
// and the clouds' shadow. One full-screen triangle (`vs_sky`), the first draw of the main view's soft pass when the camera
// is near a covered place (render.rs `sunbeam_near`, `sunbeam_rows`, `Gpu::sunbeam_pipe`), added.
// Under a roof the air holds dust (none in the open: the probes' open share, `SUNBEAM_OPEN_DUSTY` .. `_CLEAR`), where it
// is also closed in (#848: the probes' sky visibility, `SUNBEAM_ENCLOSED_DUSTY` .. `_CLEAR`; none under a footbridge or an
// overhang); a cover box's Shade setting overrides both. Per pixel the view ray is marched from the camera to the scene (at most the reach)
// and the sun the dust scatters towards the eye is summed where the world's cascades see the sun: slanted beams from each
// opening to its sun patch on the road, dark behind the pillars. Henyey-Greenstein forward scattering with an even share;
// the clouds' shadow and the rain dim it, the fog between the camera and the beams fades it.
// The samples crowd near the camera (t = reach s²) and start at a per-pixel offset (interleaved gradient noise), so a
// long stretch shows grain, not bands.
// Phase 2: the march runs at half size (`fs_sunbeam_half`, a checkerboard of each 2x2 block's nearest and farthest depth),
// two depth-aware blur passes take the grain away (`fs_sunbeam_blur_h` / `_v`, ssao.wgsl `blur`'s weights) and
// `fs_sunbeam_up`, the soft pass's draw, picks per pixel the half-size texels at its own depth (render.rs `SUNBEAM_HALF`;
// off: `fs_sunbeam`, the march at full size, which the debug view keeps).
// ---------------------------------------------------------------------------------------------

// samples along the ray
const SUNBEAM_STEPS: i32 = 24;
// DEBUG (`--wgsl SUNBEAM_DEBUG=1`): the dust (red), the sun (green) and the probes' raw open share above (blue; 2: their
// sky visibility, #848) of the air just in front of each pixel's scene point, added over the scene (subtract a `--sun-beams 0` shot to read them; the
// pass's own gate still decides where it runs); only the full-size march draws it (`--const SUNBEAM_HALF=0`)
const SUNBEAM_DEBUG: f32 = 0.0;
// (phase 2) half-size texels each side of the blur passes
const SUNBEAM_BLUR: i32 = 4;
// (phase 2) depth-aware blur and upsample: a texel counts while its view distance is within this share (+ 5 cm) of the
// pixel's
const SUNBEAM_DEPTH_TOL: f32 = 0.04;
// (phase 2) 1 = the cars' cascade layers cut the beams (0: the world alone, for an A/B)
const SUNBEAM_CARS: f32 = 1.0;
// (phase 2) the view distance the depth-aware passes give the sky
const SUNBEAM_SKY_Z: f32 = 10000.0;

// The share of the sun at `p` that the world lets through: one bilinear compare tap of the sharpest world cascade that
// holds `p` (no PCF: the march averages), 1 past them. Phase 2: times the cars' own layer of the near cascades (shader.wgsl
// `car_cascade`'s, at the layer's bias), so a car at an opening cuts its beam; the car map past them is not read.
fn sunbeam_sun(p: vec3<f32>) -> f32 {
    let cars = SUNBEAM_CARS > 0.5 && cascade_cars();
    for (var k = 0; k < 3; k++) {
        let lp = cs_u.vp[k] * vec4<f32>(p, 1.0);
        let uv = vec2<f32>(lp.x * 0.5 + 0.5, 0.5 - lp.y * 0.5);
        if (all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)) && lp.z > 0.0 && lp.z < 1.0) {
            var vis = textureSampleCompareLevel(cs_map, sh_samp, uv, k, lp.z - cs_u.l[k].z);
            if (cars && k < 2 && f32(k) < cs_u.q.y) {
                vis = vis * textureSampleCompareLevel(cs_map, sh_samp, uv, k + 3, lp.z - cs_u.l[k].z);
            }
            return vis;
        }
    }
    return 1.0;
}

// How dusty the air at `p` is (0..1): 1 under a roof, 0 in the open and outside the probe bricks
fn sunbeam_dust(p: vec3<f32>) -> f32 {
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return 0.0;
    }
    // the open sky straight above (`Probe::open`)
    let open = textureSampleLevel(irr_sun, samp, at.xyz / vec3<f32>(textureDimensions(irr_sun)), 0.0).g;
    var clear = clamp((open - g.sunbeam[1].x) / max(g.sunbeam[1].y - g.sunbeam[1].x, 1e-3), 0.0, 1.0);
    // #848: and closed in: the sky visibility in all directions (the vis SH's constant term, `local_sky`'s), so the air under
    // a footbridge, an overpass or an overhang, roofed but open to the sides, stays clear
    let vis = textureSampleLevel(irr_atlas, samp, at.xyz / vec3<f32>(textureDimensions(irr_atlas)), 0.0).x;
    clear = max(clear, clamp((vis - g.sunbeam[7].x) / max(g.sunbeam[7].y - g.sunbeam[7].x, 1e-3), 0.0, 1.0));
    // REMASTER cover boxes (#649): a box's Shade setting (0 covered, 1 open) over the probes' value
    if (g.cover_n.x > 0.5) {
        clear = cover_mix(p, clear, 1u);
    }
    var dust = (1.0 - clear) * min(g.local.w, 1.0);
    // the track's dust zones (render.rs `DustZone`): the dust times the zone's factor inside, easing back over `sunbeam[1].w`
    let zones = u32(g.sunbeam[1].z + 0.5);
    for (var i = 0u; i < zones; i++) {
        let z = g.sunbeam[2u + i];
        let w = smoothstep(z.w, z.w + g.sunbeam[1].w, distance(p, z.xyz));
        dust = dust * mix(g.sunbeam[6][i], 1.0, w);
    }
    return dust;
}

// The scene behind full-size pixel `px` as a view distance (the sky: `SUNBEAM_SKY_Z`)
fn sunbeam_z(px: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(s_depth));
    let d = textureLoad(s_depth, clamp(px, vec2<i32>(0), size - 1), 0);
    return select(SUNBEAM_SKY_Z, soft_view_z(d), d < 1.0);
}

// The beams' brightness along view ray `ray` up to `t_end` (m), without the sun's colour: the dust-scattered sun summed over
// the march, the phase, the rain and the fog in front. `px` places the noise.
fn sunbeam_march(ray: vec3<f32>, t_end: f32, px: vec2<f32>) -> f32 {
    // interleaved gradient noise, moved on with TAA's frame when the shadow rays have one (`g.fade.y`)
    let q = px + 5.588238 * g.fade.y;
    let jit = fract(52.9829189 * fract(dot(q, vec2<f32>(0.06711056, 0.00583715))));
    let ds = 1.0 / f32(SUNBEAM_STEPS);
    var sum = 0.0;
    var at_t = 0.0;
    for (var k = 0; k < SUNBEAM_STEPS; k++) {
        let s = (f32(k) + jit) * ds;
        let t = t_end * s * s;
        let p = g.cam_pos.xyz + ray * t;
        let dust = sunbeam_dust(p);
        if (dust <= 0.0) {
            continue;
        }
        var lit = sunbeam_sun(p);
        if (cloud_on()) {
            lit = lit * cloud_sun(p);
        }
        // dt = 2 reach s ds
        let w = dust * lit * 2.0 * t_end * s * ds;
        sum += w;
        at_t += w * t;
    }
    if (sum <= 0.0) {
        return 0.0;
    }
    // forward scattering towards the eye (1 looking into the sun) with an even share
    let hg = hg_phase(dot(ray, g.sun_dir.xyz), g.sunbeam[0].z);
    let phase = mix(hg, 1.0, g.sunbeam[0].w);
    var k = g.sunbeam[0].x * sum * phase;
    if (g.storm.w > 0.0) {
        k = k * rain_keep();
    }
    // the fog between the camera and the beams (at their weighted distance)
    if (g.params.w >= 0.5) {
        k = k * (1.0 - fog_amount(g.cam_pos.xyz + ray * (at_t / sum)));
    }
    return k;
}

// The march's end for view ray `ray` at view distance `z` (the reach, or the scene where it is nearer)
fn sunbeam_end(ray: vec3<f32>, z: f32) -> f32 {
    let fwd = -vec3<f32>(g.view[0].z, g.view[1].z, g.view[2].z);
    return min(g.sunbeam[0].y, z / max(dot(ray, fwd), 1e-3));
}

// The beams' light in the target's encoding (`k` from `sunbeam_march`)
fn sunbeam_out(k: f32) -> vec4<f32> {
    let c = lin(g.sun.rgb) * g.sunbeam[8].xyz * k;
    return vec4<f32>(select(pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), c, linear()), 0.0);
}

// The full-size march (`SUNBEAM_HALF` off, and the debug view)
@fragment
fn fs_sunbeam(i: SkyOut) -> @location(0) vec4<f32> {
    let ray = sky_dir(i.screen);
    let t_end = sunbeam_end(ray, sunbeam_z(vec2<i32>(i.clip.xy)));
    if (SUNBEAM_DEBUG > 0.5) {
        let q = g.cam_pos.xyz + ray * max(t_end - 0.3, 0.0);
        var open = 1.0;
        let at = local_uvw(q);
        if (at.w > 0.5) {
            open = textureSampleLevel(irr_sun, samp, at.xyz / vec3<f32>(textureDimensions(irr_sun)), 0.0).g;
            if (SUNBEAM_DEBUG > 1.5) {
                open = textureSampleLevel(irr_atlas, samp, at.xyz / vec3<f32>(textureDimensions(irr_atlas)), 0.0).x;
            }
        }
        return vec4<f32>(sunbeam_dust(q), sunbeam_sun(q), open, 0.0);
    }
    let k = sunbeam_march(ray, t_end, i.clip.xy);
    if (k <= 0.0) {
        discard;
    }
    return sunbeam_out(k);
}

// Phase 2: the march at half size into (brightness, view distance), `SUNBEAM_FORMAT`. The texel's depth is the nearest of
// its 2x2 pixels on one checkerboard colour and the farthest on the other, so both sides of an edge have texels to pick
// from in `fs_sunbeam_up`.
@fragment
fn fs_sunbeam_half(i: SkyOut) -> @location(0) vec2<f32> {
    let h = vec2<i32>(i.clip.xy);
    let a = sunbeam_z(h * 2);
    let b = sunbeam_z(h * 2 + vec2<i32>(1, 0));
    let c = sunbeam_z(h * 2 + vec2<i32>(0, 1));
    let d = sunbeam_z(h * 2 + vec2<i32>(1, 1));
    let z = select(min(min(a, b), min(c, d)), max(max(a, b), max(c, d)), ((h.x + h.y) & 1) == 1);
    let ray = sky_dir(i.screen);
    return vec2<f32>(sunbeam_march(ray, sunbeam_end(ray, z), i.clip.xy), z);
}

// Phase 2: the half-size image the blur passes read and the upsample takes
@group(3) @binding(1) var sb_half: texture_2d<f32>;

// A depth-aware blur of the half-size beams along `dir` (ssao.wgsl `blur`'s weights: a neighbour at another depth does not
// count)
fn sunbeam_blur(frag: vec4<f32>, dir: vec2<i32>) -> vec2<f32> {
    let px = vec2<i32>(frag.xy);
    let hi = vec2<i32>(textureDimensions(sb_half)) - 1;
    let c = textureLoad(sb_half, px, 0).xy;
    var sum = c.x;
    var wsum = 1.0;
    for (var k = 1; k <= SUNBEAM_BLUR; k++) {
        for (var side = 0; side < 2; side++) {
            let o = dir * select(-k, k, side == 1);
            let t = textureLoad(sb_half, clamp(px + o, vec2<i32>(0), hi), 0).xy;
            let w = max(0.0, 1.0 - abs(t.y - c.y) / (SUNBEAM_DEPTH_TOL * c.y + 0.05)) * (1.0 - f32(k) / f32(SUNBEAM_BLUR + 1));
            sum += t.x * w;
            wsum += w;
        }
    }
    return vec2<f32>(sum / wsum, c.y);
}

@fragment
fn fs_sunbeam_blur_h(i: SkyOut) -> @location(0) vec2<f32> {
    return sunbeam_blur(i.clip, vec2<i32>(1, 0));
}

@fragment
fn fs_sunbeam_blur_v(i: SkyOut) -> @location(0) vec2<f32> {
    return sunbeam_blur(i.clip, vec2<i32>(0, 1));
}

// Phase 2: the soft pass's draw: per pixel the four nearest half-size texels, bilinear, each weighted by how near its depth
// is to the pixel's own (`fs_sunbeam_half` has a near and a far one at every edge); where none is near, the nearest in depth
@fragment
fn fs_sunbeam_up(i: SkyOut) -> @location(0) vec4<f32> {
    let z = sunbeam_z(vec2<i32>(i.clip.xy));
    let q = i.clip.xy * 0.5 - 0.5;
    let base = vec2<i32>(floor(q));
    let f = q - floor(q);
    let hi = vec2<i32>(textureDimensions(sb_half)) - 1;
    let tol = SUNBEAM_DEPTH_TOL * z + 0.05;
    var sum = 0.0;
    var wsum = 0.0;
    var best = 1e30;
    var best_k = 0.0;
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            let t = textureLoad(sb_half, clamp(base + vec2<i32>(x, y), vec2<i32>(0), hi), 0).xy;
            let bil = select(1.0 - f.x, f.x, x == 1) * select(1.0 - f.y, f.y, y == 1);
            let dz = abs(t.y - z);
            let w = (bil + 1e-3) * max(0.0, 1.0 - dz / tol);
            sum += t.x * w;
            wsum += w;
            if (dz < best) {
                best = dz;
                best_k = t.x;
            }
        }
    }
    let k = select(best_k, sum / wsum, wsum > 1e-4);
    if (k <= 0.0) {
        discard;
    }
    return sunbeam_out(k);
}
