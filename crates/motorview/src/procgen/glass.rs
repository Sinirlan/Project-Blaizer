//! REMASTER glass curtain walls (#626, re-notes/12-world-fill.md, 09-remaster.md): world faces painted as reflective glass.
//! The original has no glass shader (its `REFGLAS` towers have a sky painted in), so Classic keeps the texture; Remaster
//! draws the tagged faces with `fs_remaster`'s glass branch over a pane atlas made from ambientCG Facade005
//! (assets/textures/glass, `tools/glass-bake`).
//!
//! One style per line in `remaster/fill/trackNN.fill`:
//! ```text
//! Glass Texture REFGLAS Grid 4 7                          # every world polygon with this texture
//! Glass Texture REFGLAS Piece x y z Grid 4 7 Tint r g b   # only the connected piece at that point (one tower)
//! Glass Texture untextured Piece x y z Grid 4 4 Max 96   # one building's dark flat-colour faces (phase 4)
//! params: Grid columns rows  Frame 0.25..4  Tint r g b  Reflect 0..1  Bow 0..0.2  Reach 10..500  Max 0..255 (untextured only)
//! ```
//! `Grid` = the panes across and down one repeat of the texture (the original art's window grid: each cell takes one pane
//! of the atlas), `Frame` = the mullion width against the atlas's own (1), `Tint` = the glass colour over the darkened
//! texel, `Reflect` = the Fresnel reflectance head-on (F0), `Bow` = how far each pane tilts (radians, a hash per pane),
//! `Reach` = metres from the env cube's probe (the followed car) within which the glass mirrors the cube, parallax-corrected
//! on a sphere of that radius; farther glass mirrors the sky alone (shader `glass_env`).
//! The scope is the water bodies' (`water::texture_scope`): a `Piece` style wins over a texture-wide one on its piece.
//! At most `MAX_STYLES` styles (the shader reads them from the globals).
//! `untextured` (the flat-colour polygons) is scoped and mapped differently (#626 phase 4, `scope`, `flat_uvs`): `Piece`
//! is the connected piece at the face centre nearest to the point, only faces whose brightest colour channel is at most
//! `Max` count (the dark windows, not the light trim), and `tag` writes them planar UVs, one repeat per `FLAT_REPEAT` m.

use crate::scene::{Scene, Vertex};
use glam::Vec3;

pub const MAX_STYLES: usize = 16;
/// vec4 rows per style in the shader's globals (`Style::packed`)
pub const ROWS: usize = 3;
/// `Vertex::env` of a glass face is `GLASS_ENV + style index / STYLE_STEP` (shader `glass_style`)
pub const GLASS_ENV: f32 = 11.0;
pub const STYLE_STEP: f32 = 64.0;
/// the default `Max` of an `untextured` style (the brightest colour channel a face may have, 0..255)
pub const FLAT_MAX: u8 = 96;
/// metres per repeat of the planar UVs `tag` writes on flat-colour faces (`Grid 4 4`: 2 m panes)
const FLAT_REPEAT: f32 = 8.0;
/// REMASTER [design choice] the default `Reach` (m): the env cube is drawn at the followed car, so glass farther away than
/// this mirrors the sky alone instead of the car's surroundings pasted at infinity (#626 follow-up)
pub const REACH_DEFAULT: f32 = 60.0;
/// the range of `Reach` (m); at the top the cube reaches about as far as before the follow-up
pub const REACH_RANGE: (f32, f32) = (10.0, 500.0);

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// the world texture (case-insensitive; `+` joins as for water)
    pub name: String,
    /// game coordinates: only the connected piece of the texture at this point
    pub piece: Option<[f32; 3]>,
    pub grid: [f32; 2],
    pub frame: f32,
    pub tint: [f32; 3],
    pub reflect: f32,
    pub bow: f32,
    /// metres from the env probe within which the glass mirrors the env cube (beyond: the sky only)
    pub reach: f32,
    /// `untextured` only: faces brighter than this stay as they are (`brightness`)
    pub max: u8,
    /// REMASTER frameless glass (#694, from motortex, `texpack::glass`): no grid, no atlas; the texture pack's own roughness
    /// tells pane (smooth) from frame, so the texture's painted frames stay. Never written to a `.fill` line.
    pub frameless: bool,
    /// frameless only: how much of the world behind a pane shows through (0 = opaque; #694 phase 2)
    pub see: f32,
}

impl Style {
    pub fn new(name: &str) -> Self {
        Style { name: name.to_string(), piece: None, grid: [4.0, 4.0], frame: 1.0, tint: [0.55, 0.7, 0.9], reflect: 0.4, bow: 0.02, reach: REACH_DEFAULT, max: FLAT_MAX, frameless: false, see: 0.0 }
    }

    /// A texture-wide frameless style (#694): one pane over the whole texture, no bow
    pub fn frameless(name: &str) -> Self {
        Style { grid: [1.0, 1.0], bow: 0.0, frameless: true, ..Style::new(name) }
    }

    /// The style's rows in the globals: (grid across, grid down, frame, bow), (tint rgb, reflect), (reach, frameless 0|1,
    /// see-through, 0)
    pub fn packed(&self) -> [[f32; 4]; ROWS] {
        [[self.grid[0], self.grid[1], self.frame, self.bow], [self.tint[0], self.tint[1], self.tint[2], self.reflect], [self.reach, self.frameless as u8 as f32, self.see, 0.0]]
    }
}

