// ---------------------------------------------------------------------------------------------
// REMASTER glass curtain walls, screen-space reflections (#626 phase 3; re-notes/09-remaster.md 9.50) [design choice]:
// appended to the water's module (render.rs `water_texts`), so it reads the same group 3 (the scene copy `w_scene`,
// the depth `w_depth`) and its helpers (`water_screen`, `water_floor_z`). The glass triangles are drawn again over
// the opaque scene (`Pass::GlassSsr`: `vs_remaster`, depth LessEqual, no depth write, no blending), right after the
// copy is taken. Each pane's reflected ray (the bowed normal of `glass_pane`) is marched through the depth buffer;
// where it finds the scene, the pane's reflection term changes from the sky / env cube to that scene colour:
//   new = copy + fog slope x pane x fresnel x coat x confidence x (scene - sky)
// so the pane's own colour and the frames stay as `fs_remaster` drew them. Pixels where the ray finds nothing are
// discarded and keep the opaque pass's samples. APPROX: under MSAA the copy is resolved, so a glass edge's covered
// samples take the pixel's mean; the surface limit of HDR (`surface_limit`) is not undone.
// ---------------------------------------------------------------------------------------------

// the march (water.wgsl `water_ssr`'s, without its upward clamp: a wall mirrors the road too): steps, refinement
// halvings, reach (metres), the thickness a hit may lie behind the depth (metres, and times the step), the first
// step off the surface (metres, and per metre of distance), and the confidence under which nothing is drawn
const GLASS_SSR_STEPS: u32 = 28u;
const GLASS_SSR_REFINE: u32 = 5u;
const GLASS_SSR_REACH: f32 = 200.0;
const GLASS_SSR_THICK: f32 = 0.5;
const GLASS_SSR_THICK_STEP: f32 = 1.5;
const GLASS_SSR_START: f32 = 0.3;
const GLASS_SSR_START_DIST: f32 = 0.01;
const GLASS_SSR_MIN: f32 = 0.002;
// distance from the camera (metres) over which the reflections fade out: far glass is a few pixels, where the coarse
// steps only find noise
const GLASS_SSR_FADE: vec2<f32> = vec2<f32>(30.0, 70.0);
// rays that leave the pane this flat (cosine to the face) fade out: they run along the wall and meet its own pixels
const GLASS_SSR_GRAZE: vec2<f32> = vec2<f32>(0.04, 0.15);

// the scene along ray `r` from `p` (`dist` from the camera, on a face `face_n`): rgb gamma like the sky, a how far to
// trust it (faded at the screen's edges, at the end of the reach, for rays heading back to the camera or running along
// the face, and for far glass); 0 = no hit
fn glass_ssr(p: vec3<f32>, r: vec3<f32>, dist: f32, face_n: vec3<f32>) -> vec4<f32> {
    let facing = smoothstep(-0.5, 0.0, dot(r, normalize(p - g.cam_pos.xyz))) * smoothstep(GLASS_SSR_GRAZE.x, GLASS_SSR_GRAZE.y, dot(r, face_n)) * (1.0 - smoothstep(GLASS_SSR_FADE.x, GLASS_SSR_FADE.y, dist));
    if (facing <= 0.0) {
        return vec4<f32>(0.0);
    }
    let size = vec2<f32>(textureDimensions(w_scene));
    var step = GLASS_SSR_START + dist * GLASS_SSR_START_DIST;
    var t = 0.0;
    var prev = 0.0;
    var hit = -1.0;
    for (var i = 0u; i < GLASS_SSR_STEPS; i++) {
        prev = t;
        t += step;
        let s = water_screen(p + r * t);
        if (t > GLASS_SSR_REACH || s.w < 0.0 || s.z >= 1.0 || any(s.xy < vec2<f32>(0.0)) || any(s.xy > vec2<f32>(1.0))) {
            break;
        }
        let behind = s.w - water_floor_z(vec2<i32>(s.xy * size));
        if (behind > 0.0 && behind < max(GLASS_SSR_THICK, GLASS_SSR_THICK_STEP * step)) {
            // (behind the depth at the first step: the wall's own pixels, not something it mirrors)
            hit = select(t, -1.0, i == 0u);
            break;
        }
        step *= SSR_GROWTH;
    }
    if (hit < 0.0) {
        return vec4<f32>(0.0);
    }
    var lo = prev;
    var hi = hit;
    for (var i = 0u; i < GLASS_SSR_REFINE; i++) {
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
    let reach = 1.0 - smoothstep(0.6 * GLASS_SSR_REACH, GLASS_SSR_REACH, hi);
    let c = textureSampleLevel(w_scene, w_clamp, s.xy, 0.0).rgb;
    return vec4<f32>(select(c, pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), linear()), facing * edge * reach);
}

