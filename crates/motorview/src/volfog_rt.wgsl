// REMASTER traced fog lights (#743, re-notes/17-fog-rework.md "Traced lamp and headlight beams", 09-remaster.md 9.53.7)
// [design choice, not in the original]: the street lamps' and the car headlights' in-scatter of the volumetric fog
// (volfog.wgsl `cs_inject`'s two light loops, the same terms) with each light's shadow ray against the traced scene, so a
// beam stops at the car ahead, a wall, a bridge or a building, and a lamp cone shows the car under it; colour-keyed
// texels (foliage) let it through (`rt_solid`). Appended to the traced scene module (shaders.rs `fog_rt`: `scene_rt` +
// this file), so `g` (the main view's Globals: the lamps and the spots), `rt_blocked` and the light helpers of
// shader.wgsl are at hand; groups 0 and 1 are the Remaster mesh pass's (the colour key reads them), rt.wgsl's group 3 the
// traced scene, this pass's own bindings are in group 2 (rt.rs `FOG_U_BINDING`, `FOG_OUT_BINDING`). It writes the lights'
// in-scatter per froxel into a volume of its own, which `cs_inject` adds in place of the loops it skips (volfog.wgsl
// `fog_lights`, flags `spot_n.y` / `spot_n.z`). Its own names only (`fl_*`): volfog.wgsl's `U`, `u`, `lin3`, `hg_phase`,
// `headlight` cannot share this module.

// volfog.rs `FlU`
struct FlU {
    // clip -> world (unjittered), as volfog.wgsl `U.inv_vp`
    inv_vp: mat4x4<f32>,
    cam: vec4<f32>,
    // unit view forward
    fwd: vec4<f32>,
    // volume near, volume far, slices
    vol: vec4<f32>,
    // jitter inside the froxel (x, y, slice), history weight (0: no history, then the light's end is not jittered either)
    jit: vec4<f32>,
    // x: the lamps' scatter gain, y: the headlights', z: 1 = the headlights traced here, w: 1 = the lamps traced here
    gain: vec4<f32>,
    // x: a froxel's width per metre of view depth (the colour key's level), y: the frame (the jitter's), 0..1023
    misc: vec4<f32>,
}
@group(2) @binding(22) var<uniform> fl: FlU;
@group(2) @binding(23) var fl_out: texture_storage_3d<rgba16float, write>;

// a light whose share of the pixel through this froxel (the luma of its term x the froxel's opacity) is under this sends no
// ray and counts as unblocked (as shader.wgsl `RT_LIGHT_MIN` on the surfaces)
const FOG_RT_MIN: f32 = 0.0005;
// the fog-only beam core of volfog.wgsl `beam_core` (#755), the same values (set both when tuning)
const FL_BEAM_GAIN: f32 = 3.0;
const FL_BEAM_W: f32 = 0.02;
const FL_BEAM_TILT: f32 = -0.02;
fn fl_beam_core(x: f32, y: f32) -> f32 {
    let yc = y - FL_BEAM_TILT;
    return FL_BEAM_GAIN * exp(-(x * x + yc * yc) / (2.0 * FL_BEAM_W * FL_BEAM_W));
}
// what blocks a beam: the world, the fill (keyed foliage lets it through), the cars, the scene objects
const FOG_RT_MASK: u32 = 15u;
// the rays' flags: 16 = RT_FLAG_CULL_BACK, as the raster pass: a froxel's sample point that lies just under the road (the
// froxel holding the surface) looks up through the road's back face and stays lit, while a car, a wall or a bridge met
// from the light's side still blocks (with 0 the haze over a lit road lost up to 15 of 255 levels on NeoCity's grid)
const FOG_RT_CULL: u32 = 16u;

// volfog.wgsl `lin3`
fn fl_lin3(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

// volfog.wgsl `slice_z`
fn fl_slice_z(k: f32) -> f32 {
    return fl.vol.x * pow(fl.vol.y / fl.vol.x, k / fl.vol.z);
}

// shader.wgsl `rt_jitter_turn` for a froxel: a point of the disk of radius `r` across the unit direction `l`, from the
// froxel's own interleaved gradient noise stepped on per frame by the R2 sequence (the fog's history averages the frames)
fn fl_jitter(id: vec3<u32>, key: u32, l: vec3<f32>, r: f32) -> vec3<f32> {
    let px = vec2<f32>(id.xy) + vec2<f32>(5.588238, 3.130179) * f32(id.z + 7u * key);
    let b1 = fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
    let b2 = fract(52.9829189 * fract(dot(px.yx + vec2<f32>(17.0, 59.0), vec2<f32>(0.06711056, 0.00583715))));
    let u1 = fract(b1 + fl.misc.y * 0.75487766);
    let u2 = fract(b2 + fl.misc.y * 0.56984029);
    let t = normalize(cross(l, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(l.y) > 0.9)));
    let b = cross(l, t);
    let a = 6.2831853 * u2;
    return (t * cos(a) + b * sin(a)) * (r * sqrt(u1));
}