/// The styles `tag` takes: the `.fill` ones, then the motortex frameless ones (#694) on textures no `.fill` style names (a
/// `.fill` style wins its texture).
pub fn with_pack(fill: &[Style], pack: &[Style]) -> Vec<Style> {
    let stem = |n: &str| {
        let n = n.to_ascii_lowercase();
        n.strip_suffix(".iff").unwrap_or(&n).to_string()
    };
    let named: Vec<String> = fill.iter().map(|st| stem(&st.name)).collect();
    fill.iter().cloned().chain(pack.iter().filter(|p| !named.contains(&stem(&p.name))).cloned()).collect()
}

/// Parse the words after `Glass`.
pub fn parse(toks: &[&str]) -> Result<Style, String> {
    let mut name = None;
    let mut kv: Vec<(&str, Vec<f32>)> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let key = toks[i];
        i += 1;
        if key == "Texture" {
            name = Some(*toks.get(i).ok_or("Texture needs a name")?);
            i += 1;
            continue;
        }
        let mut v = Vec::new();
        while let Some(x) = toks.get(i).and_then(|t| t.parse::<f32>().ok()) {
            v.push(x);
            i += 1;
        }
        kv.push((key, v));
    }
    let mut s = Style::new(name.ok_or("Glass needs Texture NAME")?);
    for (key, v) in &kv {
        let need = |k: usize| if v.len() >= k { Ok(()) } else { Err(format!("{key} needs {k} values")) };
        match *key {
            "Piece" => { need(3)?; s.piece = Some([v[0], v[1], v[2]]) }
            "Grid" => { need(2)?; s.grid = [v[0].clamp(1.0, 256.0), v[1].clamp(1.0, 256.0)] }
            "Frame" => { need(1)?; s.frame = v[0].clamp(0.25, 4.0) }
            "Tint" => { need(3)?; s.tint = [v[0], v[1], v[2]].map(|c| c.clamp(0.0, 2.0)) }
            "Reflect" => { need(1)?; s.reflect = v[0].clamp(0.0, 1.0) }
            "Bow" => { need(1)?; s.bow = v[0].clamp(0.0, 0.2) }
            "Reach" => { need(1)?; s.reach = v[0].clamp(REACH_RANGE.0, REACH_RANGE.1) }
            "Max" => { need(1)?; s.max = v[0].clamp(0.0, 255.0).round() as u8 }
            // (unknown keys are skipped, as in a `Water` line)
            _ => {}
        }
    }
    Ok(s)
}

/// The line for a style, `parse`'s inverse (with the `Glass` keyword). Only values that differ from the defaults are
/// written, `Grid` always.
pub fn to_text(s: &Style) -> String {
    let d = Style::new(&s.name);
    let mut l = format!("Glass Texture {}", s.name);
    if let Some(p) = s.piece {
        l.push_str(&format!(" Piece {} {} {}", p[0], p[1], p[2]));
    }
    l.push_str(&format!(" Grid {} {}", s.grid[0], s.grid[1]));
    if s.frame != d.frame {
        l.push_str(&format!(" Frame {}", s.frame));
    }
    if s.tint != d.tint {
        l.push_str(&format!(" Tint {} {} {}", s.tint[0], s.tint[1], s.tint[2]));
    }
    if s.reflect != d.reflect {
        l.push_str(&format!(" Reflect {}", s.reflect));
    }
    if s.bow != d.bow {
        l.push_str(&format!(" Bow {}", s.bow));
    }
    if s.reach != d.reach {
        l.push_str(&format!(" Reach {}", s.reach));
    }
    if s.max != d.max {
        l.push_str(&format!(" Max {}", s.max));
    }
    l
}

/// Whether a style's texture name means the world's flat-colour polygons (`water::texture_scope`'s reserved name).
pub fn is_flat(name: &str) -> bool {
    name.eq_ignore_ascii_case("untextured")
}

