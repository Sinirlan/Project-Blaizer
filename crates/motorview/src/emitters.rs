//! REMASTER RT emissive lights (#842 phase 1, re-notes/09-remaster.md 9.53.13): the world's lit surfaces (signs, lit
//! windows, tunnel strips) as area lights, built once at load from what the game already marks [design choice, the
//! user's pick]: (A) corners the 1998 bake set to full light (MYW bytes all 250+, `world_selflit`), (B) textures painted
//! lit (`scene::LIT_WINDOW`) and (C) the texture pack's night glow maps (`NAME_e.png`); `EMITTER_EXTRA` adds painted neon to A. Lamp heads (`scene::LIT_LAMP`)
//! keep their own point lights and are left out, as are the textures in `EMITTER_EXCEPT`.
//!
//! Lit triangles are merged into patches (coplanar, connected, same texture and kind), cut into pieces of at most
//! `EMIT_PATCH_MAX`; each patch carries its lit centre, plane frame and extent, the lit area and the mean emitted colours
//! measured from its bright texels, its reach, which side it shines from and whether it may light the world (decision 3:
//! not near a 1998 baked light, whose pool is in the vertex colours already). A static grid over x and z lists, per cell,
//! every patch whose reach touches it. Everything is in view space, like `Scene::tris`.

use crate::scene::{Scene, Vertex, TEX};
use glam::Vec3;
use std::collections::HashMap;

motor_tune::tunable! {
    /// REMASTER RT emissive lights (#842): a texel of a lit picture (self-lit corners, a texture painted lit) counts as glowing at or above this brightness (gamma, its brightest channel).
    /// range: 0.2..0.95
    /// area: Graphics/Ray tracing
    pub EMIT_TEXEL_MIN: f32 = 0.5;
    /// REMASTER RT emissive lights (#842): a texel of a night glow map (`NAME_e.png`) counts as glowing at or above this brightness (gamma, its brightest channel).
    /// range: 0.05..0.9
    /// area: Graphics/Ray tracing
    pub EMIT_GLOW_MIN: f32 = 0.25;
    /// REMASTER RT emissive lights (#842): the largest piece a lit surface is cut into (along its two plane axes); a long tunnel strip becomes a row of lights.
    /// range: 1..16
    /// unit: m
    /// area: Graphics/Ray tracing
    pub EMIT_PATCH_MAX: f32 = 4.0;
    /// REMASTER RT emissive lights (#842): a lit piece with less glowing area than this is no light.
    /// range: 0..1
    /// unit: m²
    /// area: Graphics/Ray tracing
    pub EMIT_AREA_MIN: f32 = 0.05;
    /// REMASTER RT emissive lights (#842): a light's reach ends where its light on a facing white surface has fallen to this (linear, 1 = display white).
    /// range: 0.001..0.1
    /// area: Graphics/Ray tracing
    pub EMIT_REACH_MIN: f32 = 0.01;
    /// REMASTER RT emissive lights (#842): the longest reach of one lit piece.
    /// range: 2..80
    /// unit: m
    /// area: Graphics/Ray tracing
    pub EMIT_REACH_MAX: f32 = 30.0;
    /// REMASTER RT emissive lights (#842, decision 3): a lit piece this close (from its edge) to a 1998 baked light lights only the cars and the scene objects; the world already has that light's pool in its vertex colours. 0 = off: the gate acted on single pieces and left holes in window rows and signs without light on NeoCity, so every piece lights the world.
    /// range: 0..20
    /// unit: m
    /// area: Graphics/Ray tracing
    pub EMIT_BAKED_NEAR: f32 = 0.0;
    /// REMASTER RT emissive lights (#842): a side of a lit piece is open (it shines from it) when fewer than half of the probe rays from it meet the world within this distance [I].
    /// range: 0.1..10
    /// unit: m
    /// area: Graphics/Ray tracing
    pub EMIT_SIDE_PROBE: f32 = 2.0;
    /// REMASTER RT emissive lights (#842): the side of a cell of the light grid (x and z).
    /// range: 2..32
    /// unit: m
    /// area: Graphics/Ray tracing
    pub EMIT_CELL: f32 = 8.0;
    /// REMASTER RT emissive lights (#842): the most lights one grid cell lists (the strongest at its middle); the rest are counted as overflow.
    /// range: 4..64
    /// area: Graphics/Ray tracing
    pub EMIT_CELL_MAX: usize = 24;
}

/// Self-lit or listed textures that are no light (re-notes 09 9.48 survey: `fulpel`, `Towred`, `Gulfons`, `Fas2`, `_hgw69`,
/// `_moskylt` have half or more of their corners at 250+ but are not lamps or windows) [design choice].
const EMITTER_EXCEPT: &[&str] = &["fulpel", "Towred", "Gulfons", "Fas2", "_hgw69", "_moskylt"];

/// Textures the game does not mark lit that are lights all the same: painted-on neon (NeoCity's "CLUB 28" wall), measured like
/// a self-lit face (texel x corner colour as drawn) [design choice, the user's pick].
const EMITTER_EXTRA: &[&str] = &["_club28", "Skylt3", "Skylt2"];

/// (#852) the brightest a glow map's gained channel counts as (gamma): a gain of 8 on a full texel would otherwise make a
/// light 8^2.2 times display white.
const EMIT_GAIN_MAX: f32 = 4.0;

/// Two triangles are one surface when their normals agree to this cosine and each lies this close to the other's plane (m).
const MERGE_COS: f32 = 0.98;
const MERGE_DIST: f32 = 0.05;
/// How far off the surface a side probe starts (m).
const SIDE_LIFT: f32 = 0.03;

/// What marks a surface as lit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A: corners the 1998 bake set to full light (and the textures in `EMITTER_EXTRA`)
    SelfLit = 0,
    /// B: a texture painted lit (`scene::LIT_WINDOW`)
    Window = 1,
    /// C: the texture pack's night glow map
    Glow = 2,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::SelfLit, Kind::Window, Kind::Glow];

    pub fn label(self) -> &'static str {
        match self {
            Kind::SelfLit => "self-lit",
            Kind::Window => "painted lit",
            Kind::Glow => "glow map",
        }
    }
}

