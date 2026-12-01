//! REMASTER the planted street lamp's model (#686, re-notes/12-world-fill 12.17): the user's own model
//! (`assets/props/street-lamp.glb`, slimmed by `tools/blender/props/street_lamp_slim.py` from
//! `reference_materials/models/Street+Lamp.glb`) stands for every `Piece lamp` of the world fill.
//!
//! The model is a square post on a stepped base with an arm along its +x carrying a light panel underneath. A lamp
//! taller than the model gets a longer pole: everything above the bare pole's middle (`split`) moves up, the base, arm
//! and head keep their size [design choice, the user's pick]. A lamp lower than the model stands at the model's height.
//! Its base colour is one `TEX` layer of the scene (`Scene::lamp_layer`), its emissive map the layer's night glow (#663),
//! so the panel glows at night.

use std::sync::OnceLock;

use glam::{Mat3, Vec3};

use crate::scene::Vertex;
use crate::texpack::Map;

static LAMP_GLB: &[u8] = include_bytes!("../../../../assets/props/street-lamp.glb");

/// A model vertex: view axes (the glTF's: x right, y up, z towards the viewer), the foot's centre at the origin, y 0 at
/// the bottom, the arm along +x.
#[derive(Clone, Copy, Debug)]
struct MVert {
    pos: Vec3,
    normal: Vec3,
    uv: [f32; 2],
}

/// The parsed model.
pub struct Model {
    verts: Vec<MVert>,
    /// its own height (m)
    pub height: f32,
    /// the middle of the bare pole: points above it move up when the lamp is taller than the model
    pub split: f32,
    /// the light point (model frame): under the panel's middle
    pub head: Vec3,
    /// the pole's solid radius: the widest half-extent of the base block, `SOLID_BAND` above the ground
    pub base_radius: f32,
    /// the base colour as one `TEX` x `TEX` RGBA layer
    pub colour: Option<Vec<u8>>,
    /// the emissive map as RGBA, at its own size (the scene resizes it to the glow array's)
    pub glow: Option<Map>,
}

/// The model, parsed once per process. None when it does not parse.
pub fn model() -> Option<&'static Model> {
    static MODEL: OnceLock<Option<Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| match parse(LAMP_GLB) {
            Ok(m) => Some(m),
            Err(e) => {
                log::warn!(target: "render", "street lamp: the model does not load: {e}");
                None
            }
        })
        .as_ref()
}

/// The model's height, or this stand-in when it does not load (m).
const FALLBACK_HEIGHT: f32 = 3.4;
/// The pole's solid radius when the model does not load (m): the old box post's foot.
const FALLBACK_RADIUS: f32 = 0.12;
/// Where a car meets the base: the height band whose widest half-extent is the solid's radius (m) [design choice:
/// above the 5 cm base plate, below the hull's top].
const SOLID_BAND: (f32, f32) = (0.1, 1.0);
/// How far under the lit panel the light point hangs (m) [design choice: just below the glass].
const HEAD_DROP: f32 = 0.05;
/// An emissive texel brighter than this (0..255, its largest channel) is the panel.
const LIT: u8 = 128;

/// The model's own height (m).
pub fn height() -> f32 {
    model().map_or(FALLBACK_HEIGHT, |m| m.height)
}

/// The pole's solid radius (m), `Model::base_radius`.
pub fn base_radius() -> f32 {
    model().map_or(FALLBACK_RADIUS, |m| m.base_radius)
}

/// How far a lamp `height` m tall lifts the points above the pole's middle (m): never below the model's height.
fn stretch(m: &Model, height: f32) -> f32 {
    (height - m.height).max(0.0)
}

/// The turn (view space, about +Y) that points the model's arm (+x) along the game direction `fill::lamp_dir(yaw)`
/// (view space = game with z negated).
fn turn(yaw: f32) -> Mat3 {
    Mat3::from_rotation_y(std::f32::consts::FRAC_PI_2 - yaw.to_radians())
}

/// The light point of a lamp standing on game point `foot`, `height` m tall, its arm turned `yaw` degrees (game space).
/// Without the model: the head of the old box post's 2 m arm, 0.25 m under its top.
pub fn head(foot: Vec3, yaw: f32, height: f32) -> Vec3 {
    let Some(m) = model() else {
        return foot + super::fill::lamp_dir(yaw) * 2.0 + Vec3::Y * (height - 0.25);
    };
    let v = turn(yaw) * (m.head + Vec3::Y * stretch(m, height));
    foot + Vec3::new(v.x, v.y, -v.z)
}

/// The height of the light point above the foot of a lamp `height` m tall.
pub fn head_height(height: f32) -> f32 {
    model().map_or(height - 0.25, |m| m.head.y + stretch(m, height))
}