/// The brightest colour channel (0..255) of world triangle `ti`'s corners: what an `untextured` style's `Max` limits.
pub fn brightness(s: &Scene, ti: usize) -> u8 {
    let c = s.tris.get(ti * 3..ti * 3 + 3).unwrap_or(&[]).iter().flat_map(|v| v.color[..3].iter().copied()).fold(0.0f32, f32::max);
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The world triangles a style names: `water::texture_scope`, except for `untextured` (#626 phase 4). There the `Piece`
/// point picks the face with the nearest centre (a wall lies in no XZ outline, and a flat face under it must not win),
/// and only the faces up to `Max` bright count.
pub fn scope(s: &Scene, st: &Style) -> Vec<usize> {
    if !is_flat(&st.name) {
        return super::water::texture_scope(s, &st.name, st.piece, "glass");
    }
    let mut tris = super::water::texture_scope(s, &st.name, None, "glass");
    if let Some(p) = st.piece {
        let pos: Vec<[[f32; 3]; 3]> = tris.iter().map(|&ti| std::array::from_fn(|k| s.tris[ti * 3 + k].pos)).collect();
        // game coordinates -> scene (z negated)
        let p = Vec3::new(p[0], p[1], -p[2]);
        let far = |t: &[[f32; 3]; 3]| t.iter().map(|&q| Vec3::from(q)).sum::<Vec3>().distance_squared(p * 3.0);
        let Some(hit) = (0..pos.len()).min_by(|&a, &b| far(&pos[a]).total_cmp(&far(&pos[b]))) else { return Vec::new() };
        let id = super::water::pieces(&pos);
        tris = tris.iter().enumerate().filter(|(i, _)| id[*i] == id[hit]).map(|(_, &ti)| ti).collect();
    }
    tris.retain(|&ti| brightness(s, ti) <= st.max);
    tris
}

/// Planar UVs for the flat-colour triangles `tris` (they have none): u along the wall, v downward from the lowest
/// corner, so the panes sit on the band's foot; near-flat faces take x / z. The origin is in the middle of the faces,
/// so two nearly coplanar halves of a wall stay in step [design choice].
fn flat_uvs(s: &mut Scene, tris: &[usize]) {
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for &ti in tris {
        for v in &s.tris[ti * 3..ti * 3 + 3] {
            (lo, hi) = (lo.min(v.pos.into()), hi.max(v.pos.into()));
        }
    }
    let origin = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
    for &ti in tris {
        let t = &mut s.tris[ti * 3..ti * 3 + 3];
        // the polygon's plane normal (the same on all its triangles); the triangle's own where it has none
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(t[k].pos));
        let n = Vec3::from(t[0].normal).try_normalize().unwrap_or_else(|| (b - a).cross(c - a).normalize_or_zero());
        let along = Vec3::Y.cross(n).normalize_or_zero();
        for v in t {
            let q = Vec3::from(v.pos) - origin;
            v.uv = if n.y.abs() > 0.9 { [q.x / FLAT_REPEAT, q.z / FLAT_REPEAT] } else { [q.dot(along) / FLAT_REPEAT, -q.y / FLAT_REPEAT] };
        }
    }
}

/// Tag the world triangles of each style (`Vertex::env` = `GLASS_ENV` + index / `STYLE_STEP`); texture-wide styles
/// first, so a `Piece` style takes its piece over. Returns the styles' rows and how many triangles were tagged. The
/// tagged triangles' old `env` goes to `Scene::glass_restore` (`retag`). Flat-colour faces also get UVs (`flat_uvs`).
pub fn tag(styles: &[Style], s: &mut Scene) -> (Vec<[[f32; 4]; ROWS]>, usize) {
    if styles.len() > MAX_STYLES {
        log::warn!(target: "render", "glass: only the first {MAX_STYLES} of {} styles are used", styles.len());
    }
    let styles = &styles[..styles.len().min(MAX_STYLES)];
    let mut env: Vec<Option<f32>> = vec![None; s.tris.len() / 3];
    let order = styles.iter().enumerate().filter(|(_, st)| st.piece.is_none()).chain(styles.iter().enumerate().filter(|(_, st)| st.piece.is_some()));
    for (k, st) in order {
        let tris = scope(s, st);
        if is_flat(&st.name) {
            flat_uvs(s, &tris);
        }
        for ti in tris {
            if let Some(e) = env.get_mut(ti) {
                *e = Some(GLASS_ENV + k as f32 / STYLE_STEP);
            }
        }
    }
    let mut n = 0;
    for (ti, e) in env.iter().enumerate() {
        if let Some(e) = e {
            let t = &mut s.tris[ti * 3..ti * 3 + 3];
            s.glass_restore.push((ti as u32, [t[0].env, t[1].env, t[2].env]));
            t.iter_mut().for_each(|v| v.env = *e);
            n += 1;
        }
    }
    (styles.iter().map(Style::packed).collect(), n)
}

/// The World Editor's live re-tag (#626 phase 2): the triangles `tag` changed get their old `env` back (flat-colour
/// ones their zero UVs too), then the styles are tagged again. Returns `tag`'s result; the caller re-uploads the world (`Gpu::set_world_env`).
pub fn retag(styles: &[Style], s: &mut Scene) -> (Vec<[[f32; 4]; ROWS]>, usize) {
    for (ti, env) in std::mem::take(&mut s.glass_restore) {
        let ti = ti as usize * 3;
        if let Some(t) = s.tris.get_mut(ti..ti + 3) {
            t.iter_mut().zip(env).for_each(|(v, e)| {
                v.env = e;
                if v.layer < 0.0 {
                    v.uv = [0.0; 2];
                }
            });
        }
    }
    tag(styles, s)
}

/// The style that owns world triangle `ti` (a `Piece` style over a texture-wide one, as `tag` decides); None when
/// the triangle is not glass. Reads the tag, so it is right once the styles have been (re)tagged.
pub fn owner(s: &Scene, ti: usize) -> Option<usize> {
    let e = s.tris.get(ti * 3)?.env;
    is_glass(e).then(|| ((e - GLASS_ENV) * STYLE_STEP).round() as usize)
}

/// Whether `Vertex::env` `e` is a glass tag (the shader's `env > 10.5 && env < 11.5`)
pub fn is_glass(e: f32) -> bool {
    e > GLASS_ENV - 0.5 && e < GLASS_ENV + 0.5
}

/// The whole triangles of the non-indexed list `v` whose first corner is glass (a tag covers a whole face), in
/// order: the glass's screen-space reflection pass draws them again (#626 phase 3, render.rs `glass_buffer`).
pub fn triangles(v: &[Vertex]) -> Vec<Vertex> {
    v.as_chunks::<3>().0.iter().filter(|t| is_glass(t[0].env)).flatten().copied().collect()
}

/// REMASTER glass glare (#798 phase 2, 09-remaster 9.53.12): vec4 rows per mirror in the shader's globals (`Mirror::packed`)
pub const MIRROR_ROWS: usize = 4;
/// two glass faces lie in one mirror when their normals are within this cosine (about 1 degree) ...
const MIRROR_COS: f32 = 0.99985;
/// ... and their planes within this many metres
const MIRROR_PLANE: f32 = 0.05;

/// REMASTER glass glare (#798 phase 2) [design choice]: one flat piece of glass, the glass faces of one style that lie in
/// one plane and touch (shared corners): its centre, its unit normal (the face's own, the side the world is drawn from),
/// the in-plane axes `u` (horizontal; x on flat glass) and `v`, and its half extents along them. The rectangle bounds the
/// piece; the shader traces to find the panes inside it (render.rs `pack_mirrors`, shader.wgsl `rt_glare`).
/// (#800 phase 2) A car window's mirror (`car_mirrors`) carries the car's slot in `car` (set per frame, the traced car
/// instance's id) and its bulge in `curve` (1/m, convex > 0); a world mirror has None and 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mirror {
    pub centre: Vec3,
    pub normal: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub half: [f32; 2],
    pub style: usize,
    pub car: Option<u32>,
    pub curve: f32,
}