/// One lit piece of a surface: a rectangle of light in its plane.
#[derive(Clone, Debug)]
pub struct Patch {
    pub kind: Kind,
    /// index into `Scene::world_textures` (u32::MAX = untextured)
    pub texture: u32,
    /// its world triangles (`Scene::tris` / 3)
    pub tris: Vec<u32>,
    /// the middle of the rectangle round its glowing texels
    pub centre: Vec3,
    /// the side it shines from (unit; with `two_sided` both)
    pub normal: Vec3,
    /// the plane's horizontal axis (unit), the rectangle's u; v = normal × tangent
    pub tangent: Vec3,
    /// the rectangle's half extents along u and v (m), round the glowing texels
    pub half: [f32; 2],
    /// glowing area (m²)
    pub area: f32,
    /// mean emitted colours over the glowing texels (linear): as drawn at the track's own night (texel × corner colour),
    /// the texel alone (a painted-lit picture at a night version, `NIGHT_LIT`), the glow map's texel
    pub own: [f32; 3],
    pub texel: [f32; 3],
    pub glow: [f32; 3],
    /// where its light on a facing white surface has fallen to `EMIT_REACH_MIN` (m), from its centre
    pub reach_full: f32,
    /// (#842 phase 2) `reach_full`, or shorter where the grid needed room (`grid`): where its light ends (the shader's
    /// window reaches 0 there); 0 = no light
    pub reach: f32,
    /// both sides open (a sign standing free)
    pub two_sided: bool,
    /// both sides met the world within `EMIT_SIDE_PROBE` (shines from `normal` anyway)
    pub closed: bool,
    /// may light the world and the fill (decision 3: no 1998 baked light within `EMIT_BAKED_NEAR`)
    pub world: bool,
    /// most of its triangles are hidden in Remaster (water, tree models, hide boxes): no light
    pub hidden: bool,
}

impl Patch {
    /// The colour its light has (linear), by kind: as drawn at the track's own night, the glow map's for kind C.
    pub fn colour(&self) -> [f32; 3] {
        match self.kind {
            Kind::Glow => self.glow,
            Kind::Window if luma(self.texel) > luma(self.own) => self.texel,
            _ => self.own,
        }
    }

    /// (#842 phase 4) The two colours the GPU weighs by the time of day (emissive.wgsl `em_term`, render.rs
    /// `emit_weights`): the own colour (as drawn at the track's own night; the glow map's for kind C) and the texel's (kind B
    /// only: a painted-lit picture at a night version glows to `NIGHT_LIT` x its texel; 0 for A and C).
    pub fn gpu_colours(&self) -> ([f32; 3], [f32; 3]) {
        match self.kind {
            Kind::Glow => (self.glow, [0.0; 3]),
            Kind::Window => (self.own, self.texel),
            Kind::SelfLit => (self.own, [0.0; 3]),
        }
    }

    /// Radiant strength: glowing area × the colour's luma (its light at 1 m on axis is this / π).
    pub fn power(&self) -> f32 {
        self.area * luma(self.colour())
    }
}

/// The light grid: per cell of `cell` m over x and z from `origin` (view space), the patches whose reach touches it.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub origin: [f32; 2],
    pub cell: f32,
    pub dims: [u32; 2],
    /// per cell (row-major, x fastest) the start of its list in `list`; one more entry at the end
    pub start: Vec<u32>,
    pub list: Vec<u32>,
    /// the longest list before the cap, the cells that were over it, the patches whose reach was shortened for it (of
    /// them `gone`: shortened to nothing, no light)
    pub longest: usize,
    pub capped_cells: usize,
    pub shortened: usize,
    pub gone: usize,
}

impl Grid {
    /// The patches listed for the cell holding `p` (view space); empty outside the grid.
    pub fn at(&self, p: Vec3) -> &[u32] {
        if self.cell <= 0.0 {
            return &[];
        }
        let x = ((p.x - self.origin[0]) / self.cell).floor();
        let z = ((p.z - self.origin[1]) / self.cell).floor();
        if x < 0.0 || z < 0.0 || x as u32 >= self.dims[0] || z as u32 >= self.dims[1] {
            return &[];
        }
        let c = z as usize * self.dims[0] as usize + x as usize;
        &self.list[self.start[c] as usize..self.start[c + 1] as usize]
    }
}

/// The track's emitters.
#[derive(Clone, Debug, Default)]
pub struct Emitters {
    pub patches: Vec<Patch>,
    pub grid: Grid,
    /// lit pieces left out for less glowing area than `EMIT_AREA_MIN`
    pub small: usize,
    /// how long `build` took (ms)
    pub build_ms: f32,
}

impl Emitters {
    /// One line for the load stats and the census.
    pub fn summary(&self) -> String {
        let live = || self.patches.iter().filter(|p| !p.hidden);
        let by = |k: Kind| live().filter(|p| p.kind == k).count();
        let g = &self.grid;
        format!(
            "{} emitters ({} self-lit, {} painted lit, {} glow map; {} cars and objects only, {} two-sided, {} hidden, {} too small); grid {}x{} of {:.0} m, longest list {}{}",
            live().count(),
            by(Kind::SelfLit),
            by(Kind::Window),
            by(Kind::Glow),
            live().filter(|p| !p.world).count(),
            live().filter(|p| p.two_sided).count(),
            self.patches.len() - live().count(),
            self.small,
            g.dims[0],
            g.dims[1],
            g.cell,
            g.longest,
            if g.shortened > 0 { format!(", {} cells over the cap ({} reaches shortened, {} to nothing)", g.capped_cells, g.shortened, g.gone) } else { String::new() },
        )
    }

    /// Mark the patches whose triangles are mostly `hidden` and rebuild the grid without them (`Scene::set_hide`).
    pub fn refresh(&mut self, tris: &[Vertex], hidden: impl Fn(usize) -> bool) {
        for p in &mut self.patches {
            let (mut all, mut gone) = (0.0, 0.0);
            for &t in &p.tris {
                let a = tri_area(&tris[3 * t as usize..3 * t as usize + 3]);
                all += a;
                if hidden(t as usize) {
                    gone += a;
                }
            }
            p.hidden = gone > 0.5 * all;
        }
        self.grid = grid(&mut self.patches, EMIT_CELL.get(), EMIT_CELL_MAX.get());
    }
}