// `d` (the copy, in the target's space) with `delta` added to the colour `fs_remaster` had before its fog (gamma):
// through the fog the way `fog_mix` + `out_rgb` take it (a mix in gamma space, Remaster's mix in linear light, or
// none in a volumetric view, whose volume is applied after this pass)
fn glass_add(d: vec3<f32>, delta: vec3<f32>, world: vec3<f32>, amount: f32) -> vec3<f32> {
    let d_g = select(d, pow(max(d, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), linear());
    if (flag(2048u)) {
        return out_rgb(d_g + delta);
    }
    if (!flag(1024u)) {
        return out_rgb(d_g + delta * (1.0 - amount));
    }
    if (g.params.w < 0.5) {
        return out_rgb(d_g + delta);
    }
    let f = fog_amount(world);
    if (!linear()) {
        return d_g + delta * (1.0 - f);
    }
    // linear light: d = mix(lin(c), fog, f), so lin(c) comes back from d
    let col = fog_colour(normalize(world - g.cam_pos.xyz));
    let c_lin = max((d - col * f) / max(1.0 - f, 1e-3), vec3<f32>(0.0));
    let c_g = pow(c_lin, vec3<f32>(1.0 / GAMMA));
    return d + (lin(c_g + delta) - c_lin) * (1.0 - f);
}

@fragment
fn fs_glass_ssr(i: VsOut) -> @location(0) vec4<f32> {
    // the surface as `fs_remaster` derives it
    let vd = normalize(g.cam_pos.xyz - i.wpos);
    let dp = surf_dp(i);
    let dp_x = dp.x;
    let dp_y = dp.y;
    let wscale = pack_world(i.layer);
    let fn_raw = cross(dp_x, dp_y);
    let fn_w = fn_raw * inverseSqrt(max(dot(fn_raw, fn_raw), 1e-20));
    let face_n = select(-fn_w, fn_w, dot(fn_w, vd) >= 0.0);
    let uv = select(i.uv, world_uv(i.wpos, face_n, wscale), flag(4096u) && wscale.x > 0.0);
    let duv_x = dpdx(uv);
    let duv_y = dpdy(uv);
    let clamps = layer_clamps(i.layer) && !(flag(4096u) && wscale.x > 0.0);
    if (!(i.env > 10.5 && i.env < 11.5)) {
        discard;
    }
    let gp = glass_pane(i.wpos, i.env, i.layer, uv, duv_x, duv_y, dp_x, dp_y, face_n, clamps, vd);
    let k = gp.pane_w * gp.fr;
    // (#694 phase 2: a see-through pane texel is `fs_glass_see`'s, reflections and all)
    if (k < GLASS_SSR_MIN || glass_hole(i.env, gp.pane_w)) {
        discard;
    }
    let m = glass_ssr(i.wpos, reflect(-vd, gp.bn), distance(i.wpos, g.cam_pos.xyz), face_n);
    if (k * m.a < GLASS_SSR_MIN) {
        discard;
    }
    let delta = (k * m.a) * gp.coat_k * (m.rgb - gp.sky);
    let d = textureLoad(w_scene, vec2<i32>(i.clip.xy), 0);
    let fog = select(i.rel.w, fog_at(i.wpos), flag(2u));
    return vec4<f32>(glass_add(d.rgb, delta, i.wpos, fog), d.a);
}

// ---------------------------------------------------------------------------------------------
// REMASTER see-through glass (#694 phase 2; re-notes/09-remaster.md 9.50) [design choice]: a frameless pane (motortex
// `GlassRect`) with `GlassSee` above 0. The opaque pass leaves its pane texels out (shader.wgsl `glass_hole`), so the scene
// copy holds what lies behind them; `fs_glass_depth` writes their depth, then the see-through triangles are drawn here
// (`Pass::GlassSee`: the world's vertex stage with its light split, depth LessEqual, no depth write, no blending) with
// `remaster` itself, so the pane is lit exactly as the opaque glass around it:
//   new = pane (its body x (1 - see), the reflection, the glint, fogged) + copy x tint x see x (1 - fresnel)
// and at Glass = SSR (`g.glass_n.w`) the screen-space reflections on top, as `fs_glass_ssr` adds them. In a frame that
// traces (#739, render.rs `rt_see_pipes`) this module is built on rt.wgsl (group 4), so `remaster` mirrors the traced
// scene and traces the shadows as the opaque glass does, and `glass_n.w` is 0 under RT reflections. APPROX: one layer
// (the nearest pane shows the scene behind every pane); the copy is resolved under MSAA; halos, smoke, the water and
// the wet road's mirror are drawn later and stay hidden behind the pane; the fog volume between the pane and what lies
// behind it is missing; the velocity blur's shadow factor (#690) is that of what lies behind.
// ---------------------------------------------------------------------------------------------

// `own` (this fragment as `remaster` drew it, in the target's space) plus the copy `d` behind it times what the pane lets
// through (`t`, a gamma space factor), added in gamma space like the pane's reflection (so HDR and the 8-bit target show
// the same glass). The copy is fogged for its whole way to the camera and `own` holds the fog up to the pane, so that
// share (the fog a black surface takes here) comes off the copy first: in gamma space as `fog_mix` mixes; for Remaster's
// fog under HDR, mixed in linear light, both come back from under it as in `glass_add`; nothing in a volumetric view.
fn glass_through(own: vec3<f32>, d: vec3<f32>, t: vec3<f32>, world: vec3<f32>, amount: f32) -> vec3<f32> {
    if (linear() && flag(1024u) && !flag(2048u) && g.params.w >= 0.5) {
        let f = fog_amount(world);
        let col = fog_colour(normalize(world - g.cam_pos.xyz)) * f;
        let k = 1.0 / max(1.0 - f, 1e-3);
        let own_g = pow(max((own - col) * k, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
        let d_g = pow(max((d - col) * k, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
        return lin(own_g + t * d_g) * (1.0 - f) + col;
    }
    let fog0 = fog_mix(vec3<f32>(0.0), world, amount);
    let own_g = select(own, pow(max(own, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), linear());
    let d_g = select(d, pow(max(d, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), linear());
    return out_rgb(own_g + t * max(d_g - fog0, vec3<f32>(0.0)));
}

@fragment
fn fs_glass_see(i: VsOut) -> @location(0) vec4<f32> {
    let vd = normalize(g.cam_pos.xyz - i.wpos);
    let dp = surf_dp(i);
    let fn_raw = cross(dp.x, dp.y);
    let fn_w = fn_raw * inverseSqrt(max(dot(fn_raw, fn_raw), 1e-20));
    let face_n = select(-fn_w, fn_w, dot(fn_w, vd) >= 0.0);
    let d = textureLoad(w_scene, vec2<i32>(i.clip.xy), 0);
    // (everything but the hole texels is discarded in there)
    glass_see_pass = true;
    let own = remaster(i);
    let fog = select(i.rel.w, fog_at(i.wpos), flag(2u));
    var c = glass_through(own.rgb, d.rgb, px_see, i.wpos, fog);
    let k = px_pane.pane_w * px_pane.fr;
    if (g.glass_n.w > 0.5 && k >= GLASS_SSR_MIN) {
        let m = glass_ssr(i.wpos, reflect(-vd, px_pane.bn), distance(i.wpos, g.cam_pos.xyz), face_n);
        if (k * m.a >= GLASS_SSR_MIN) {
            c = glass_add(c, (k * m.a) * px_pane.coat_k * (m.rgb - px_pane.sky), i.wpos, fog);
        }
    }
    return vec4<f32>(c, d.a);
}