impl Mirror {
    /// the radius of the circle round the rectangle (m)
    pub fn radius(&self) -> f32 {
        (self.half[0] * self.half[0] + self.half[1] * self.half[1]).sqrt()
    }

    /// The rectangle's corners (#798 phase 3)
    pub fn corners(&self) -> [Vec3; 4] {
        let (a, b) = (self.u * self.half[0], self.v * self.half[1]);
        [self.centre - a - b, self.centre + a - b, self.centre + a + b, self.centre - a + b]
    }

    /// The point of the rectangle nearest `p` (#798 phase 3)
    pub fn closest(&self, p: Vec3) -> Vec3 {
        let q = p - self.centre;
        self.centre + self.u * q.dot(self.u).clamp(-self.half[0], self.half[0]) + self.v * q.dot(self.v).clamp(-self.half[1], self.half[1])
    }

    /// The rows in the globals: (centre, style), (normal, 0), (u, half u), (v, half v); (#800 phase 2) a car window's:
    /// (centre, -(slot + 1)), (normal, curve)
    pub fn packed(&self) -> [[f32; 4]; MIRROR_ROWS] {
        let r = |a: Vec3, w: f32| [a.x, a.y, a.z, w];
        let w0 = match self.car {
            Some(slot) => -(slot as f32 + 1.0),
            None => self.style as f32,
        };
        [r(self.centre, w0), r(self.normal, self.curve), r(self.u, self.half[0]), r(self.v, self.half[1])]
    }

    /// (#800 phase 2) This mirror moved by a car's `model` (car space to render space) and given the car's `slot`
    pub fn placed(&self, model: glam::Mat4, slot: u32) -> Mirror {
        let (u, v) = (model.transform_vector3(self.u), model.transform_vector3(self.v));
        let (lu, lv) = (u.length().max(1e-6), v.length().max(1e-6));
        Mirror {
            centre: model.transform_point3(self.centre),
            normal: model.transform_vector3(self.normal).normalize_or_zero(),
            u: u / lu,
            v: v / lv,
            half: [self.half[0] * lu, self.half[1] * lv],
            car: Some(slot),
            ..*self
        }
    }
}

/// The flat mirrors of the glass in the non-indexed list `v` (render space, as `Vertex::pos`): the glass triangles grouped by
/// style and plane, each group split into its connected pieces, so two towers in one plane stay two mirrors (#798 phase 2).
pub fn mirrors(v: &[Vertex]) -> Vec<Mirror> {
    struct Group {
        style: usize,
        n: Vec3,
        d: f32,
        tris: Vec<[Vec3; 3]>,
    }
    let mut groups: Vec<Group> = Vec::new();
    for t in v.as_chunks::<3>().0 {
        if !is_glass(t[0].env) {
            continue;
        }
        let p = t.map(|c| Vec3::from(c.pos));
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        if cross.length_squared() < 1e-10 {
            continue;
        }
        // (the plane normal the world carries tells the drawn side; the winding where it has none)
        let vn = Vec3::from(t[0].normal);
        let mut n = cross.normalize();
        if vn.length_squared() > 0.25 && n.dot(vn) < 0.0 {
            n = -n;
        }
        let style = ((t[0].env - GLASS_ENV) * STYLE_STEP).round().max(0.0) as usize;
        let d = n.dot(p[0]);
        match groups.iter_mut().find(|g| g.style == style && g.n.dot(n) > MIRROR_COS && (g.d - d).abs() < MIRROR_PLANE) {
            Some(g) => g.tris.push(p),
            None => groups.push(Group { style, n, d, tris: vec![p] }),
        }
    }
    let mut out = Vec::new();
    for g in groups {
        // connected pieces: triangles that share a corner (mm grid)
        let mut parent: Vec<usize> = (0..g.tris.len()).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        let mut seen: std::collections::HashMap<[i32; 3], usize> = std::collections::HashMap::new();
        for (k, t) in g.tris.iter().enumerate() {
            for c in t {
                let key = (*c * 1000.0).round().as_ivec3().to_array();
                match seen.get(&key) {
                    Some(&j) => {
                        let (a, b) = (root(&mut parent, j), root(&mut parent, k));
                        parent[a] = b;
                    }
                    None => {
                        seen.insert(key, k);
                    }
                }
            }
        }
        let n = g.n;
        let u = if n.y.abs() > 0.95 { (Vec3::X - n * n.x).normalize() } else { Vec3::Y.cross(n).normalize() };
        let w = n.cross(u);
        let mut bounds: std::collections::BTreeMap<usize, [f32; 4]> = std::collections::BTreeMap::new();
        for (k, t) in g.tris.iter().enumerate() {
            let r = root(&mut parent, k);
            let b = bounds.entry(r).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
            for c in t {
                let (a, e) = (c.dot(u), c.dot(w));
                *b = [b[0].min(a), b[1].min(e), b[2].max(a), b[3].max(e)];
            }
        }
        for b in bounds.values() {
            let centre = n * g.d + u * (0.5 * (b[0] + b[2])) + w * (0.5 * (b[1] + b[3]));
            out.push(Mirror { centre, normal: n, u, v: w, half: [0.5 * (b[2] - b[0]), 0.5 * (b[3] - b[1])], style: g.style, car: None, curve: 0.0 });
        }
    }
    out
}