/// (#842 phase 2) The emitters as the GPU reads them (emissive.wgsl `em`, one storage buffer of u32, floats as their bits):
/// `PACK_HEAD` words (origin x, origin z, cell, patches; dims x, dims y, where the list starts, where the patches start),
/// the cells' list starts (one more at the end), the list (patch numbers), then `PACK_PATCH` words per patch: centre and
/// reach, normal and flags (kind | two-sided << 2 | lights the world << 3), tangent and half extent along it, the own colour
/// (linear, (#842 phase 4) `Patch::gpu_colours`) and half extent along normal × tangent, glowing area and the texel colour
/// (kind B). An empty grid has dims 0.
pub fn pack(e: &Emitters) -> Vec<u32> {
    let g = &e.grid;
    let f = f32::to_bits;
    let list_at = PACK_HEAD + g.start.len();
    let patch_at = list_at + g.list.len();
    let mut out = Vec::with_capacity(patch_at + e.patches.len() * PACK_PATCH);
    out.extend([f(g.origin[0]), f(g.origin[1]), f(g.cell), e.patches.len() as u32, g.dims[0], g.dims[1], list_at as u32, patch_at as u32]);
    out.extend(&g.start);
    out.extend(&g.list);
    for p in &e.patches {
        let flags = p.kind as u32 | (p.two_sided as u32) << 2 | (p.world as u32) << 3;
        let (c, t) = p.gpu_colours();
        out.extend([f(p.centre.x), f(p.centre.y), f(p.centre.z), f(p.reach)]);
        out.extend([f(p.normal.x), f(p.normal.y), f(p.normal.z), flags]);
        out.extend([f(p.tangent.x), f(p.tangent.y), f(p.tangent.z), f(p.half[0])]);
        out.extend([f(c[0]), f(c[1]), f(c[2]), f(p.half[1])]);
        out.extend([f(p.area), f(t[0]), f(t[1]), f(t[2])]);
    }
    out
}

/// `pack`'s header and per-patch sizes in words (emissive.wgsl `EM_HEAD`, `EM_PATCH`)
pub const PACK_HEAD: usize = 8;
pub const PACK_PATCH: usize = 20;

/// Linear luma (Rec. 709).
pub fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn lin(c: f32) -> f32 {
    c.max(0.0).powf(2.2)
}

fn tri_area(v: &[Vertex]) -> f32 {
    let (a, b, c) = (Vec3::from(v[0].pos), Vec3::from(v[1].pos), Vec3::from(v[2].pos));
    (b - a).cross(c - a).length() * 0.5
}

fn in_list(list: &[&str], name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    list.iter().any(|t| stem.eq_ignore_ascii_case(t))
}

fn excepted(name: &str) -> bool {
    in_list(EMITTER_EXCEPT, name)
}

/// A square RGBA8 picture, sampled nearest with the texture's repeat.
#[derive(Clone, Copy)]
struct Pic<'a> {
    px: &'a [u8],
    size: usize,
}

impl Pic<'_> {
    fn at(&self, uv: [f32; 2]) -> [f32; 4] {
        let s = self.size;
        let x = ((uv[0].rem_euclid(1.0) * s as f32) as usize).min(s - 1);
        let y = ((uv[1].rem_euclid(1.0) * s as f32) as usize).min(s - 1);
        let i = (y * s + x) * 4;
        std::array::from_fn(|k| self.px.get(i + k).map_or(0.0, |&b| b as f32 / 255.0))
    }
}

/// What a triangle's texture gives the measure: its colour picture (the pack's where it has one), its glow map, the
/// World mapping scale (#521; [0, 0] = its own UVs).
struct Look<'a> {
    colour: Option<Pic<'a>>,
    glow: Option<Pic<'a>>,
    /// the glow map's recipe gain (`NAME GlowGain`, #852)
    gain: f32,
    world: [f32; 2],
}

fn look_of<'a>(s: &Src<'a>, layer: f32) -> Look<'a> {
    if layer < 0.0 {
        return Look { colour: None, glow: None, gain: 1.0, world: [0.0; 2] };
    }
    let l = layer.round() as usize;
    let ids = s.pack.map.get(l).copied().unwrap_or([-1; 3]);
    let pic = |px: Option<&'a Vec<u8>>, size: u32| px.filter(|p| p.len() >= (size * size * 4) as usize && size > 0).map(|px| Pic { px, size: size as usize });
    let colour = if ids[0] >= 0 { pic(s.pack.layers.get(ids[0] as usize), s.pack.size) } else { pic(s.layers.get(l), TEX) };
    let glow = (ids[2] >= 0).then(|| pic(s.pack.glow.get(ids[2] as usize), s.pack.glow_size)).flatten();
    let gain = if ids[2] >= 0 { s.pack.glow_gain.get(ids[2] as usize).copied().unwrap_or(1.0) } else { 1.0 };
    Look { colour, glow, gain, world: s.pack.world.get(l).copied().unwrap_or([0.0; 2]) }
}

/// A lit triangle measured: its geometry and the sums over its glowing samples.
struct Lit {
    tri: u32,
    kind: Kind,
    texture: u32,
    normal: Vec3,
    centroid: Vec3,
    area: f32,
    lit_area: f32,
    /// area-weighted sums: glowing centre, own / texel / glow colours (linear)
    at: Vec3,
    own: Vec3,
    texel: Vec3,
    glow: Vec3,
    /// the glowing sample points (for the extent)
    points: Vec<Vec3>,
}

/// The kind of world triangle `t`, None when it is no emitter.
fn kind_of(s: &Src, selflit: &[bool], t: usize, look: &Look) -> Option<Kind> {
    let name = s.world_tri_texture.get(t).and_then(|&i| s.world_textures.get(i as usize)).map(String::as_str);
    let byte = name.map_or(0, crate::scene::night_lit_byte);
    if byte == crate::scene::LIT_LAMP || name.is_some_and(excepted) {
        return None;
    }
    if byte == crate::scene::LIT_WINDOW {
        return Some(Kind::Window);
    }
    let extra = name.is_some_and(|n| in_list(EMITTER_EXTRA, n));
    // (#852) a listed sign the pack gives a night glow map is lit by that map, as it is drawn
    if extra && look.glow.is_some() {
        return Some(Kind::Glow);
    }
    if selflit.get(3 * t..3 * t + 3).is_some_and(|c| c.iter().filter(|&&b| b).count() >= 2) || extra {
        return Some(Kind::SelfLit);
    }
    look.glow.is_some().then_some(Kind::Glow)
}

