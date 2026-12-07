// ---------------------------------------------------------------------------------------------
// REMASTER wheel spray drops (#201 phase 4b) [design choice, not in the original; re-notes/09-remaster.md 9.47.3].
// Appended after shader.wgsl and rain.wgsl in the rain module (render.rs `Gpu::rain_gpu`), so it shares `Globals`, the
// light helpers and the fog. The drops are fx.rs `Kind::Drop` particles; render.rs `drop_quads` turns each into the
// streak it crosses in one exposure relative to the camera (two triangles through `vs_spray`: uv.x across the streak in its
// half widths, uv.y head 0 .. tail 1, #767: -cap .. 0 the round head, cap in `layer`; colour alpha the streak's opacity;
// #767 phase 5: `env` the cluster of droplets drawn in it). Drawn after the smoke and mist and before the rain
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
// how far the streak fades from its head (the drop now) to its tail (where it was one exposure ago), and (#767 phase 5) the
// power of that fade: over 1 the opacity sits in the thick front of the teardrop, the narrow tail is faint
const SPRAY_TAIL: f32 = 1.0;
const SPRAY_TAIL_POW: f32 = 1.6;
// (#767) the streak's width at its tail, a share of the head's (a drop's blur narrows behind it, so streaks side by side read
// as a fan, not as bars)
const SPRAY_TAPER: f32 = 0.35;

// (#767 phase 5) every drop is drawn as a cluster of droplets in its quad (`fs_spray`): how many (1 = the drop alone, at most
// 16), how wide they spread across at the end of the drop's life (a share of the quad's room; `SPRAY_CLUSTER_START` of that
// when it leaves the tyre), the longest droplet (a share of the streak; each lies somewhere along it), and the smallest
// droplet's width (a share of the drop's; most are near it)
const SPRAY_CLUSTER: f32 = 8.0;
const SPRAY_CLUSTER_SPREAD: f32 = 1.0;
const SPRAY_CLUSTER_START: f32 = 0.35;
const SPRAY_CLUSTER_LEN: f32 = 0.45;
const SPRAY_CLUSTER_MIN: f32 = 0.3;
// the quad's half width in the streak's half widths (render.rs `DROP_CLUSTER_HALF`, the same number; not a tuning value)
const SPRAY_CLUSTER_HALF: f32 = 10.0;

// (#767 phase 3) the tyre's water sheet (`fs_sheet`): the number of streaks across a strip, a streak's length along the flow
// (m), how much of the sheet is torn open at its end (0 = closed all the way, 1 = only the thickest strands are left)
// and how much the streaks shade the closed sheet
const SHEET_STREAKS: f32 = 5.0;
const SHEET_STRETCH: f32 = 0.3;
const SHEET_BREAK: f32 = 0.75;
const SHEET_SHADE: f32 = 0.8;

// the light on the spray's water (the drops and the sheet) and its fog: the colour before the output's limits
fn spray_lit(i: VsOut) -> vec3<f32> {
    let tint = vec3<f32>(SPRAY_TINT_R, SPRAY_TINT_G, SPRAY_TINT_B);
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
    return select(mix(c, g.fog.rgb, fog_at(i.wpos)), fog_remaster(c, i.wpos), flag(1024u));
}

// REMASTER (#767 phase 5): `vs_remaster` for the spray's drops and sheets, with the vertex's `env` passed on as sent (a drop's
// cluster, render.rs `drop_env`; 0 on the sheets) instead of read as a material tag
@vertex
fn vs_spray(v: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
    var w = v;
    w.env = 0.0;
    var o = remaster_vertex(w, vi);
    o.env = v.env;
    return o;
}

// (#767 phase 5) 0..1 from a whole number (a PCG step)
fn spray_hash(n: u32) -> f32 {
    var h = n * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h) * (1.0 / 4294967295.0);
}

// (#767 phase 5) one teardrop's opacity at (`dx`, `dy`) from its head: `dx` in the drop's half widths, `dy` in streak lengths;
// `h` its half width (drop half widths), `l` its length (streak lengths), `head` the drop's half width in streak lengths
// (the round head's), `px` a pixel in drop half widths. Round and solid at the head, narrowing to `SPRAY_TAPER` and fading
// out to the tail; a part thinner than a pixel is drawn a pixel wide and fainter by as much (no crawling stair steps)
fn teardrop(dx: f32, dy: f32, h: f32, l: f32, head: f32, px: f32) -> f32 {
    let y = dy / max(l, 1e-4);
    if (y > 1.0) {
        return 0.0;
    }
    let along = clamp(y, 0.0, 1.0);
    let w = h * mix(1.0, SPRAY_TAPER, along);
    let we = max(w, 0.5 * px);
    var r2 = (dx * dx) / (we * we);
    if (y < 0.0) {
        let hc = we * head;
        r2 += (dy * dy) / (hc * hc);
    }
    let across = max(1.0 - r2, 0.0);
    return across * across * pow(max(1.0 - SPRAY_TAIL * along, 0.0), SPRAY_TAIL_POW) * (w / we);
}