/// REMASTER car window glare (#800 phase 2) [design choice]: two glass faces of a car body lie in one mirror when their
/// normals are within this cosine of the region's first (largest) face's (12 degrees: a side window bends into two or
/// three, a wrap-round windscreen into a few more)
const CAR_MIRROR_COS: f32 = 0.978;
/// a car window mirror smaller than this (m²) is left out (slivers along a frame, the tiny quarter lights)
const CAR_MIRROR_MIN_AREA: f32 = 0.02;
/// the most bulge a car window mirror keeps (1/m: a 0.5 m radius)
const CAR_MIRROR_CURVE_MAX: f32 = 2.0;
/// the most mirrors one car body keeps (the largest)
pub const CAR_MIRRORS_MAX: usize = 16;

/// REMASTER car window glare (#800 phase 2, 09-remaster 9.53.12): the mirrors of a car body's window glass (the
/// non-indexed list `v`, car space; faces tagged `scene::CAR_GLASS_ENV`). Unlike the world's flat fronts a car's glass
/// bends, so each window is grown into regions from its largest face over shared corners (mm grid) while a face's
/// normal stays within `CAR_MIRROR_COS` of that first face's. Per region: the area-weighted normal (the side the vertex
/// normals give; a region facing the body's centre, an inner face, is left out), the plane through the area-weighted
/// centre, the rectangle round its corners (axes as `mirrors`), and its bulge: the least-squares slope of the vertex
/// normals' tilt against their offset along each axis, averaged and kept in 0..`CAR_MIRROR_CURVE_MAX` (APPROX: one
/// curvature for both axes, the row has one free slot). At most `CAR_MIRRORS_MAX`, largest first; `car` None (set per
/// frame by `Mirror::placed`).
pub fn car_mirrors(v: &[Vertex]) -> Vec<Mirror> {
    struct Tri {
        p: [Vec3; 3],
        vn: [Vec3; 3],
        n: Vec3,
        area: f32,
    }
    let glass = |e: f32| (e - crate::scene::CAR_GLASS_ENV).abs() < 0.01;
    let (lo, hi) = v.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), c| (lo.min(Vec3::from(c.pos)), hi.max(Vec3::from(c.pos))));
    let body_centre = 0.5 * (lo + hi);
    let mut tris: Vec<Tri> = Vec::new();
    for t in v.as_chunks::<3>().0 {
        if !glass(t[0].env) {
            continue;
        }
        let p = t.map(|c| Vec3::from(c.pos));
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        if cross.length_squared() < 1e-12 {
            continue;
        }
        let vn = t.map(|c| Vec3::from(c.normal));
        let mut n = cross.normalize();
        let vs = vn[0] + vn[1] + vn[2];
        if vs.length_squared() > 0.25 && n.dot(vs) < 0.0 {
            n = -n;
        }
        let vn = vn.map(|x| if x.length_squared() > 0.25 { x.normalize() } else { n });
        tris.push(Tri { p, vn, n, area: 0.5 * cross.length() });
    }
    // the faces round each corner (mm grid)
    let key = |c: Vec3| (c * 1000.0).round().as_ivec3().to_array();
    let mut at: std::collections::HashMap<[i32; 3], Vec<usize>> = std::collections::HashMap::new();
    for (k, t) in tris.iter().enumerate() {
        for c in t.p {
            at.entry(key(c)).or_default().push(k);
        }
    }
    let mut order: Vec<usize> = (0..tris.len()).collect();
    order.sort_by(|&a, &b| tris[b].area.total_cmp(&tris[a].area).then(a.cmp(&b)));
    let mut seen = vec![false; tris.len()];
    let mut out: Vec<(f32, Mirror)> = Vec::new();
    for &seed in &order {
        if seen[seed] {
            continue;
        }
        seen[seed] = true;
        let n0 = tris[seed].n;
        let mut region = vec![seed];
        let mut k = 0;
        while k < region.len() {
            let t = region[k];
            k += 1;
            for c in tris[t].p {
                for &j in &at[&key(c)] {
                    if !seen[j] && tris[j].n.dot(n0) > CAR_MIRROR_COS {
                        seen[j] = true;
                        region.push(j);
                    }
                }
            }
        }
        let area: f32 = region.iter().map(|&t| tris[t].area).sum();
        if area < CAR_MIRROR_MIN_AREA {
            continue;
        }
        let n = region.iter().map(|&t| tris[t].n * tris[t].area).sum::<Vec3>().normalize_or_zero();
        let c = region.iter().map(|&t| (tris[t].p[0] + tris[t].p[1] + tris[t].p[2]) / 3.0 * tris[t].area).sum::<Vec3>() / area;
        if n == Vec3::ZERO || (c - body_centre).dot(n) <= 0.0 {
            continue;
        }
        let u = if n.y.abs() > 0.95 { (Vec3::X - n * n.x).normalize() } else { Vec3::Y.cross(n).normalize() };
        let w = n.cross(u);
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        // the bulge: normal tilt against offset, per axis (sums of x t and x x)
        let mut fit = [0.0f32; 4];
        for &t in &region {
            for (p, vn) in tris[t].p.iter().zip(tris[t].vn) {
                let (a, e) = ((*p - c).dot(u), (*p - c).dot(w));
                b = [b[0].min(a), b[1].min(e), b[2].max(a), b[3].max(e)];
                fit = [fit[0] + a * vn.dot(u), fit[1] + a * a, fit[2] + e * vn.dot(w), fit[3] + e * e];
            }
        }
        let slope = |xt: f32, xx: f32| if xx > 1e-6 { xt / xx } else { 0.0 };
        let curve = (0.5 * (slope(fit[0], fit[1]) + slope(fit[2], fit[3]))).clamp(0.0, CAR_MIRROR_CURVE_MAX);
        // (offsets from `c`, which lies on the plane)
        let centre = c + u * (0.5 * (b[0] + b[2])) + w * (0.5 * (b[1] + b[3]));
        out.push((area, Mirror { centre, normal: n, u, v: w, half: [0.5 * (b[2] - b[0]), 0.5 * (b[3] - b[1])], style: 0, car: None, curve }));
    }
    // (largest first; `order` made them so)
    out.truncate(CAR_MIRRORS_MAX);
    out.into_iter().map(|(_, m)| m).collect()
}