/// Measure world triangle `t` of kind `kind`: stratified samples over its face, about one per 8 texels of its picture
/// (6 to 210).
fn measure(s: &Src, t: usize, kind: Kind, look: &Look) -> Option<Lit> {
    let v = &s.tris[3 * t..3 * t + 3];
    let p: [Vec3; 3] = std::array::from_fn(|k| Vec3::from(v[k].pos));
    let cross = (p[1] - p[0]).cross(p[2] - p[0]);
    let area = cross.length() * 0.5;
    if area < 1e-6 {
        return None;
    }
    let normal = cross.normalize();
    let world = look.world[0] > 0.0;
    let uv_of = |b: [f32; 3], q: Vec3| -> [f32; 2] {
        if world {
            crate::texpack::world_uv(q.into(), normal.into(), look.world)
        } else {
            std::array::from_fn(|k| v[0].uv[k] * b[0] + v[1].uv[k] * b[1] + v[2].uv[k] * b[2])
        }
    };
    let footprint = {
        let pic = match kind {
            Kind::Glow => look.glow,
            _ => look.colour,
        };
        let size = pic.map_or(TEX as f32, |p| p.size as f32);
        let (a, b, c) = (uv_of([1.0, 0.0, 0.0], p[0]), uv_of([0.0, 1.0, 0.0], p[1]), uv_of([0.0, 0.0, 1.0], p[2]));
        (((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5 * size * size).max(area * 16.0)
    };
    let target = (footprint / 8.0).clamp(6.0, 210.0);
    let rows = ((2.0 * target).sqrt() as usize).clamp(3, 20);
    let count = rows * (rows + 1) / 2;
    let w = area / count as f32;
    let mut lit = Lit { tri: t as u32, kind, texture: s.world_tri_texture.get(t).copied().unwrap_or(u32::MAX), normal, centroid: (p[0] + p[1] + p[2]) / 3.0, area, lit_area: 0.0, at: Vec3::ZERO, own: Vec3::ZERO, texel: Vec3::ZERO, glow: Vec3::ZERO, points: Vec::new() };
    for i in 0..rows {
        for j in 0..rows - i {
            // the barycentric middle of each small triangle of the stratification
            let (b1, b2) = ((i as f32 + 1.0 / 3.0) / rows as f32, (j as f32 + 1.0 / 3.0) / rows as f32);
            let b = [1.0 - b1 - b2, b1, b2];
            let q = p[0] * b[0] + p[1] * b[1] + p[2] * b[2];
            let uv = uv_of(b, q);
            let corner: [f32; 3] = std::array::from_fn(|k| (v[0].color[k] * b[0] + v[1].color[k] * b[1] + v[2].color[k] * b[2]).min(1.0));
            let tx = look.colour.map_or([1.0; 4], |c| c.at(uv));
            if look.colour.is_some() && tx[3] < 0.5 {
                continue; // colour key: a hole
            }
            let gl = look.glow.map_or([0.0; 4], |g| g.at(uv));
            let glowing = match kind {
                Kind::Glow => gl[..3].iter().copied().fold(0.0, f32::max) >= EMIT_GLOW_MIN.get(),
                _ => tx[..3].iter().copied().fold(0.0, f32::max) >= EMIT_TEXEL_MIN.get(),
            };
            if !glowing {
                continue;
            }
            lit.lit_area += w;
            lit.at += q * w;
            lit.own += Vec3::from_array(std::array::from_fn(|k| lin(tx[k] * corner[k]))) * w;
            lit.texel += Vec3::from_array(std::array::from_fn(|k| lin(tx[k]))) * w;
            lit.glow += Vec3::from_array(std::array::from_fn(|k| lin((gl[k] * look.gain).min(EMIT_GAIN_MAX)))) * w;
            lit.points.push(q);
        }
    }
    (lit.lit_area > 0.0).then_some(lit)
}

/// Union-find with path halving.
fn root(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

/// The plane's horizontal axis (u) for normal `n`; x for a level face.
fn tangent_of(n: Vec3) -> Vec3 {
    let h = Vec3::Y.cross(n);
    if h.length_squared() > 1e-6 { h.normalize() } else { Vec3::X }
}

/// What the build reads of a scene (a test makes one by hand).
pub(crate) struct Src<'a> {
    pub tris: &'a [Vertex],
    pub world_tri_texture: &'a [u32],
    pub world_textures: &'a [String],
    pub layers: &'a [Vec<u8>],
    pub pack: &'a crate::texpack::Pack,
    pub lights: &'a [crate::scene::ViewLight],
}

/// Build the emitters of a loaded scene. `selflit`: per world corner (`Scene::tris`), whether its MYW bytes are all 250+.
pub fn build(sc: &Scene, selflit: &[bool]) -> Emitters {
    let s = &Src { tris: &sc.tris, world_tri_texture: &sc.world_tri_texture, world_textures: &sc.world_textures, layers: &sc.layers, pack: &sc.pack, lights: &sc.point_lights.lights };
    build_from(s, selflit)
}

pub(crate) fn build_from(s: &Src, selflit: &[bool]) -> Emitters {
    let started = std::time::Instant::now();
    let world_tris = selflit.len() / 3;
    // measure every lit triangle (in parallel: tens of thousands of samples on the city tracks)
    let ids: Vec<(usize, Kind)> = (0..world_tris).filter_map(|t| kind_of(s, selflit, t, &look_of(s, s.tris[3 * t].layer)).map(|k| (t, k))).collect();
    let lit: Vec<Lit> = crate::scene::par_map(&ids, |&(t, k)| measure(s, t, k, &look_of(s, s.tris[3 * t].layer)))
    .into_iter()
    .flatten()
    .collect();
    let mut out = merge(s, lit);
    out.build_ms = started.elapsed().as_secs_f32() * 1e3;
    out
}

/// Join the measured triangles into surfaces, cut them into pieces and finish each piece as a patch; then the sides, the
/// world gate and the grid.
fn merge(s: &Src, lit: Vec<Lit>) -> Emitters {
    // triangles sharing a corner position (exact: an object's polygons share its vertex list)
    let mut by_pos: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for (i, l) in lit.iter().enumerate() {
        for v in &s.tris[3 * l.tri as usize..3 * l.tri as usize + 3] {
            by_pos.entry(v.pos.map(f32::to_bits)).or_default().push(i);
        }
    }
    let same = |a: &Lit, b: &Lit| {
        a.kind == b.kind
            && a.texture == b.texture
            && a.normal.dot(b.normal).abs() >= MERGE_COS
            && a.normal.dot(b.centroid - a.centroid).abs() <= MERGE_DIST
            && b.normal.dot(a.centroid - b.centroid).abs() <= MERGE_DIST
    };
    let mut up: Vec<usize> = (0..lit.len()).collect();
    for list in by_pos.values() {
        for (k, &a) in list.iter().enumerate() {
            for &b in &list[k + 1..] {
                if same(&lit[a], &lit[b]) {
                    let (ra, rb) = (root(&mut up, a), root(&mut up, b));
                    if ra != rb {
                        up[rb] = ra;
                    }
                }
            }
        }
    }
    // surfaces, each cut into pieces of `EMIT_PATCH_MAX` along its plane axes (by triangle centroid)
    let mut surfaces: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..lit.len() {
        surfaces.entry(root(&mut up, i)).or_default().push(i);
    }
    let piece = EMIT_PATCH_MAX.get().max(0.25);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut keys: Vec<usize> = surfaces.keys().copied().collect();
    keys.sort_unstable(); // a stable order (HashMap iteration is not)
    for k in keys {
        let members = &surfaces[&k];
        let n = members.iter().fold(Vec3::ZERO, |acc, &i| acc + lit[i].normal * lit[i].area * lit[i].normal.dot(lit[members[0]].normal).signum());
        let n = n.normalize_or(lit[members[0]].normal);
        let (t, b) = (tangent_of(n), n.cross(tangent_of(n)));
        let mut cut: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for &i in members {
            let c = lit[i].centroid;
            cut.entry(((c.dot(t) / piece).floor() as i32, (c.dot(b) / piece).floor() as i32)).or_default().push(i);
        }
        let mut cells: Vec<_> = cut.into_iter().collect();
        cells.sort_unstable_by_key(|(key, _)| *key);
        groups.extend(cells.into_iter().map(|(_, g)| g));
    }
    let mut out = Emitters::default();
    for g in groups {
        let first = &lit[g[0]];
        let lit_area: f32 = g.iter().map(|&i| lit[i].lit_area).sum();
        if lit_area < EMIT_AREA_MIN.get() {
            out.small += 1;
            continue;
        }
        let sum = |f: &dyn Fn(&Lit) -> Vec3| g.iter().fold(Vec3::ZERO, |acc, &i| acc + f(&lit[i])) / lit_area;
        let mean = sum(&|l| l.at);
        let normal = g.iter().fold(Vec3::ZERO, |acc, &i| acc + lit[i].normal * lit[i].lit_area * lit[i].normal.dot(first.normal).signum()).normalize_or(first.normal);
        let tangent = tangent_of(normal);
        let bit = normal.cross(tangent);
        // the extent round the glowing samples, half a sample's spacing added (about the root of the area per sample)
        let spacing = g.iter().map(|&i| (lit[i].area / (lit[i].points.len().max(1) as f32 * 2.0)).sqrt()).fold(0.0f32, f32::max);
        // the box of the glowing samples in the plane (the mean of a triangle's samples is off its middle: a rectangle
        // round the mean overshot a window row by 1-2 m)
        let (lo, hi) = g.iter().flat_map(|&i| lit[i].points.iter()).fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), q| {
            let d = *q - mean;
            let (u, v) = (d.dot(tangent), d.dot(bit));
            ([lo[0].min(u), lo[1].min(v)], [hi[0].max(u), hi[1].max(v)])
        });
        let centre = mean + tangent * (lo[0] + hi[0]) * 0.5 + bit * (lo[1] + hi[1]) * 0.5;
        let half = [(hi[0] - lo[0]) * 0.5, (hi[1] - lo[1]) * 0.5];
        let colour = |v: Vec3| v.to_array();
        let mut p = Patch {
            kind: first.kind,
            texture: first.texture,
            tris: g.iter().map(|&i| lit[i].tri).collect(),
            centre,
            normal,
            tangent,
            half: half.map(|h| (h + spacing * 0.5).max(0.05)),
            area: lit_area,
            own: colour(sum(&|l| l.own)),
            texel: colour(sum(&|l| l.texel)),
            glow: colour(sum(&|l| l.glow)),
            reach_full: 0.0,
            reach: 0.0,
            two_sided: false,
            closed: false,
            world: true,
            hidden: false,
        };
        // reach: the light of a small source, power / (π d²), down to `EMIT_REACH_MIN`; never inside its own rectangle
        let r = (p.power() / (std::f32::consts::PI * EMIT_REACH_MIN.get().max(1e-5))).sqrt();
        p.reach_full = r.min(EMIT_REACH_MAX.get()).max(p.half[0].hypot(p.half[1]));
        p.reach = p.reach_full;
        out.patches.push(p);
    }
    sides(s, &mut out.patches);
    world_gate(s, &mut out.patches, EMIT_BAKED_NEAR.get());
    out.grid = grid(&mut out.patches, EMIT_CELL.get(), EMIT_CELL_MAX.get());
    out
}