@fragment
fn fs_spray(i: VsOut) -> @location(0) vec4<f32> {
    // #767: round at the head (uv.y -cap .. 0, cap in `layer`: render.rs `drop_quads`), narrowing to the tail, brightest at
    // the head; #767 phase 5: a cluster of `SPRAY_CLUSTER` such teardrops, the drop itself in the middle, the others each of
    // its own size, length and strength, spread across (wider as the drop ages: the water breaks up) and along its streak
    let px = max(length(vec2<f32>(dpdx(i.uv.x), dpdy(i.uv.x))), 1e-4);
    if (i.color.a < 0.002) {
        discard;
    }
    let head = max(i.layer, 1e-4);
    let pattern = floor(i.env);
    let spent = clamp((i.env - pattern) / 0.9, 0.0, 1.0);
    let spread = (SPRAY_CLUSTER_HALF - 1.5) * SPRAY_CLUSTER_SPREAD * mix(SPRAY_CLUSTER_START, 1.0, spent);
    let base = u32(max(pattern, 0.0)) * 16u;
    let n = u32(clamp(SPRAY_CLUSTER, 1.0, 16.0));
    // (the light the droplets let through, one over the other)
    var clear = 1.0;
    for (var k = 0u; k < n; k++) {
        var x0 = 0.0;
        var y0 = 0.0;
        var h = 1.0;
        var l = 1.0;
        var s = 1.0;
        if (k > 0u) {
            let id = (base + k) * 5u;
            x0 = (spray_hash(id) * 2.0 - 1.0) * spread;
            let size = spray_hash(id + 2u);
            h = mix(SPRAY_CLUSTER_MIN, 1.0, size * size);
            // (the smaller, the shorter; anywhere along the streak)
            l = SPRAY_CLUSTER_LEN * mix(0.4, 1.0, spray_hash(id + 3u)) * mix(0.5, 1.0, size);
            y0 = spray_hash(id + 1u) * (1.0 - l);
            s = mix(0.4, 1.0, spray_hash(id + 4u));
        }
        clear *= 1.0 - s * teardrop(i.uv.x - x0, i.uv.y - y0, h, l, head, px);
    }
    let a = i.color.a * (1.0 - clear);
    if (a < 0.002) {
        discard;
    }
    return vec4<f32>(out_rgb(cap(spray_lit(i))), a);
}

// REMASTER (#767 phase 3) [design choice]: the water sheet that peels off a tyre's tread (render.rs `sheet_quads`: uv.x across
// the strip -1 .. 1, uv.y 0 at the tread .. 1 at its end, `layer` the metres along the flow that scroll back with the
// water, colour alpha the strip's opacity, faded towards its end). Soft at its edges, closed at the tread, streaked along the flow and torn
// into strands towards its end, where the drops take over. Lit as the drops.
@fragment
fn fs_sheet(i: VsOut) -> @location(0) vec4<f32> {
    let u = clamp(i.uv.y, 0.0, 1.0);
    let edge = max(1.0 - i.uv.x * i.uv.x, 0.0);
    // (cheap rejects before the noise and the light)
    let fade = edge * edge;
    if (i.color.a * fade < 0.004) {
        discard;
    }
    let p = vec2<f32>(i.uv.x * (SHEET_STREAKS * 0.5), i.layer / SHEET_STRETCH);
    let n = skid_noise(p) * 0.65 + skid_noise(p * vec2<f32>(2.3, 1.9) + vec2<f32>(11.0, 5.0)) * 0.35;
    // the threshold the streak noise has to pass climbs along the strip: all of it at the tread, the strands at the end
    let cut = mix(-0.25, SHEET_BREAK, u);
    let torn = smoothstep(cut - 0.12, cut + 0.12, n);
    let shape = fade * torn * mix(1.0 - SHEET_SHADE, 1.0, n);
    return vec4<f32>(out_rgb(cap(spray_lit(i))), i.color.a * shape);
}
