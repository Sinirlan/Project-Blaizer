// ---------------------------------------------------------------------------------------------
// REMASTER soft particles (#201 phase 4) [design choice; re-notes/09-remaster.md 9.16 "Soft contact"].
// Appended after shader.wgsl (render.rs `Gpu::soft_smoke_pipe`), `DEPTH_TEX` replaced per depth kind as in water.wgsl.
// The main view draws its smoke, dust and rain spray in a pass of its own with the depth attached read-only, so the depth
// can be read here too (group 3): a puff fades out over SOFT_DIST (m) in front of what is behind it (the road, a wall, a
// car) instead of being cut off where it crosses it. The wheels' mist (vertex normal y >= 1, fx.rs `Kind::Spray`) is
// lit by the lamps and the car lights as well, forwards (#767 phase 2). The rain drops are drawn here too (#774 phase 1,
// `fs_rain_soft`; rain.wgsl follows beam.wgsl in this module), and so is the distant rain (#774 phase 2, rainveil.wgsl
// after rain.wgsl: `fs_rainveil` reads `s_depth` and `soft_view_z`).
// ---------------------------------------------------------------------------------------------

@group(3) @binding(0) var s_depth: DEPTH_TEX;

// the depth over which a puff fades out in front of the scene behind it (m)
const SOFT_DIST: f32 = 0.5;
// the spray's brightness in the light of the lamps and the car lights
const SOFT_SPRAY_LIGHT: f32 = 1.0;

// view-space distance of a depth-buffer value (near / far in g.water_t, as water.wgsl `water_view_z`)
fn soft_view_z(d: f32) -> f32 {
    let n = g.water_t.z;
    let f = g.water_t.w;
    return n * f / (f - d * (f - n));
}

@fragment
fn fs_smoke_soft(i: VsOut) -> @location(0) vec4<f32> {
    var dens = 0.0;
    var light = vec3<f32>(0.0);
    if (i.wnormal.y > 0.5) {
        // REMASTER rain (#767 phase 2): the wheels' mist is computed (shader.wgsl `mist_density`); its thin pixels are dropped
        // before the lights. The lamps and car lights take the eye's ray as the normal, so their wrapped N.L (0.35 + 0.65 N.L)
        // is 1 for a light behind the mist (tail lights seen from behind glow in it) and 0.35 for one at the camera: water
        // mist scatters forwards [design choice: one pass over the lights, no lobe per light]
        let fall = mist_fall(i);
        if (mist_thin(fall, i.color.a)) {
            discard;
        }
        dens = mist_density(i, fall);
        let ray = normalize(i.wpos - g.cam_pos.xyz);
        light = mist_light(i) + (dynamic_light(i.wpos, ray, rt_rx_off()) + lamp_light(i.wpos, ray, rt_rx_off())) * SOFT_SPRAY_LIGHT;
    } else {
        dens = smoke_density(i);
        light = smoke_light(i);
    }
    let c = smoke_colour(i, light);
    return vec4<f32>(out_rgb(cap(c)), dens * soft_contact(i.clip, SOFT_DIST) * i.color.a);
}

// how far (0..1) a fragment stands in front of the scene behind it, over `dist` (m)
fn soft_contact(clip: vec4<f32>, dist: f32) -> f32 {
    let size = vec2<i32>(textureDimensions(s_depth));
    let d = textureLoad(s_depth, clamp(vec2<i32>(clip.xy), vec2<i32>(0), size - 1), 0);
    return clamp((soft_view_z(d) - soft_view_z(clip.z)) / dist, 0.0, 1.0);
}

// REMASTER rain drops (#774 phase 1, rain.wgsl is appended to this module): a drop fades out over RAIN_SOFT_DIST in front
// of the road, a wall or a car instead of being cut off where it meets it
const RAIN_SOFT_DIST: f32 = 0.25;

@fragment
fn fs_rain_soft(i: RainOut) -> @location(0) vec4<f32> {
    let c = rain_shape(i);
    return vec4<f32>(c.rgb, c.a * soft_contact(i.clip, RAIN_SOFT_DIST));
}