/// The vertex indices (whole triangles, in order) of the non-indexed list `v` that are see-through glass under the
/// styles' rows `params` (`Style::packed`: a frameless style with `see` above 0, as the shader's `glass_hole` reads
/// them): the see-through pass draws these again with the world's light split (#694 phase 2, render.rs `GlassSee`).
pub fn see_indices(v: &[Vertex], params: &[[[f32; 4]; ROWS]]) -> Vec<u32> {
    let see = |e: f32| is_glass(e) && params.get(((e - GLASS_ENV) * STYLE_STEP).round().max(0.0) as usize).is_some_and(|p| p[2][1] > 0.5 && p[2][2] > 0.0);
    v.as_chunks::<3>().0.iter().enumerate().filter(|(_, t)| see(t[0].env)).flat_map(|(k, _)| k as u32 * 3..k as u32 * 3 + 3).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(l: &str) -> Vec<&str> {
        l.split_whitespace().collect()
    }

    #[test]
    fn line_round_trips() {
        let s = parse(&words("Texture REFGLAS Piece 10 2.5 -300 Grid 4 7 Frame 1.5 Tint 0.4 0.6 0.9 Reflect 0.3 Bow 0.05 Reach 120")).unwrap();
        assert_eq!(s.name, "REFGLAS");
        assert_eq!(s.reach, 120.0);
        assert_eq!(s.piece, Some([10.0, 2.5, -300.0]));
        assert_eq!((s.grid, s.frame, s.tint, s.reflect, s.bow), ([4.0, 7.0], 1.5, [0.4, 0.6, 0.9], 0.3, 0.05));
        let t = to_text(&s);
        assert_eq!(parse(&words(&t)[1..]).unwrap(), s);
        // defaults are not written, Grid always is
        assert_eq!(to_text(&Style::new("Refglas2")), "Glass Texture Refglas2 Grid 4 4");
    }

    /// #694 the motortex styles: frameless rows, after the `.fill` ones, and a `.fill` style wins its texture
    #[test]
    fn pack_styles_follow_the_fill() {
        let f = Style { see: 0.6, ..Style::frameless("SHOPWIN") };
        assert_eq!(f.packed()[2], [REACH_DEFAULT, 1.0, 0.6, 0.0]);
        assert_eq!(Style::new("X").packed()[2], [REACH_DEFAULT, 0.0, 0.0, 0.0]);
        let fill = [Style::new("Refglas.iff")];
        let all = with_pack(&fill, &[Style::frameless("REFGLAS"), f.clone()]);
        assert_eq!(all.iter().map(|s| (s.name.as_str(), s.frameless)).collect::<Vec<_>>(), [("Refglas.iff", false), ("SHOPWIN", true)]);
    }

    /// #694 phase 2: only the triangles of a frameless style with see-through above 0 are drawn again
    #[test]
    fn see_through_triangles() {
        let params = [Style::new("A").packed(), Style::frameless("B").packed(), Style { see: 0.6, ..Style::frameless("C") }.packed(), Style { see: 0.6, ..Style::new("D") }.packed()];
        let tri = |env: f32| [Vertex { env, ..bytemuck::Zeroable::zeroed() }; 3];
        let tag = |k: usize| GLASS_ENV + k as f32 / STYLE_STEP;
        let v: Vec<Vertex> = [tri(0.0), tri(tag(2)), tri(tag(0)), tri(tag(1)), tri(tag(3)), tri(tag(2)), tri(tag(9))].concat();
        assert_eq!(see_indices(&v, &params), [3, 4, 5, 15, 16, 17]);
        assert!(see_indices(&v, &[]).is_empty());
    }

    #[test]
    fn bad_lines_are_refused() {
        assert!(parse(&words("Grid 4 7")).is_err());
        assert!(parse(&words("Texture REFGLAS Grid 4")).is_err());
        assert_eq!(parse(&words("Texture REFGLAS Shine 2")).unwrap(), Style::new("REFGLAS"));
        // out of range values are clamped
        let s = parse(&words("Texture A Grid 0 999 Frame 9 Reflect 2 Bow 1 Reach 1")).unwrap();
        assert_eq!((s.grid, s.frame, s.reflect, s.bow, s.reach), ([1.0, 256.0], 4.0, 1.0, 0.2, REACH_RANGE.0));
        assert_eq!(parse(&words("Texture A Reach 9999")).unwrap().reach, REACH_RANGE.1);
    }

    /// #626 phase 2: a live re-tag puts the old `env` back, a piece style takes only its tower, `owner` reads the tag.
    /// Atlantika's `REFGLAS`; skipped without the install.
    #[test]
    fn retag_restores_and_scopes() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("Game").exists() {
            eprintln!("skipped: no installed_game next to the workspace");
            return;
        }
        let mut s = crate::scene::load(&root, 4, &[], &[]).unwrap();
        // (the install's own fill file may have `Glass` lines, applied by the load)
        retag(&[], &mut s);
        let env0: Vec<f32> = s.tris.iter().map(|v| v.env).collect();
        let all = Style { grid: [4.0, 7.0], ..Style::new("REFGLAS") };
        let (params, n_all) = retag(std::slice::from_ref(&all), &mut s);
        assert_eq!(params.len(), 1);
        assert!(n_all > 0);
        let first = (0..s.tris.len() / 3).find(|&ti| owner(&s, ti).is_some()).unwrap();
        assert_eq!(owner(&s, first), Some(0));
        // the first glass triangle's centroid, in game coordinates (z negated)
        let c = (0..3).fold([0.0f32; 3], |a, k| std::array::from_fn(|i| a[i] + s.tris[first * 3 + k].pos[i] / 3.0));
        let piece = Style { piece: Some([c[0], c[1], -c[2]]), ..all.clone() };
        let (_, n_piece) = retag(&[piece], &mut s);
        assert!(n_piece > 0 && n_piece <= n_all, "piece {n_piece} of {n_all}");
        assert_eq!(owner(&s, first), Some(0));
        // texture-wide first, the piece over it: the piece's triangles carry index 1
        let (_, n_both) = retag(&[all.clone(), Style { piece: Some([c[0], c[1], -c[2]]), ..all.clone() }], &mut s);
        assert_eq!(n_both, n_all);
        assert_eq!(owner(&s, first), Some(1));
        // #626 phase 3: the reflection pass's list is those triangles, whole
        assert_eq!(triangles(&s.tris).len(), 3 * n_both);
        let (_, n0) = retag(&[], &mut s);
        assert_eq!(n0, 0);
        assert!(triangles(&s.tris).is_empty());
        assert!(s.tris.iter().map(|v| v.env).eq(env0.iter().copied()), "env not restored");
    }

    /// #800 phase 2: a bent window (a 1.5 m radius cylinder strip over 40 degrees, its axis along z, on the +x side of a
    /// box body) makes a few mirrors facing out, bulging about 1/(2R) (the two axes' mean); the same strip facing in (an inner face) makes none
    #[test]
    fn car_window_mirrors() {
        let r = 1.5f32;
        let vert = |p: Vec3, n: Vec3, env: f32| Vertex { pos: p.to_array(), normal: n.to_array(), env, ..bytemuck::Zeroable::zeroed() };
        let strip = |inward: bool| {
            let mut v = Vec::new();
            let steps = 16;
            for k in 0..steps {
                let (a0, a1) = ((-20.0f32 + 40.0 * k as f32 / steps as f32).to_radians(), (-20.0f32 + 40.0 * (k + 1) as f32 / steps as f32).to_radians());
                let at = |a: f32, z: f32| Vec3::new(r * a.cos(), r * a.sin() + 1.0, z);
                let nrm = |a: f32| if inward { -Vec3::new(a.cos(), a.sin(), 0.0) } else { Vec3::new(a.cos(), a.sin(), 0.0) };
                let q = [(a0, -0.6), (a1, -0.6), (a1, 0.6), (a0, 0.6)];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let t = if inward { [t[0], t[2], t[1]] } else { t };
                    v.extend(t.map(|i| vert(at(q[i].0, q[i].1), nrm(q[i].0), crate::scene::CAR_GLASS_ENV)));
                }
            }
            // the body round it (not glass): its centre near the cylinder's axis
            v.extend([Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.6, 2.0, 2.0), Vec3::new(-1.0, 2.0, 2.0)].map(|p| vert(p, Vec3::Y, 0.0)));
            v
        };
        let m = car_mirrors(&strip(false));
        assert!((2..=5).contains(&m.len()), "{} mirrors", m.len());
        for x in &m {
            assert!(x.normal.x > 0.7 && x.car.is_none(), "{x:?}");
            // (bent along one axis only: the mean of 1/R and 0)
            assert!((x.curve - 0.5 / r).abs() < 0.1, "curve {}", x.curve);
            assert!((x.half[1] - 0.6).abs() < 0.01 || (x.half[0] - 0.6).abs() < 0.01, "{x:?}");
        }
        assert!(car_mirrors(&strip(true)).is_empty());
        // a world mirror's rows do not change; a placed car mirror carries its slot and bulge
        let w = Mirror { centre: Vec3::ONE, normal: Vec3::Z, u: Vec3::X, v: Vec3::Y, half: [1.0, 2.0], style: 3, car: None, curve: 0.0 };
        assert_eq!(w.packed(), [[1.0, 1.0, 1.0, 3.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 2.0]]);
        let p = m[0].placed(glam::Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)), 4);
        assert_eq!((p.packed()[0][3], p.packed()[1][3]), (-5.0, m[0].curve));
        assert!((p.centre - m[0].centre - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn max_round_trips() {
        let s = parse(&words("Texture untextured Piece 1 2 3 Grid 4 4 Max 120")).unwrap();
        assert_eq!(s.max, 120);
        assert_eq!(to_text(&s), "Glass Texture untextured Piece 1 2 3 Grid 4 4 Max 120");
        assert_eq!(parse(&words("Texture untextured Max 999")).unwrap().max, 255);
        assert_eq!(to_text(&Style::new("untextured")), "Glass Texture untextured Grid 4 4");
    }

    /// #626 phase 4: Atlantika's flat-colour tower (world object #213): a piece style takes its dark bands, not the
    /// trim, gives them UVs, and `retag` puts everything back. Skipped without the install.
    #[test]
    fn flat_piece_takes_the_dark_faces() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("Game").exists() {
            eprintln!("skipped: no installed_game next to the workspace");
            return;
        }
        let mut s = crate::scene::load(&root, 4, &[], &[]).unwrap();
        retag(&[], &mut s);
        let before = s.tris.clone();
        // a point on the dark wall facing the camera of the report (game coordinates)
        let st = Style { piece: Some([-6.9, 38.1, -504.7]), ..Style::new("untextured") };
        let (_, n) = retag(std::slice::from_ref(&st), &mut s);
        let tagged: Vec<usize> = (0..s.tris.len() / 3).filter(|&ti| owner(&s, ti).is_some()).collect();
        assert_eq!(tagged.len(), n);
        let all = scope(&s, &Style { max: 255, ..st.clone() });
        println!("tower: {n} dark of {} flat triangles", all.len());
        assert!(n > 0 && n < all.len(), "{n} of {}", all.len());
        for &ti in &tagged {
            assert!(brightness(&s, ti) <= FLAT_MAX);
            let t = &s.tris[ti * 3..ti * 3 + 3];
            assert!(t.iter().all(|v| v.layer < 0.0 && v.pos[1] > 17.0 && v.pos[1] < 55.5), "{ti}: {:?}", t[0].pos);
            assert!(t.iter().any(|v| v.uv != [0.0; 2]) && t.iter().all(|v| v.uv.iter().all(|c| c.abs() < 8.0)));
        }
        retag(&[], &mut s);
        assert!(s.tris.iter().zip(&before).all(|(a, b)| a.env == b.env && a.uv == b.uv), "not restored");
    }

    /// #798 phase 2: glass faces become flat mirrors: one per style, plane and connected piece; other faces are left out
    #[test]
    fn mirrors_group_by_plane_piece_and_style() {
        let tag = |k: usize| GLASS_ENV + k as f32 / STYLE_STEP;
        // a quad in the plane z = z0 facing +z, x0..x0 + 4, y 0..3, as two triangles
        let quad = |x0: f32, z0: f32, env: f32| -> Vec<Vertex> {
            let c = |x: f32, y: f32| Vertex { pos: [x, y, z0], normal: [0.0, 0.0, 1.0], env, ..bytemuck::Zeroable::zeroed() };
            vec![c(x0, 0.0), c(x0 + 4.0, 0.0), c(x0 + 4.0, 3.0), c(x0, 0.0), c(x0 + 4.0, 3.0), c(x0, 3.0)]
        };
        let one = mirrors(&quad(0.0, 5.0, tag(0)));
        assert_eq!(one.len(), 1);
        let m = one[0];
        assert!((m.centre - Vec3::new(2.0, 1.5, 5.0)).length() < 1e-4, "{:?}", m.centre);
        assert!((m.normal - Vec3::Z).length() < 1e-5 && m.u.y.abs() < 1e-5 && m.v.y > 0.99);
        assert!((m.half[0] - 2.0).abs() < 1e-4 && (m.half[1] - 1.5).abs() < 1e-4 && m.style == 0);
        assert_eq!(m.packed()[0][3], 0.0);
        // two quads touching: one mirror; apart in one plane: two; another style on the same plane: its own
        assert_eq!(mirrors(&[quad(0.0, 5.0, tag(0)), quad(4.0, 5.0, tag(0))].concat()).len(), 1);
        assert_eq!(mirrors(&[quad(0.0, 5.0, tag(0)), quad(10.0, 5.0, tag(0))].concat()).len(), 2);
        let two = mirrors(&[quad(0.0, 5.0, tag(0)), quad(4.0, 5.0, tag(3))].concat());
        assert_eq!(two.iter().map(|m| m.style).collect::<Vec<_>>(), [0, 3]);
        // another plane: its own; not glass: none
        assert_eq!(mirrors(&[quad(0.0, 5.0, tag(0)), quad(4.0, 6.0, tag(0))].concat()).len(), 2);
        assert!(mirrors(&quad(0.0, 5.0, 0.0)).is_empty());
        // the world's normal picks the side, whatever the winding
        let mut back = quad(0.0, 5.0, tag(0));
        back.iter_mut().for_each(|v| v.normal = [0.0, 0.0, -1.0]);
        assert!((mirrors(&back)[0].normal + Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn style_index_fits_the_tag() {
        // the shader decodes the index from the fraction and tests the tag as 10.5 < env < 11.5
        let last = GLASS_ENV + (MAX_STYLES - 1) as f32 / STYLE_STEP;
        assert!(last < GLASS_ENV + 0.5 && ((last - GLASS_ENV) * STYLE_STEP).round() as usize == MAX_STYLES - 1);
    }
}
