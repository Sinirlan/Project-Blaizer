// ---------------------------------------------------------------------------------------------
// REMASTER lighthouse beams (#676) [design choice; re-notes/09-remaster.md 9.49].
// Appended after shader.wgsl and soft.wgsl (render.rs `soft_texts`, `Gpu::beam_pipe`): reads the scene's depth through
// soft.wgsl's `s_depth` / `soft_view_z` in the main view's soft pass.
// A beam is a Gaussian shaft from `origin` along `axis` whose width grows linearly, w(a) = w0 + a tan. The CPU draws a closed
// prism round the cone BEAM_HULL widths out (render.rs `beam_hull`); per pixel the view ray's stretch inside that cone,
// cut at the scene's depth, is marched and the light scattered towards the eye summed (Henyey-Greenstein forward
// scattering, the fog between the camera and the beam). Both faces are drawn: the far one keeps the pixel.
// ---------------------------------------------------------------------------------------------

// the hull round the beam, in widths (render.rs `BEAM_HULL`)
const BEAM_HULL: f32 = 3.0;
// samples along the ray's stretch inside the hull
const BEAM_STEPS: i32 = 24;
// the beam fades out from this share of its length to its end
const BEAM_END_FADE: f32 = 0.6;

struct BeamIn {
    @location(0) pos: vec3<f32>,
    @location(1) origin: vec3<f32>,
    @location(2) axis: vec3<f32>,
    @location(3) rgb: vec3<f32>,
    // width at the origin (m), tan of the spread, length (m), forward scattering g
    @location(4) shape: vec4<f32>,
}

struct BeamOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) wpos: vec3<f32>,
    @location(1) @interpolate(flat) origin: vec3<f32>,
    @location(2) @interpolate(flat) axis: vec3<f32>,
    @location(3) @interpolate(flat) rgb: vec3<f32>,
    @location(4) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn vs_beam(v: BeamIn) -> BeamOut {
    var o: BeamOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.wpos = v.pos;
    o.origin = v.origin;
    o.axis = v.axis;
    o.rgb = v.rgb;
    o.shape = v.shape;
    return o;
}

// The ray q + u t (q = the camera from the origin, u unit) inside the cone r <= b0 + c a with 0 <= a <= len (a along the
// axis, r off it): (t in, t out), empty when x >= y.
fn beam_interval(q: vec3<f32>, u: vec3<f32>, ax: vec3<f32>, b0: f32, c: f32, len: f32) -> vec2<f32> {
    let qa = dot(q, ax);
    let ua = dot(u, ax);
    var lo = -1e9;
    var hi = 1e9;
    if (abs(ua) > 1e-6) {
        let t0 = -qa / ua;
        let t1 = (len - qa) / ua;
        lo = min(t0, t1);
        hi = max(t0, t1);
    } else if (qa < 0.0 || qa > len) {
        return vec2<f32>(1.0, 0.0);
    }
    // |p|^2 - a^2 - (b0 + c a)^2 <= 0 along the ray: A t^2 + B t + C
    let r0 = b0 + c * qa;
    let rc = c * ua;
    let qa2 = 1.0 - ua * ua - rc * rc;
    let qb = 2.0 * (dot(q, u) - qa * ua - r0 * rc);
    let qc = dot(q, q) - qa * qa - r0 * r0;
    let disc = qb * qb - 4.0 * qa2 * qc;
    if (qa2 > 1e-6) {
        if (disc < 0.0) {
            return vec2<f32>(1.0, 0.0);
        }
        let s = sqrt(disc);
        lo = max(lo, (-qb - s) / (2.0 * qa2));
        hi = min(hi, (-qb + s) / (2.0 * qa2));
    } else if (qa2 < -1e-9 && disc >= 0.0) {
        // a ray along the cone: inside before the first root or after the second; the slab keeps one side (the mirrored
        // cone lies behind the apex, behind the origin)
        let s = sqrt(disc);
        let r1 = (-qb - s) / (2.0 * qa2);
        let r2 = (-qb + s) / (2.0 * qa2);
        let p1 = vec2<f32>(lo, min(hi, min(r1, r2)));
        let p2 = vec2<f32>(max(lo, max(r1, r2)), hi);
        if (p1.y - p1.x >= p2.y - p2.x) {
            lo = p1.x;
            hi = p1.y;
        } else {
            lo = p2.x;
            hi = p2.y;
        }
    }
    return vec2<f32>(lo, hi);
}

@fragment
fn fs_beam(i: BeamOut) -> @location(0) vec4<f32> {
    let eye = g.cam_pos.xyz;
    let to = i.wpos - eye;
    let t_frag = length(to);
    let u = to / max(t_frag, 1e-4);
    let q = eye - i.origin;
    let w0 = i.shape.x;
    let spread = i.shape.y;
    let len = i.shape.z;
    let iv = beam_interval(q, u, i.axis, BEAM_HULL * w0, BEAM_HULL * spread, len);
    if (iv.y <= iv.x || iv.y <= 0.0) {
        discard;
    }
    // seen from outside the hull both faces cover the pixel: the far one draws
    if (iv.x > 0.0 && t_frag < 0.5 * (iv.x + iv.y)) {
        discard;
    }
    // the scene behind, as a distance along the ray
    let size = vec2<i32>(textureDimensions(s_depth));
    let d = textureLoad(s_depth, clamp(vec2<i32>(i.clip.xy), vec2<i32>(0), size - 1), 0);
    let t_scene = soft_view_z(d) * t_frag / max(soft_view_z(i.clip.z), 1e-4);
    let t0 = max(iv.x, 0.0);
    let t1 = min(iv.y, t_scene);
    if (t1 <= t0) {
        discard;
    }
    let dt = (t1 - t0) / f32(BEAM_STEPS);
    // interleaved gradient noise: the samples' offset per pixel (no banding on long stretches)
    let jit = fract(52.9829189 * fract(dot(i.clip.xy, vec2<f32>(0.06711056, 0.00583715))));
    var sum = 0.0;
    for (var k = 0; k < BEAM_STEPS; k++) {
        let p = q + u * (t0 + (f32(k) + jit) * dt);
        let a = dot(p, i.axis);
        let r2 = max(dot(p, p) - a * a, 0.0);
        let w = w0 + max(a, 0.0) * spread;
        let end = 1.0 - smoothstep(BEAM_END_FADE * len, len, a);
        // the beam's power spread over its width: a ray across it sees w0 / w of the lantern's brightness
        sum += exp(-r2 / (w * w)) * (w0 / w) * end;
    }
    sum *= dt;
    // forward scattering towards the eye (1 when g = 0)
    let gg = i.shape.w;
    let cos_t = dot(i.axis, -u);
    let hg = (1.0 - gg * gg) / pow(max(1.0 + gg * gg - 2.0 * gg * cos_t, 1e-4), 1.5);
    // the fog between the camera and the beam (its point nearest the ray's middle)
    var trans = 1.0;
    if (g.params.w >= 0.5) {
        trans = 1.0 - fog_amount(eye + u * (0.5 * (t0 + t1)));
    }
    let c = i.rgb * (sum * hg * trans);
    return vec4<f32>(select(pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)), c, linear()), 0.0);
}