/// Which side each patch shines from [I]: probe rays along both normals from its centre and four inner points; a side is
/// open when fewer than half of them meet the world within `EMIT_SIDE_PROBE`. Both open: two-sided; only the back open: the
/// normal turns round; both shut: kept as it is (`closed`).
fn sides(s: &Src, patches: &mut [Patch]) {
    if patches.is_empty() {
        return;
    }
    let world_tris = s.world_tri_texture.len().min(s.tris.len() / 3);
    let bvh = crate::probes::Bvh::new((0..world_tris).map(|t| std::array::from_fn(|k| Vec3::from(s.tris[3 * t + k].pos))).collect());
    let reach = EMIT_SIDE_PROBE.get();
    for p in patches {
        let bit = p.normal.cross(p.tangent);
        let pts = [Vec3::ZERO, p.tangent * 0.5 * p.half[0], -p.tangent * 0.5 * p.half[0], bit * 0.5 * p.half[1], -bit * 0.5 * p.half[1]].map(|d| p.centre + d);
        let open = |n: Vec3| pts.iter().filter(|&&q| bvh.cast(q + n * SIDE_LIFT, n, reach).is_some()).count() * 2 < pts.len();
        let (front, back) = (open(p.normal), open(-p.normal));
        match (front, back) {
            (true, true) => p.two_sided = true,
            (false, true) => {
                p.normal = -p.normal;
                p.tangent = tangent_of(p.normal);
            }
            (false, false) => p.closed = true,
            (true, false) => {}
        }
    }
}