/// Places the model for the fill: standing on `foot` (view space), `height` m tall, arm turned `yaw` degrees (game
/// space), lit like the ground under it (`light`, 0..1 RGBA) shaded by the sun `sun_dir` (view space, `Look::sun_dir`)
/// the way `trees::place` shades a model. `layer`: the scene's lamp colour layer, None = untextured (a mid grey).
/// Appends its triangles to `out`; false without the model.
pub fn place(foot: Vec3, yaw: f32, height: f32, light: [f32; 4], sun_dir: [f32; 3], layer: Option<usize>, out: &mut Vec<Vertex>) -> bool {
    let Some(m) = model() else { return false };
    let (r, lift) = (turn(yaw), stretch(m, height));
    let sun = Vec3::from(sun_dir).normalize_or(Vec3::Y);
    let top = m.height + lift;
    // untextured: the paint's grey stands in for the texture (the old box post's share of the ground's light)
    let paint = if layer.is_some() { 1.0 } else { 0.55 };
    for v in &m.verts {
        let p = if v.pos.y > m.split { v.pos + Vec3::Y * lift } else { v.pos };
        let n = (r * v.normal).normalize_or(Vec3::Y);
        let up = (p.y / top).clamp(0.0, 1.0);
        let shade = (0.85 + 0.3 * n.dot(sun).max(0.0)) * (0.7 + 0.45 * up) * paint;
        let c = [0, 1, 2].map(|k| (light[k] * shade).clamp(0.0, 1.0));
        out.push(Vertex { pos: (foot + r * p).into(), uv: v.uv, color: [c[0], c[1], c[2], light[3]], layer: layer.map_or(-1.0, |l| l as f32), normal: n.into(), env: 0.0 });
    }
    true
}

fn parse(bytes: &[u8]) -> Result<Model, String> {
    let (doc, buffers, images) = gltf::import_slice(bytes).map_err(|e| e.to_string())?;
    let mut verts = Vec::new();
    let (mut colour, mut glow) = (None, None);
    for node in doc.nodes() {
        let Some(mesh) = node.mesh() else { continue };
        let m = glam::Mat4::from_cols_array_2d(&node.transform().matrix());
        let nm = Mat3::from_mat4(m).inverse().transpose();
        for prim in mesh.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
            let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
            let Some(pos) = reader.read_positions() else { continue };
            let pos: Vec<Vec3> = pos.map(|p| m.transform_point3(Vec3::from(p))).collect();
            let normals: Vec<Vec3> = reader.read_normals().map_or_else(|| vec![Vec3::Y; pos.len()], |n| n.map(|n| (nm * Vec3::from(n)).normalize_or(Vec3::Y)).collect());
            let uvs: Vec<[f32; 2]> = reader.read_tex_coords(0).map_or_else(|| vec![[0.0; 2]; pos.len()], |t| t.into_f32().collect());
            let index: Vec<u32> = reader.read_indices().map_or_else(|| (0..pos.len() as u32).collect(), |i| i.into_u32().collect());
            for &i in &index {
                let i = i as usize;
                if let (Some(&p), Some(&n), Some(&uv)) = (pos.get(i), normals.get(i), uvs.get(i)) {
                    verts.push(MVert { pos: p, normal: n, uv });
                }
            }
            let mat = prim.material();
            if colour.is_none() {
                colour = mat.pbr_metallic_roughness().base_color_texture().and_then(|t| images.get(t.texture().source().index())).and_then(super::trees::resample);
            }
            if glow.is_none() {
                glow = mat.emissive_texture().and_then(|t| images.get(t.texture().source().index())).and_then(rgba);
            }
        }
    }
    if verts.is_empty() || !verts.len().is_multiple_of(3) {
        return Err("no triangles".into());
    }
    // the foot: the base plate's centre (its lowest points), y 0 at the bottom
    let lo = verts.iter().map(|v| v.pos.y).fold(f32::MAX, f32::min);
    let plate: Vec<Vec3> = verts.iter().map(|v| v.pos).filter(|p| p.y < lo + 0.01).collect();
    let (pmin, pmax) = plate.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), &p| (a.min(p), b.max(p)));
    let foot = Vec3::new((pmin.x + pmax.x) * 0.5, lo, (pmin.z + pmax.z) * 0.5);
    for v in &mut verts {
        v.pos -= foot;
    }
    let height = verts.iter().map(|v| v.pos.y).fold(0.0f32, f32::max).max(1e-3);
    // the bare pole: the largest empty height span between two points
    let mut ys: Vec<f32> = verts.iter().map(|v| v.pos.y).collect();
    ys.sort_by(f32::total_cmp);
    let split = ys.windows(2).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0]))).map_or(height * 0.5, |w| (w[0] + w[1]) * 0.5);
    let base_radius = verts
        .iter()
        .filter(|v| (SOLID_BAND.0..=SOLID_BAND.1).contains(&v.pos.y))
        .map(|v| v.pos.x.abs().max(v.pos.z.abs()))
        .fold(0.0f32, f32::max);
    let base_radius = if base_radius > 0.01 { base_radius } else { FALLBACK_RADIUS };
    let head = glow.as_ref().and_then(|g| panel_centre(&verts, g)).unwrap_or_else(|| {
        // no panel: under the arm's far end
        let tip = verts.iter().map(|v| v.pos).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap_or(Vec3::Y * height);
        Vec3::new(tip.x * 0.85, tip.y - 0.15, 0.0)
    }) - Vec3::Y * HEAD_DROP;
    Ok(Model { verts, height, split, head, base_radius, colour, glow })
}