@compute @workgroup_size(8, 8, 1)
fn cs_fog_lights(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(fl_out);
    if (id.x >= dims.x || id.y >= dims.y || id.z >= dims.z) {
        return;
    }
    // the sample point of `cs_inject` (keep in step)
    let ndc = (vec2<f32>(id.xy) + fl.jit.xy) / vec2<f32>(dims.xy) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let a0 = fl.inv_vp * vec4<f32>(ndc, 0.0, 1.0);
    let b0 = fl.inv_vp * vec4<f32>(ndc, 1.0, 1.0);
    let dir = normalize(b0.xyz / b0.w - a0.xyz / a0.w);
    let per_z = 1.0 / max(dot(dir, fl.fwd.xyz), 0.05);
    let zm = fl_slice_z(f32(id.z) + fl.jit.z);
    let p = fl.cam.xyz + dir * zm * per_z;
    let rho = g.fog2.x * exp(clamp(-(p.y - g.fog2.y) * g.fog2.z, -20.0, 4.0));
    // how much of the light scattered here reaches the eye (before the fog in front): the froxel's opacity
    let opacity = 1.0 - exp(-rho * per_z * (fl_slice_z(f32(id.z) + 1.0) - fl_slice_z(f32(id.z))));
    // the colour key's level at the caster: the froxel's width here
    let cone = vec2<f32>(fl.misc.x * zm, 0.0);
    let n_lamps = select(0u, u32(g.lamp_n.x + 0.5), fl.gain.w > 0.5);
    let n_spots = select(0u, u32(g.spot_n.x + 0.5), fl.gain.z > 0.5);
    var scatter = vec3<f32>(0.0);
    // the lamps, then the spots, in one loop: one call site of the ray (shader.wgsl `rt_light_vis`: two cost the whole shader)
    for (var k = 0u; k < n_lamps + n_spots; k++) {
        var term = vec3<f32>(0.0);
        var lp = vec3<f32>(0.0);
        var rad = RT_LAMP_R;
        var skip = vec2<u32>(0u);
        if (k < n_lamps) {
            // volfog.wgsl `cs_inject`'s lamp term (#687 cone)
            let a = g.lamps[2u * k];
            let d = p - a.xyz;
            let dist = length(d);
            lp = a.xyz;
            if (dist < a.w && dist > 1e-3) {
                let b = g.lamp_aim[k];
                let cone_k = smoothstep(b.w, b.z, dot(d / dist, lamp_axis(b)));
                let f = 1.0 - dist / a.w;
                term = fl_lin3(g.lamps[2u * k + 1u].rgb) * cone_k * f * f * fl.gain.x;
            }
        } else {
            // volfog.wgsl `cs_inject`'s headlight term (kind 0 only: the tail lights reach 4 m, under a froxel)
            let i = k - n_lamps;
            let a = g.spots[4u * i];
            let c = g.spots[4u * i + 1u];
            let d = p - a.xyz;
            let dist = length(d);
            lp = a.xyz;
            rad = RT_HEAD_R;
            skip = spot_owner(i);
            if (c.w < 0.5 && dist < a.w && dist > 1e-3) {
                let l = d / dist;
                let axis = g.spots[4u * i + 2u].xyz;
                let z = dot(l, axis);
                if (z > 0.1) {
                    let up = g.spots[4u * i + 3u].xyz;
                    let x = dot(l, cross(axis, up)) / z;
                    let y = dot(l, up) / z;
                    let f = 1.0 - dist / a.w;
                    term = fl_lin3(c.rgb) * (headlight(x, y) + fl_beam_core(x, y)) * f * f * fl.gain.y;
                }
            }
        }
        if (lamp_luma(term) * opacity < FOG_RT_MIN) {
            scatter += term;
            continue;
        }
        // the ray to the light, its end jittered over the light's ball with a history (soft edges, as the surfaces' with
        // TAA), stopping `RT_LIGHT_END` short (the lamp head, the bumper round a headlight)
        var q = lp;
        if (fl.jit.w > 0.0) {
            q = lp + fl_jitter(id, k, normalize(lp - p), rad * RT_LIGHT_SOFT * g.rt_tune.x);
        }
        let to = q - p;
        let dist = length(to);
        if (dist <= RT_LIGHT_END || !rt_blocked(p, to / dist, dist - RT_LIGHT_END, FOG_RT_MASK, cone, skip, FOG_RT_CULL)) {
            scatter += term;
        }
    }
    textureStore(fl_out, id, vec4<f32>(scatter, 0.0));
}