/// Decision 3 (the user's pick; off by default since the NeoCity fix, `EMIT_BAKED_NEAR` 0): a patch whose rectangle comes
/// within `near` of a positive 1998 light lights only the cars and the scene objects.
fn world_gate(s: &Src, patches: &mut [Patch], near: f32) {
    if near <= 0.0 {
        return; // off (the default): every patch lights the world
    }
    for p in patches {
        let r = p.half[0].hypot(p.half[1]);
        p.world = !s.lights.iter().filter(|l| l.scale > 0.0).any(|l| (l.pos.distance(p.centre) - r).max(0.0) <= near);
    }
}

/// The light grid over the shown patches: each listed in every cell its reach (a sphere, taken flat on x and z) touches.
/// (#842 phase 2) A cell over `cap` keeps its `cap` strongest at its middle (`power / d²`, d at least 1 m); the reach of
/// each of the others is shortened to end before the cell (from `reach_full`, every build), so it is listed nowhere its
/// light falls short of [design choice]: a patch's light then depends on its own reach alone, and every cell inside it
/// lists it, so no cell border can show in the light (a dropped list entry would cut it off at the border). One round
/// is enough: a shorter reach only takes a patch out of lists.
fn grid(patches: &mut [Patch], cell: f32, cap: usize) -> Grid {
    let cell = cell.max(0.5);
    for p in patches.iter_mut() {
        p.reach = p.reach_full;
    }
    // the frame round the full reaches, kept when they are shortened (the cells must stay where they were)
    let live = || patches.iter().filter(|p| !p.hidden && p.reach > 0.0);
    if live().next().is_none() {
        return Grid { cell, ..Default::default() };
    }
    let (lo, hi) = live().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| {
        ([lo[0].min(p.centre.x - p.reach), lo[1].min(p.centre.z - p.reach)], [hi[0].max(p.centre.x + p.reach), hi[1].max(p.centre.z + p.reach)])
    });
    let dims = [((hi[0] - lo[0]) / cell).ceil().max(1.0) as u32, ((hi[1] - lo[1]) / cell).ceil().max(1.0) as u32];
    let lists = |patches: &[Patch]| -> Vec<Vec<(f32, u32)>> {
        let live: Vec<(usize, &Patch)> = patches.iter().enumerate().filter(|(_, p)| !p.hidden && p.reach > 0.0).collect();
        let mut cells: Vec<Vec<(f32, u32)>> = vec![Vec::new(); (dims[0] * dims[1]) as usize];
        for &(i, p) in &live {
            let x0 = ((p.centre.x - p.reach - lo[0]) / cell).floor().max(0.0) as u32;
            let x1 = (((p.centre.x + p.reach - lo[0]) / cell).floor() as u32).min(dims[0] - 1);
            let z0 = ((p.centre.z - p.reach - lo[1]) / cell).floor().max(0.0) as u32;
            let z1 = (((p.centre.z + p.reach - lo[1]) / cell).floor() as u32).min(dims[1] - 1);
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let (cx0, cz0) = (lo[0] + x as f32 * cell, lo[1] + z as f32 * cell);
                    // the nearest point of the cell to the patch
                    let (nx, nz) = (p.centre.x.clamp(cx0, cx0 + cell), p.centre.z.clamp(cz0, cz0 + cell));
                    if (nx - p.centre.x).hypot(nz - p.centre.z) > p.reach {
                        continue;
                    }
                    let d2 = (cx0 + cell * 0.5 - p.centre.x).powi(2) + (cz0 + cell * 0.5 - p.centre.z).powi(2);
                    cells[(z * dims[0] + x) as usize].push((p.power() / d2.max(1.0), i as u32));
                }
            }
        }
        cells
    };
    let cells = lists(patches);
    let (mut longest, mut capped_cells) = (0, 0);
    let mut cut = vec![false; patches.len()];
    for (k, c) in cells.iter().enumerate() {
        longest = longest.max(c.len());
        if c.len() <= cap {
            continue;
        }
        capped_cells += 1;
        let mut c = c.clone();
        c.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let (cx0, cz0) = (lo[0] + (k as u32 % dims[0]) as f32 * cell, lo[1] + (k as u32 / dims[0]) as f32 * cell);
        for &(_, i) in &c[cap..] {
            let p = &mut patches[i as usize];
            let (nx, nz) = (p.centre.x.clamp(cx0, cx0 + cell), p.centre.z.clamp(cz0, cz0 + cell));
            // (just short of the cell; the cell holding its centre: nothing)
            p.reach = p.reach.min(((nx - p.centre.x).hypot(nz - p.centre.z) * 0.999 - 1e-3).max(0.0));
            cut[i as usize] = true;
        }
    }
    let cells = if capped_cells > 0 { lists(patches) } else { cells };
    let mut g = Grid { origin: lo, cell, dims, start: Vec::with_capacity(cells.len() + 1), longest, capped_cells, ..Default::default() };
    g.shortened = cut.iter().filter(|&&c| c).count();
    g.gone = patches.iter().zip(&cut).filter(|(p, &c)| c && p.reach <= 0.0).count();
    for mut c in cells {
        g.start.push(g.list.len() as u32);
        debug_assert!(c.len() <= cap);
        c.sort_unstable_by_key(|e| e.1);
        g.list.extend(c.into_iter().map(|e| e.1));
    }
    g.start.push(g.list.len() as u32);
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ViewLight;
    use crate::texpack::Pack;

    /// Layers: 0 all bright, 1 bright on its left half (u < 0.5) only, 2 dark.
    fn layers() -> Vec<Vec<u8>> {
        let n = TEX as usize;
        let mut half = vec![0u8; n * n * 4];
        for (i, px) in half.chunks_mut(4).enumerate() {
            let v = if i % n < n / 2 { 240 } else { 20 };
            px.copy_from_slice(&[v, v, v, 255]);
        }
        vec![[240u8, 240, 240, 255].repeat(n * n), half, [20u8, 20, 20, 255].repeat(n * n)]
    }

    const NAMES: [&str; 5] = ["Startwin.iff", "Lamp1.iff", "plain.iff", "fulpel.iff", "_club28.iff"];

    /// A wall in the x-y plane at depth `z` from `x0` to `x1`, 0..`h` high, UVs 0..1 across, as two triangles.
    fn wall(x0: f32, x1: f32, h: f32, z: f32, layer: f32) -> Vec<Vertex> {
        let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, z], uv: [u, w], color: [0.5, 0.5, 0.5, 1.0], layer, normal: [0.0, 0.0, 1.0], env: 0.0 };
        vec![v(x0, 0.0, 0.0, 1.0), v(x1, 0.0, 1.0, 1.0), v(x1, h, 1.0, 0.0), v(x0, 0.0, 0.0, 1.0), v(x1, h, 1.0, 0.0), v(x0, h, 0.0, 0.0)]
    }

    /// Build from `tris` (texture of each triangle from `tex`, every corner self-lit if `selflit`) with `lights`.
    fn run(tris: &[Vertex], tex: &[u32], selflit: bool, lights: &[ViewLight]) -> Emitters {
        let names: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
        let layers = layers();
        let pack = Pack::default();
        let s = Src { tris, world_tri_texture: tex, world_textures: &names, layers: &layers, pack: &pack, lights };
        build_from(&s, &vec![selflit; tris.len()])
    }

    #[test]
    fn adjacent_coplanar_triangles_merge_into_one_patch() {
        let mut t = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        t.extend(wall(2.0, 3.5, 1.0, 0.0, 0.0));
        let e = run(&t, &[0; 4], false, &[]);
        assert_eq!(e.patches.len(), 1, "{:?}", e.summary());
        let p = &e.patches[0];
        assert_eq!((p.kind, p.tris.len()), (Kind::Window, 4));
        assert!((p.area - 3.5).abs() < 0.05, "area {}", p.area);
        assert!((p.centre.x - 1.75).abs() < 0.05 && (p.centre.y - 0.5).abs() < 0.05, "centre {:?}", p.centre);
        assert!((p.half[0] - 1.75).abs() < 0.1 && (p.half[1] - 0.5).abs() < 0.1, "half {:?}", p.half);
        // texel 240 times the corner colour 0.5, in linear light
        let own = (240.0f32 / 255.0 * 0.5).powf(2.2);
        assert!((p.own[0] - own).abs() < 1e-3 && (p.texel[0] - (240.0f32 / 255.0).powf(2.2)).abs() < 1e-3, "{:?} {:?}", p.own, p.texel);
        assert!(p.reach > p.half[0] && p.reach <= EMIT_REACH_MAX.get());
    }

    #[test]
    fn only_bright_texels_count() {
        let e = run(&wall(0.0, 2.0, 1.0, 0.0, 1.0), &[0; 2], false, &[]);
        let p = &e.patches[0];
        assert!((p.area - 1.0).abs() < 0.1, "half of 2 m² glows: {}", p.area);
        assert!((p.centre.x - 0.5).abs() < 0.1, "the lit left half's middle: {:?}", p.centre);
        assert!(run(&wall(0.0, 2.0, 1.0, 0.0, 2.0), &[0; 2], false, &[]).patches.is_empty(), "a dark picture is no light");
    }

    #[test]
    fn lamps_exceptions_and_unmarked_faces_are_left_out() {
        let w = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        assert!(run(&w, &[1; 2], true, &[]).patches.is_empty(), "a lamp head keeps its own light");
        assert!(run(&w, &[3; 2], true, &[]).patches.is_empty(), "an excepted texture");
        assert!(run(&w, &[2; 2], false, &[]).patches.is_empty(), "nothing marks it lit");
        let e = run(&w, &[2; 2], true, &[]);
        assert_eq!(e.patches.iter().map(|p| p.kind).collect::<Vec<_>>(), [Kind::SelfLit]);
        let e = run(&w, &[4; 2], false, &[]);
        assert_eq!(e.patches.iter().map(|p| p.kind).collect::<Vec<_>>(), [Kind::SelfLit], "an extra is lit without corners marked");
    }

    #[test]
    fn long_surfaces_are_cut_into_pieces() {
        let e = run(&wall(0.0, 12.0, 1.0, 0.0, 0.0), &[0; 2], false, &[]);
        // two triangles: cut by their centroids, so at most one piece per triangle here
        assert!(e.patches.len() == 2, "{}", e.patches.len());
        let mut t = Vec::new();
        for k in 0..12 {
            t.extend(wall(k as f32, k as f32 + 1.0, 1.0, 0.0, 0.0));
        }
        let e = run(&t, &[0; 24], false, &[]);
        assert_eq!(e.patches.len(), (12.0 / EMIT_PATCH_MAX.get()).ceil() as usize);
        assert!(e.patches.iter().all(|p| p.half[0] <= EMIT_PATCH_MAX.get() * 0.5 + 0.2), "{:?}", e.patches.iter().map(|p| p.half).collect::<Vec<_>>());
    }

    #[test]
    fn rectangles_stay_inside_the_lit_surface() {
        let e = run(&wall(0.0, 12.0, 1.0, 0.0, 0.0), &[0; 2], false, &[]);
        for p in &e.patches {
            let u = p.tangent * p.half[0];
            for x in [(p.centre - u).x, (p.centre + u).x] {
                assert!((-0.3..=12.3).contains(&x), "rectangle reaches x {x}: {:?} {:?}", p.centre, p.half);
            }
        }
    }

    #[test]
    fn a_face_on_a_wall_shines_away_from_it() {
        // a free-standing sign: both sides open
        let e = run(&wall(0.0, 2.0, 1.0, 0.0, 0.0), &[0; 2], false, &[]);
        assert!(e.patches[0].two_sided);
        // the same sign 0.5 m in front of a dark wall (a large dark face at z = -0.5): it shines towards +z
        let mut t = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        t.extend(wall(-5.0, 7.0, 6.0, -0.5, 2.0).into_iter().map(|mut v| {
            v.pos[1] -= 2.0;
            v
        }));
        let e = run(&t, &[0, 0, 2, 2], false, &[]);
        let p = &e.patches[0];
        assert!(!p.two_sided && p.normal.z > 0.99, "{:?}", p.normal);
        // and behind it: towards -z
        let mut t = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        t.extend(wall(-5.0, 7.0, 6.0, 0.5, 2.0).into_iter().map(|mut v| {
            v.pos[1] -= 2.0;
            v
        }));
        let p = &run(&t, &[0, 0, 2, 2], false, &[]).patches[0];
        assert!(!p.two_sided && p.normal.z < -0.99 && p.tangent.dot(p.normal).abs() < 1e-4, "{:?}", p.normal);
    }

    #[test]
    fn a_patch_near_a_baked_light_leaves_the_world_alone() {
        let w = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        let light = |x: f32, scale: f32| ViewLight { pos: Vec3::new(x, 0.5, 1.0), range: 10.0, rgb: [1.0; 3], scale };
        let gated = |lights: &[ViewLight], near: f32| {
            let mut e = run(&w, &[0; 2], false, &[]);
            let names: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
            let (layers, pack) = (layers(), Pack::default());
            let s = Src { tris: &w, world_tri_texture: &[0; 2], world_textures: &names, layers: &layers, pack: &pack, lights };
            world_gate(&s, &mut e.patches, near);
            e.patches[0].world
        };
        assert!(gated(&[], 4.0));
        assert!(!gated(&[light(3.0, 1.0)], 4.0), "a 1998 light 1-2 m off");
        assert!(gated(&[light(3.0, -1.0)], 4.0), "a negative (shade) light does not count");
        assert!(gated(&[light(40.0, 1.0)], 4.0), "a light far away");
        assert!(gated(&[light(3.0, 1.0)], 0.0), "gate off (the default)");
        assert!(run(&w, &[0; 2], false, &[light(1.0, 1.0)]).patches[0].world, "the default lets every piece light the world");
    }

    #[test]
    fn the_grid_lists_a_patch_within_its_reach_only() {
        let mut t = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        t.extend(wall(200.0, 202.0, 1.0, 0.0, 0.0));
        let e = run(&t, &[0; 4], false, &[]);
        assert_eq!(e.patches.len(), 2);
        let (a, b) = (&e.patches[0], &e.patches[1]);
        let near = |p: &Patch, at: Vec3| e.grid.at(at).contains(&(e.patches.iter().position(|q| std::ptr::eq(q, p)).unwrap() as u32));
        assert!(near(a, a.centre) && near(b, b.centre));
        assert!(near(a, a.centre + Vec3::Z * (a.reach * 0.6)));
        let far = a.centre + Vec3::X * (a.reach + e.grid.cell * 1.5);
        assert!(!near(a, far), "reach {} cell {}", a.reach, e.grid.cell);
        assert!(e.grid.at(Vec3::new(1e5, 0.0, 0.0)).is_empty());
        // hidden: gone from the grid
        let mut e2 = e.clone();
        e2.refresh(&t, |i| i < 2);
        assert!(e2.patches[0].hidden && !e2.patches[1].hidden && !e2.grid.at(a.centre).contains(&0));
    }

    #[test]
    fn a_full_cell_shortens_reaches_and_keeps_the_strongest() {
        // three walls side by side, a cap of 2: one of them loses its reach over the shared cells
        let mut t = wall(0.0, 2.0, 1.0, 0.0, 0.0);
        t.extend(wall(3.0, 5.0, 1.0, 0.0, 0.0));
        t.extend(wall(6.0, 8.0, 1.0, 0.0, 0.0));
        let mut e = run(&t, &[0; 6], false, &[]);
        // (the middle wall crosses a cut line of `EMIT_PATCH_MAX`: 3 or 4 pieces)
        assert!(e.patches.len() >= 3);
        e.grid = grid(&mut e.patches, 4.0, 2);
        assert!(e.grid.capped_cells > 0 && e.grid.shortened > 0, "{:?}", e.grid);
        assert!(e.grid.start.windows(2).all(|w| w[1] - w[0] <= 2));
        // every point within a patch's (shortened) reach lists it: no seam
        for (i, p) in e.patches.iter().enumerate() {
            assert!(p.reach <= p.reach_full);
            for k in 0..64 {
                let a = k as f32 * std::f32::consts::TAU / 64.0;
                let q = p.centre + Vec3::new(a.cos(), 0.0, a.sin()) * p.reach * 0.98;
                assert!(p.reach <= 0.0 || e.grid.at(q).contains(&(i as u32)), "patch {i} missing at {q}");
            }
        }
        // a rebuild starts from the full reaches again
        let again = grid(&mut e.patches, 4.0, 2);
        assert_eq!(again.list, e.grid.list);
    }

    #[test]
    fn the_shader_reads_the_pack_with_the_same_sizes() {
        let wgsl = include_str!("emissive.wgsl");
        assert!(wgsl.contains(&format!("const EM_HEAD: u32 = {PACK_HEAD}u;")) && wgsl.contains(&format!("const EM_PATCH: u32 = {PACK_PATCH}u;")));
    }

    #[test]
    fn pack_lays_out_the_grid_and_the_patches() {
        let e = run(&wall(0.0, 2.0, 1.0, 0.0, 0.0), &[0; 2], false, &[]);
        let w = pack(&e);
        let (list_at, patch_at) = (w[6] as usize, w[7] as usize);
        assert_eq!((w[3], w[4], w[5]), (1, e.grid.dims[0], e.grid.dims[1]));
        assert_eq!(&w[PACK_HEAD..list_at], &e.grid.start[..]);
        assert_eq!(&w[list_at..patch_at], &e.grid.list[..]);
        assert_eq!(w.len(), patch_at + PACK_PATCH);
        let p = &e.patches[0];
        let f = |k: usize| f32::from_bits(w[patch_at + k]);
        assert_eq!((f(0), f(2), f(3)), (p.centre.x, p.centre.z, p.reach));
        assert_eq!(w[patch_at + 7] & 3, p.kind as u32);
        assert_eq!((f(11), f(15), f(16)), (p.half[0], p.half[1], p.area));
        let (c, t) = p.gpu_colours();
        assert_eq!(([f(12), f(13), f(14)], [f(17), f(18), f(19)]), (c, t));
        assert_eq!(pack(&Emitters::default())[4..6], [0, 0]);
    }
}
