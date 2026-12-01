// ---------------------------------------------------------------------------------------------
// REMASTER wheel spray drops (#201 phase 4b) [design choice, not in the original; re-notes/09-remaster.md 9.47.3].
// Appended after shader.wgsl and rain.wgsl in the rain module (render.rs `Gpu::rain_gpu`), so it shares `Globals`, the
// light helpers and the fog. The drops are fx.rs `Kind::Drop` particles; render.rs `drop_quads` turns each into the
// streak it crosses in one exposure relative to the camera (two triangles through `vs_remaster`: uv.x across the streak
// -1 .. 1, uv.y head 0 .. tail 1, colour alpha the streak's opacity). Drawn after the smoke and mist and before the rain
// streaks, depth tested and not written, in the main view of a wet race only. Lit as the rain is (`fs_rain`).
// ---------------------------------------------------------------------------------------------

// how much of the sun a drop catches, and its tint (clear water takes the sky's grey-blue; three numbers so F11 Constants
// moves them with sliders)
const SPRAY_SUN: f32 = 0.35;
const SPRAY_TINT_R: f32 = 0.88;
const SPRAY_TINT_G: f32 = 0.92;
const SPRAY_TINT_B: f32 = 1.0;
// the brightness of the drops in the light of the lamps and the car lights (they scatter it forwards)
const SPRAY_LIGHT_GAIN: f32 = 1.4;
// how far the streak fades from its head (the drop now) to its tail (where it was one exposure ago)
const SPRAY_TAIL: f32 = 0.4;

@fragment
fn fs_spray(i: VsOut) -> @location(0) vec4<f32> {
    let tint = vec3<f32>(SPRAY_TINT_R, SPRAY_TINT_G, SPRAY_TINT_B);
    // soft across, brightest at the head
    let across = 1.0 - i.uv.x * i.uv.x;
    let shape = across * across * (1.0 - SPRAY_TAIL * i.uv.y);
    let n = normalize(g.cam_pos.xyz - i.wpos);
    var sun = 1.0;
    if (cloud_on()) {
        sun = cloud_lit(i.wpos);
    }
    var c = (g.ambient.rgb + g.sun.rgb * (SPRAY_SUN * sun)) * tint;
    if (probe_on()) {
        // REMASTER shelter (#641): lit as where it is, as the smoke (`smoke_light`): a tunnel's spray takes no sun
        // and little sky, the lamps and the car lights below still light it
        let sh = particle_shelter(i.wpos);
        c = (g.ambient.rgb * sh.y + g.sun.rgb * (SPRAY_SUN * sun * sh.x)) * tint;
    }
    c += (dynamic_light(i.wpos, n, rt_rx_off()) + lamp_light(i.wpos, n, rt_rx_off())) * (SPRAY_LIGHT_GAIN * tint);
    // REMASTER (#734, #735): the drop's colour factor (fx.rs DROP_R/G/B) times the rain look's drop brightness, sent as the vertex
    // normal (render.rs `drop_quads`: the vertex colour is limited to 1 and scaled by Brightness), before the fog so far drops
    // still sink into the haze
    c *= i.wnormal;
    c = select(mix(c, g.fog.rgb, fog_at(i.wpos)), fog_remaster(c, i.wpos), flag(1024u));
    return vec4<f32>(out_rgb(cap(c)), i.color.a * shape);
}