/// The lit panel's middle: the area-weighted centre of the triangles whose emissive texel (at their UV centre) is lit.
fn panel_centre(verts: &[MVert], glow: &Map) -> Option<Vec3> {
    let (mut sum, mut area) = (Vec3::ZERO, 0.0f32);
    for t in verts.as_chunks::<3>().0 {
        let uv = [0, 1].map(|k| (t[0].uv[k] + t[1].uv[k] + t[2].uv[k]) / 3.0);
        let x = (uv[0].rem_euclid(1.0) * glow.w as f32) as usize;
        let y = (uv[1].rem_euclid(1.0) * glow.h as f32) as usize;
        let i = (y.min(glow.h as usize - 1) * glow.w as usize + x.min(glow.w as usize - 1)) * 4;
        if glow.rgba[i..i + 3].iter().copied().max().unwrap_or(0) < LIT {
            continue;
        }
        let a = (t[1].pos - t[0].pos).cross(t[2].pos - t[0].pos).length() * 0.5;
        sum += (t[0].pos + t[1].pos + t[2].pos) / 3.0 * a;
        area += a;
    }
    (area > 1e-6).then(|| sum / area)
}

/// A glTF image as RGBA.
fn rgba(img: &gltf::image::Data) -> Option<Map> {
    use gltf::image::Format;
    let rgba = match img.format {
        Format::R8G8B8 => img.pixels.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        Format::R8G8B8A8 => img.pixels.clone(),
        _ => return None,
    };
    Some(Map { w: img.width, h: img.height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded model loads: whole triangles, finite, standing on its foot, the pole's middle between base and
    /// head, the light under the arm, both maps there.
    #[test]
    fn model_loads_and_measures() {
        let m = model().expect("the street lamp model loads");
        assert!(!m.verts.is_empty() && m.verts.len().is_multiple_of(3));
        assert!(m.verts.iter().all(|v| v.pos.is_finite() && v.normal.is_finite() && v.uv.iter().all(|f| f.is_finite())));
        assert!((m.height - 3.4).abs() < 0.1, "height {}", m.height);
        assert!(m.split > 0.25 * m.height && m.split < 0.85 * m.height, "split {}", m.split);
        assert!(m.head.x > 0.3 && m.head.y > m.split && m.head.y < m.height && m.head.z.abs() < 0.05, "head {}", m.head);
        assert!(m.base_radius > 0.05 && m.base_radius < 0.2, "radius {}", m.base_radius);
        assert_eq!(m.colour.as_ref().map(Vec::len), Some((crate::scene::TEX * crate::scene::TEX * 4) as usize));
        assert!(m.glow.is_some());
    }

    /// A lamp 8 m tall: its top at 8 m, the base unchanged, the arm pointing along the game yaw (0 = +z, 90 = +x).
    #[test]
    fn place_stretches_the_pole_and_turns_the_arm() {
        let m = model().unwrap();
        let mut out = Vec::new();
        assert!(place(Vec3::ZERO, 0.0, 8.0, [0.5; 4], [0.0, 1.0, 0.0], Some(3), &mut out));
        assert_eq!(out.len(), m.verts.len());
        let top = out.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!((top - 8.0).abs() < 0.01, "top {top}");
        let low: Vec<_> = out.iter().zip(&m.verts).filter(|(_, v)| v.pos.y < m.split).collect();
        assert!(low.iter().all(|(o, v)| (Vec3::from(o.pos) - turn(0.0) * v.pos).length() < 1e-5));
        // yaw 0: the arm along game +z = view -z
        let far = out.iter().map(|v| Vec3::from(v.pos)).min_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
        assert!(far.z < -0.8 && far.x.abs() < 0.2, "{far}");
        let h = head(Vec3::ZERO, 0.0, 8.0);
        assert!(h.z > 0.3 && h.x.abs() < 0.05 && (h.y - head_height(8.0)).abs() < 1e-5 && h.y > 7.0 && h.y < 8.0, "{h}");
        let h90 = head(Vec3::new(1.0, 2.0, 3.0), 90.0, 8.0);
        assert!(h90.x > 1.3 && (h90.z - 3.0).abs() < 0.05, "{h90}");
    }

    /// A lamp lower than the model stands at the model's own height.
    #[test]
    fn a_low_lamp_keeps_the_model_height() {
        let m = model().unwrap();
        let mut out = Vec::new();
        place(Vec3::ZERO, 0.0, 1.0, [0.5; 4], [0.0, 1.0, 0.0], None, &mut out);
        let top = out.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!((top - m.height).abs() < 1e-4 && out.iter().all(|v| v.layer < 0.0));
        assert!((head_height(1.0) - m.head.y).abs() < 1e-6);
    }
}
