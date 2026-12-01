// ---------------------------------------------------------------------------------------------
// REMASTER soft particles (#201 phase 4) [design choice; re-notes/09-remaster.md 9.16 "Soft contact"].
// Appended after shader.wgsl (render.rs `Gpu::soft_smoke_pipe`), `DEPTH_TEX` replaced per depth kind as in water.wgsl.
// The main view draws its smoke, dust and rain spray in a pass of its own with the depth attached read-only, so the depth
// can be read here too (group 3): a puff fades out over SOFT_DIST (m) in front of what is behind it (the road, a wall, a
// car) instead of being cut off where it crosses it. The wheels' spray (vertex normal y = 1, fx.rs `Kind::Spray`) is
// lit by the lamps and the car lights as well, as the rain streaks are.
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
    let dens = smoke_density(i);
    var light = smoke_light(i);
    if (i.wnormal.y > 0.5) {
        let n = normalize(g.cam_pos.xyz - i.wpos);
        light += (dynamic_light(i.wpos, n, rt_rx_off()) + lamp_light(i.wpos, n, rt_rx_off())) * SOFT_SPRAY_LIGHT;
    }
    let c = smoke_colour(i, light);
    let size = vec2<i32>(textureDimensions(s_depth));
    let d = textureLoad(s_depth, clamp(vec2<i32>(i.clip.xy), vec2<i32>(0), size - 1), 0);
    let contact = clamp((soft_view_z(d) - soft_view_z(i.clip.z)) / SOFT_DIST, 0.0, 1.0);
    return vec4<f32>(out_rgb(cap(c)), dens * contact * i.color.a);
}
