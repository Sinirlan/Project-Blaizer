//! REMASTER water (re-notes/12-world-fill.md 12.8): a procedural surface that replaces the
//! original's flat water texture. The original has no animated water, so Classic keeps the
//! texture; Remaster draws these meshes with `vs_water` / `fs_water` (shader.wgsl).
//!
//! Two kinds of body, both in `remaster/fill/trackNN.fill` next to the fill pieces:
//! ```text
//! Water Texture WATT Style ocean [params]                    # every world polygon with this texture
//! Water Texture WATT+Sandv2 ...                              # + the flat Sandv2 at WATT's levels
//! Water Texture WATT+Sandv2+untextured ...                   # + the flat untextured polygons at those levels (#456)
//! Water Texture WATT Piece x y z Style still                 # only the connected piece of WATT at that point
//! Water Area Level y Point x z Point x z ... Style still     # a new flat area (Atlantika's sea)
//! Water Area ... Bed Sandv2                                  # + a sloping bottom in that world texture
//! params: Deep r g b  Shallow r g b  Clarity 0..1  WaveHeight m  WaveLength m  Speed m/s
//!         Direction deg  Chop 0..1  Foam 0..1  Reflect 0..1
//!         Shore r g b  Visibility m  Extinction m  Refraction 0..1  BedDepth m
//!         Tiling x  Normals 0..1  ShoreFoam m  FoamHeight m  Caustics 0..1   (re-notes/16-water.md)
//! texture bodies only: FillHoles m²  Extend m   (re-notes/16-water.md "Atlantika as built")
//! ```
//! A `Piece` body takes the connected piece of its texture under the point; a body of the same texture
//! without `Piece` keeps the rest (re-notes/16-water.md "Pieces").
//! `Style` sets the defaults, a parameter overrides it. Coordinates are game coordinates.
//! At most `MAX_BODIES` bodies (the shader reads them from the globals).

use crate::scene::{Scene, Vertex};

pub const MAX_BODIES: usize = 4;
/// vec4 rows per body in the shader's globals (`Params::packed`)
pub const ROWS: usize = 7;
/// `Vertex::env` of a water vertex is `WATER_ENV + body index`
pub const WATER_ENV: f32 = 16.0;
/// longest triangle edge of an ocean surface (metres) on and near the track: the vertex shader displaces the mesh.
/// Farther out the limit grows (`EdgeLimit`), and water over `WATER_TRIS` is coarsened as a whole (#523).
const OCEAN_EDGE: f32 = 4.0;
/// how far (metres, XZ) outside the world's bounds the ocean keeps `OCEAN_EDGE` [design choice]
const NEAR: f32 = 50.0;
/// beyond `NEAR`, the edge limit grows by one `OCEAN_EDGE` per this many metres [design choice]
const GROWTH: f32 = 100.0;
/// most triangles of all bodies' surfaces together (and of their beds): they share one vertex buffer, which must stay
/// under wgpu's 256 MiB limit (#523: a 3 km area at 4 m was 704 MB and not drawn); a 3 km ocean around track 2 is
/// ~850k and keeps its 4 m swells by the track [design choice]
const WATER_TRIS: usize = 1_200_000;
/// how close (metres) an extra texture's triangle must lie to a level of the water's own to join it
const LEVEL_TOLERANCE: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Still,
    Ocean,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub style: Style,
    pub deep: [f32; 3],
    pub shallow: [f32; 3],
    pub clarity: f32,
    pub wave_height: f32,
    pub wave_length: f32,
    pub speed: f32,
    pub direction: f32,
    pub chop: f32,
    pub foam: f32,
    pub reflect: f32,
    /// surface colour in the shallows near the shore (tuxalin `_ShoreColor`)
    pub shore: [f32; 3],
    /// how far down (along the view) the bottom stays visible, metres
    pub visibility: f32,
    /// vertical depth at which the colour is all `deep`, metres (red goes at 0.4 of it, blue at 1.6)
    pub extinction: f32,
    /// how far the ripples bend the view of the bottom, 0..1
    pub refraction: f32,
    /// depth of the generated bed under a texture body, metres (0 = none: bottomless)
    pub bed_depth: f32,
    /// normal map repeats per 20 m (tuxalin `_TextureTiling`)
    pub tiling: f32,
    /// how much the normal map tilts the surface, 0..1 (tuxalin `_NormalIntensity`)
    pub normals: f32,
    /// width of the foam band at the shore, metres of water depth (tuxalin `_FoamRanges.x`)
    pub shore_foam: f32,
    /// swell height above the rest level where the crests foam, metres (tuxalin `_FoamRanges.z`)
    pub foam_height: f32,
    /// strength of the moving light patterns on the shallow bottom, 0..1 (0 = none)
    pub caustics: f32,
    /// texture bodies: interior holes of the original polygons up to this area (m²) are closed, so
    /// they are water, not shore (0 = leave them) [design choice]
    pub fill_holes: f32,
    /// texture bodies: the open sea runs on this many metres past the body's outer edge, to the first land (0 = off;
    /// `extension`, #536) [design choice]
    pub extend: f32,
}

impl Params {
    /// The defaults of a style [design choice].
    pub fn new(style: Style) -> Self {
        match style {
            Style::Still => Params { style, deep: [0.04, 0.16, 0.22], shallow: [0.2, 0.45, 0.5], clarity: 0.6, wave_height: 0.02, wave_length: 1.5, speed: 0.15, direction: 30.0, chop: 0.0, foam: 0.0, reflect: 1.0, shore: [0.45, 0.6, 0.55], visibility: 3.0, extinction: 4.0, refraction: 0.5, bed_depth: 1.5, tiling: 3.0, normals: 0.3, shore_foam: 0.3, foam_height: 10.0, caustics: 0.6, fill_holes: 0.0, extend: 0.0 },
            Style::Ocean => Params { style, deep: [0.02, 0.1, 0.2], shallow: [0.12, 0.4, 0.5], clarity: 0.3, wave_height: 1.2, wave_length: 28.0, speed: 2.5, direction: 20.0, chop: 0.6, foam: 0.7, reflect: 1.0, shore: [0.4, 0.62, 0.6], visibility: 6.0, extinction: 8.0, refraction: 0.5, bed_depth: 3.0, tiling: 1.0, normals: 0.5, shore_foam: 0.8, foam_height: 0.35, caustics: 0.4, fill_holes: 0.0, extend: 0.0 },
        }
    }

    /// The `ROWS` vec4 the shader reads: (deep, clarity), (shallow, height), (length, speed,
    /// direction in radians, chop), (style, foam, reflect, shore foam), (shore, visibility),
    /// (extinction, refraction, tiling, normals), (foam height, caustics, 0, 0).
    pub fn packed(&self) -> [[f32; 4]; ROWS] {
        [
            [self.deep[0], self.deep[1], self.deep[2], self.clarity],
            [self.shallow[0], self.shallow[1], self.shallow[2], self.wave_height],
            [self.wave_length, self.speed, self.direction.to_radians(), self.chop],
            [(self.style == Style::Ocean) as u32 as f32, self.foam, self.reflect, self.shore_foam],
            [self.shore[0], self.shore[1], self.shore[2], self.visibility],
            [self.extinction, self.refraction, self.tiling, self.normals],
            [self.foam_height, self.caustics, 0.0, 0.0],
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// the world polygons with this texture (case-insensitive); `piece` (game coordinates): only
    /// the connected piece of them that contains (or lies nearest) that point
    Texture { name: String, piece: Option<[f32; 3]> },
    /// a flat polygon in XZ at height `level`
    Area { level: f32, points: Vec<[f32; 2]> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub source: Source,
    pub params: Params,
    /// the world texture of the bottom under an area (None: bottomless; texture bodies make
    /// theirs from the hidden polygons and ignore it)
    pub bed: Option<String>,
}

/// Parse the words after `Water`.
pub fn parse(toks: &[&str]) -> Result<Body, String> {
    let (area, mut i) = match toks.first() {
        Some(&"Texture") => (false, 0),
        Some(&"Area") => (true, 1),
        _ => return Err("Water needs Texture or Area".into()),
    };
    let mut tex = None;
    let (mut level, mut points) = (0.0, Vec::new());
    let mut kv: Vec<(&str, Vec<f32>)> = Vec::new();
    let mut style = Style::Still;
    let mut bed = None;
    let mut piece = None;
    while i < toks.len() {
        let key = toks[i];
        i += 1;
        if key == "Texture" || key == "Style" || key == "Bed" {
            let w = *toks.get(i).ok_or(format!("{key} needs a name"))?;
            i += 1;
            if key == "Texture" {
                tex = Some(w.to_string());
            } else if key == "Bed" {
                bed = Some(w.to_string());
            } else {
                style = match w.to_ascii_lowercase().as_str() {
                    "still" => Style::Still,
                    "ocean" => Style::Ocean,
                    _ => return Err(format!("unknown water style '{w}'")),
                };
            }
            continue;
        }
        let mut v = Vec::new();
        while let Some(x) = toks.get(i).and_then(|t| t.parse::<f32>().ok()) {
            v.push(x);
            i += 1;
        }
        kv.push((key, v));
    }
    let mut p = Params::new(style);
    for (key, v) in &kv {
        let need = |k: usize| if v.len() >= k { Ok(()) } else { Err(format!("{key} needs {k} values")) };
        match *key {
            "Level" => { need(1)?; level = v[0] }
            "Point" => { need(2)?; points.push([v[0], v[1]]) }
            "Piece" => { need(3)?; piece = Some([v[0], v[1], v[2]]) }
            "Deep" => { need(3)?; p.deep = [v[0], v[1], v[2]] }
            "Shallow" => { need(3)?; p.shallow = [v[0], v[1], v[2]] }
            "Clarity" => { need(1)?; p.clarity = v[0].clamp(0.0, 1.0) }
            "WaveHeight" => { need(1)?; p.wave_height = v[0].max(0.0) }
            "WaveLength" => { need(1)?; p.wave_length = v[0].max(0.05) }
            "Speed" => { need(1)?; p.speed = v[0] }
            "Direction" => { need(1)?; p.direction = v[0] }
            "Chop" => { need(1)?; p.chop = v[0].clamp(0.0, 1.0) }
            "Foam" => { need(1)?; p.foam = v[0].clamp(0.0, 1.0) }
            "Reflect" => { need(1)?; p.reflect = v[0].clamp(0.0, 1.0) }
            "Shore" => { need(3)?; p.shore = [v[0], v[1], v[2]] }
            "Visibility" => { need(1)?; p.visibility = v[0].max(0.1) }
            "Extinction" => { need(1)?; p.extinction = v[0].max(0.1) }
            "Refraction" => { need(1)?; p.refraction = v[0].clamp(0.0, 1.0) }
            "BedDepth" => { need(1)?; p.bed_depth = v[0].max(0.0) }
            "Tiling" => { need(1)?; p.tiling = v[0].max(0.01) }
            "Normals" => { need(1)?; p.normals = v[0].clamp(0.0, 1.0) }
            "ShoreFoam" => { need(1)?; p.shore_foam = v[0].max(0.0) }
            "FoamHeight" => { need(1)?; p.foam_height = v[0].max(0.0) }
            "Caustics" => { need(1)?; p.caustics = v[0].clamp(0.0, 1.0) }
            "FillHoles" => { need(1)?; p.fill_holes = v[0].max(0.0) }
            "Extend" => { need(1)?; p.extend = v[0].max(0.0) }
            _ => {}
        }
    }
    let source = if area {
        if points.len() < 3 {
            return Err("Water Area needs 3 Point".into());
        }
        Source::Area { level, points }
    } else {
        Source::Texture { name: tex.ok_or("Water Texture needs a name")?, piece }
    };
    Ok(Body { source, params: p, bed })
}

/// The line for `Water` (without the keyword), `parse`'s inverse. Only values that differ from
/// the style's defaults are written.
pub fn to_text(b: &Body) -> String {
    let mut l = String::from("Water");
    match &b.source {
        Source::Texture { name, piece } => {
            l.push_str(&format!(" Texture {name}"));
            if let Some(p) = piece {
                l.push_str(&format!(" Piece {} {} {}", p[0], p[1], p[2]));
            }
        }
        Source::Area { level, points } => {
            l.push_str(&format!(" Area Level {level}"));
            for p in points {
                l.push_str(&format!(" Point {} {}", p[0], p[1]));
            }
        }
    }
    if let Some(t) = &b.bed {
        l.push_str(&format!(" Bed {t}"));
    }
    let (p, d) = (&b.params, Params::new(b.params.style));
    l.push_str(if p.style == Style::Ocean { " Style ocean" } else { " Style still" });
    let c3 = |l: &mut String, k: &str, v: [f32; 3], d: [f32; 3]| if v != d { l.push_str(&format!(" {k} {} {} {}", v[0], v[1], v[2])) };
    c3(&mut l, "Deep", p.deep, d.deep);
    c3(&mut l, "Shallow", p.shallow, d.shallow);
    let c1 = |l: &mut String, k: &str, v: f32, d: f32| if v != d { l.push_str(&format!(" {k} {v}")) };
    c1(&mut l, "Clarity", p.clarity, d.clarity);
    c1(&mut l, "WaveHeight", p.wave_height, d.wave_height);
    c1(&mut l, "WaveLength", p.wave_length, d.wave_length);
    c1(&mut l, "Speed", p.speed, d.speed);
    c1(&mut l, "Direction", p.direction, d.direction);
    c1(&mut l, "Chop", p.chop, d.chop);
    c1(&mut l, "Foam", p.foam, d.foam);
    c1(&mut l, "Reflect", p.reflect, d.reflect);
    c3(&mut l, "Shore", p.shore, d.shore);
    c1(&mut l, "Visibility", p.visibility, d.visibility);
    c1(&mut l, "Extinction", p.extinction, d.extinction);
    c1(&mut l, "Refraction", p.refraction, d.refraction);
    c1(&mut l, "BedDepth", p.bed_depth, d.bed_depth);
    c1(&mut l, "Tiling", p.tiling, d.tiling);
    c1(&mut l, "Normals", p.normals, d.normals);
    c1(&mut l, "ShoreFoam", p.shore_foam, d.shore_foam);
    c1(&mut l, "FoamHeight", p.foam_height, d.foam_height);
    c1(&mut l, "Caustics", p.caustics, d.caustics);
    c1(&mut l, "FillHoles", p.fill_holes, d.fill_holes);
    c1(&mut l, "Extend", p.extend, d.extend);
    l
}

/// What `build` makes of a fill's water bodies.
#[derive(Default)]
pub struct Mesh {
    pub verts: Vec<Vertex>,
    /// per body: `Params::packed`
    pub params: Vec<[[f32; 4]; ROWS]>,
    /// per world triangle (`Scene::tris` / 3): true = tagged as water, left out of the Remaster
    /// world draw (empty: none)
    pub hide: Vec<bool>,
    /// the bed under texture bodies (the hidden triangles) and under areas with a `Bed` texture,
    /// subdivided and lowered away from the shore (`bed_drop`); drawn with the Remaster world in
    /// their place
    pub bed: Vec<Vertex>,
    /// REMASTER unshade (#691 phase B): per `bed` vertex the lift bytes of the world corners it is made from
    /// (`Scene::world_lift`, interpolated with the colour as the bed is subdivided; `NO_LIFT` on a bed made from nothing)
    pub bed_lift: Vec<[u8; 4]>,
}

/// `color[0]` = distance to the body's shoreline over `calm_distance` (0 at the shore, 1 = full
/// swell; `vs_water` scales the swells by it), the rest 1.
fn vertex(p: [f32; 3], body: usize, shore: f32) -> Vertex {
    Vertex { pos: p, uv: [p[0], -p[2]], color: [shore, 1.0, 1.0, 1.0], layer: -1.0, normal: [0.0, 1.0, 0.0], env: WATER_ENV + body as f32 }
}

/// How far from the shore the ocean swells reach full height [design choice, APPROX]: twice the
/// wave length, so a pool or a narrow channel stays nearly flat and no crest rises over a rim
/// or pulls away from a wall (the hidden texture left nothing under the surface there).
pub fn calm_distance(p: &Params) -> f32 {
    (2.0 * p.wave_length).max(4.0)
}

/// The bed's fall away from the shore (metres down per metre in) [design choice]
const BED_SLOPE: f32 = 0.25;

/// How far below the surface the bed lies at `shore` metres from the shoreline: a 1:4 bank down
/// to `BedDepth`. The original water texture was the floor of its basin (nothing lies under it),
/// so without a bed the water would be bottomless and the shore colours would never show.
fn bed_drop(p: &Params, shore: f32) -> f32 {
    (shore * BED_SLOPE).min(p.bed_depth)
}

/// The shoreline of a triangle soup: the edges only one triangle uses (endpoints matched on a
/// 1 cm grid, so the world's shared vertices pair up).
pub(crate) fn shoreline(tris: &[[[f32; 3]; 3]]) -> Vec<[[f32; 3]; 2]> {
    use std::collections::BTreeMap;
    let key = grid_key;
    // edge key (sorted endpoint keys) -> the edge and how many triangles use it; a BTreeMap, so the edges come out in
    // the same order every run (`hole_patches` walks them, #536)
    type Key = ([i64; 3], [i64; 3]);
    let mut edges: BTreeMap<Key, ([[f32; 3]; 2], u32)> = BTreeMap::new();
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (ka, kb) = (key(a), key(b));
            let e = edges.entry(if ka < kb { (ka, kb) } else { (kb, ka) }).or_insert(([a, b], 0));
            e.1 += 1;
        }
    }
    edges.into_values().filter(|e| e.1 == 1).map(|e| e.0).collect()
}

/// Distance from `p` to the nearest shoreline segment, capped at `cap` (beyond it the swells are
/// at full height anyway). The segments are bucketed in an XZ grid of `cap`-sized cells.
pub(crate) struct ShoreGrid {
    /// the distance cap (what `distance` returns at most)
    cap: f32,
    /// the bucket size: the cap, at least `MIN_CELL`
    cell: f32,
    cells: std::collections::HashMap<(i32, i32), Vec<usize>>,
    segs: Vec<[[f32; 3]; 2]>,
}

/// The smallest bucket of a `ShoreGrid`, in metres: a tiny cap (grass `EdgeFade 0.01`) would otherwise bucket a long edge
/// into millions of cells and hang the editor. Buckets at least as wide as the cap give the same distances.
const MIN_CELL: f32 = 0.5;

impl ShoreGrid {
    pub(crate) fn new(segs: Vec<[[f32; 3]; 2]>, cap: f32) -> Self {
        let cell = cap.max(MIN_CELL);
        let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
        let c = |v: f32| (v / cell).floor() as i32;
        for (i, s) in segs.iter().enumerate() {
            for x in c(s[0][0].min(s[1][0]))..=c(s[0][0].max(s[1][0])) {
                for z in c(s[0][2].min(s[1][2]))..=c(s[0][2].max(s[1][2])) {
                    cells.entry((x, z)).or_default().push(i);
                }
            }
        }
        ShoreGrid { cap, cell, cells, segs }
    }

    pub(crate) fn distance(&self, p: [f32; 3]) -> f32 {
        let (cx, cz) = ((p[0] / self.cell).floor() as i32, (p[2] / self.cell).floor() as i32);
        let mut best = self.cap;
        for x in cx - 1..=cx + 1 {
            for z in cz - 1..=cz + 1 {
                for &i in self.cells.get(&(x, z)).map(Vec::as_slice).unwrap_or(&[]) {
                    best = best.min(segment_distance(p, self.segs[i]));
                }
            }
        }
        best
    }
}

fn segment_distance(p: [f32; 3], s: [[f32; 3]; 2]) -> f32 {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (d, w) = (sub(s[1], s[0]), sub(p, s[0]));
    let t = (dot(w, d) / dot(d, d).max(1e-12)).clamp(0.0, 1.0);
    let q = sub(w, [d[0] * t, d[1] * t, d[2] * t]);
    dot(q, q).sqrt()
}

/// Split the edges until none is longer than `max` at its midpoint (a triangle in view space).
fn subdivide(t: [[f32; 3]; 3], max: &dyn Fn([f32; 3]) -> f32, out: &mut dyn FnMut([[f32; 3]; 3])) {
    subdivide_by(t, max, out, 0, &|p| *p, &|a, b| mid(*a, *b));
}


/// A bed triangle with its corners' lift bytes (as floats 0..255, `Mesh::bed_lift`).
type LitTri = ([Vertex; 3], [[f32; 4]; 3]);

/// A bed triangle without lift (made from nothing).
fn unlit(t: [Vertex; 3]) -> LitTri {
    (t, [[0.0; 4]; 3])
}

/// `subdivide` for world vertices: every attribute is interpolated (the bed keeps the texture and baked colours of the
/// triangles it is made from; #691 phase B their lift bytes too).
fn subdivide_lit((t, lift): LitTri, max: &dyn Fn([f32; 3]) -> f32, out: &mut dyn FnMut(LitTri)) {
    let half = |a: &(Vertex, [f32; 4]), b: &(Vertex, [f32; 4])| {
        let v = Vertex {
            pos: mid(a.0.pos, b.0.pos),
            uv: [(a.0.uv[0] + b.0.uv[0]) / 2.0, (a.0.uv[1] + b.0.uv[1]) / 2.0],
            color: std::array::from_fn(|i| (a.0.color[i] + b.0.color[i]) / 2.0),
            normal: mid(a.0.normal, b.0.normal),
            ..a.0
        };
        (v, std::array::from_fn(|i| (a.1[i] + b.1[i]) / 2.0))
    };
    let both: [(Vertex, [f32; 4]); 3] = std::array::from_fn(|k| (t[k], lift[k]));
    subdivide_by(both, max, &mut |t: [(Vertex, [f32; 4]); 3]| out((t.map(|x| x.0), t.map(|x| x.1))), 0, &|v| v.0.pos, &half);
}

/// The longest ocean edge at a point (#523) [design choice, APPROX]: `OCEAN_EDGE` up to `NEAR` metres outside the
/// world's XZ bounds, then one more `OCEAN_EDGE` per `GROWTH` metres, all times `scale` (the shared budget). The
/// camera stays near the track, so a point that far out is seen at least that far away, and `fs_water` works the
/// swell out again per pixel: only the swells' outline gets coarser.
#[derive(Clone)]
struct EdgeLimit {
    /// world XZ bounds (scene space), min and max; None: no world, every point is near
    bounds: Option<([f32; 2], [f32; 2])>,
    scale: f32,
    /// the distance to the nearest land, where it is known (`NearGrid`, only with `Extend`): measured from it instead
    /// of the bounds
    near: Option<std::sync::Arc<NearGrid>>,
}

impl EdgeLimit {
    fn new(s: &Scene) -> Self {
        let bounds = s.tris.iter().fold(None, |b: Option<([f32; 2], [f32; 2])>, v| {
            let p = [v.pos[0], v.pos[2]];
            Some(b.map_or((p, p), |(lo, hi)| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])))
        });
        EdgeLimit { bounds, scale: 1.0, near: None }
    }

    fn at(&self, p: [f32; 3]) -> f32 {
        let d = self.near.as_ref().and_then(|g| g.at(p)).unwrap_or_else(|| self.bounds.map_or(0.0, |(lo, hi)| {
            let (dx, dz) = ((lo[0] - p[0]).max(p[0] - hi[0]).max(0.0), (lo[1] - p[2]).max(p[2] - hi[1]).max(0.0));
            (dx * dx + dz * dz).sqrt()
        }));
        OCEAN_EDGE * self.scale * (1.0 + (d - NEAR).max(0.0) / GROWTH)
    }

    /// This limit with `scale` raised until the bodies (their triangles, and whether they are subdivided) make at most
    /// `WATER_TRIS` triangles together.
    fn budgeted(mut self, bodies: &[(&[[[f32; 3]; 3]], bool)]) -> Self {
        for _ in 0..6 {
            let mut n = 0usize;
            for &(tris, sub) in bodies {
                if !sub {
                    n += tris.len();
                    continue;
                }
                for &t in tris {
                    subdivide(t, &|p| self.at(p), &mut |_| n += 1);
                }
            }
            if n <= WATER_TRIS {
                break;
            }
            self.scale *= (n as f32 / WATER_TRIS as f32).sqrt() * 1.05;
        }
        self
    }
}

/// `NearGrid` cell (metres) [design choice]
const NEAR_CELL: f32 = 16.0;

/// How far (metres, XZ) each cell of a grid lies from the nearest world triangle (a chamfer distance transform of the
/// cells their bounds touch) [design choice, APPROX]. With `Extend` the ocean's swell outline is graded by this instead of
/// by the world's bounding box: Atlantika's extended sea lies inside the bounds of its long track, hundreds of metres from
/// any land, and at 4 m everywhere it cost ~1.5 ms a frame (#536).
struct NearGrid {
    origin: [f32; 2],
    w: usize,
    h: usize,
    dist: Vec<f32>,
}

impl NearGrid {
    /// The grid over `land` (scene space) and `margin` metres around it.
    fn new(land: &[[[f32; 3]; 3]], margin: f32) -> Option<Self> {
        let (lo, hi) = land.iter().flatten().fold(None, |b: Option<([f32; 2], [f32; 2])>, p| {
            Some(b.map_or(([p[0], p[2]], [p[0], p[2]]), |(lo, hi)| ([lo[0].min(p[0]), lo[1].min(p[2])], [hi[0].max(p[0]), hi[1].max(p[2])])))
        })?;
        let origin = [lo[0] - margin, lo[1] - margin];
        let (w, h) = (((hi[0] - lo[0] + 2.0 * margin) / NEAR_CELL) as usize + 1, ((hi[1] - lo[1] + 2.0 * margin) / NEAR_CELL) as usize + 1);
        let mut dist = vec![f32::MAX; w * h];
        let at = |x: f32, z: f32| ((((x - origin[0]) / NEAR_CELL) as usize).min(w - 1), (((z - origin[1]) / NEAR_CELL) as usize).min(h - 1));
        for t in land {
            let (a, b) = (at(t.iter().map(|p| p[0]).fold(f32::MAX, f32::min), t.iter().map(|p| p[2]).fold(f32::MAX, f32::min)), at(t.iter().map(|p| p[0]).fold(f32::MIN, f32::max), t.iter().map(|p| p[2]).fold(f32::MIN, f32::max)));
            for z in a.1..=b.1 {
                dist[z * w + a.0..=z * w + b.0].fill(0.0);
            }
        }
        // two chamfer passes: orthogonal steps cost a cell, diagonal ones a cell times sqrt 2
        let (o, dg) = (NEAR_CELL, NEAR_CELL * std::f32::consts::SQRT_2);
        for z in 0..h {
            for x in 0..w {
                let mut d = dist[z * w + x];
                if x > 0 { d = d.min(dist[z * w + x - 1] + o) }
                if z > 0 {
                    d = d.min(dist[(z - 1) * w + x] + o);
                    if x > 0 { d = d.min(dist[(z - 1) * w + x - 1] + dg) }
                    if x + 1 < w { d = d.min(dist[(z - 1) * w + x + 1] + dg) }
                }
                dist[z * w + x] = d;
            }
        }
        for z in (0..h).rev() {
            for x in (0..w).rev() {
                let mut d = dist[z * w + x];
                if x + 1 < w { d = d.min(dist[z * w + x + 1] + o) }
                if z + 1 < h {
                    d = d.min(dist[(z + 1) * w + x] + o);
                    if x + 1 < w { d = d.min(dist[(z + 1) * w + x + 1] + dg) }
                    if x > 0 { d = d.min(dist[(z + 1) * w + x - 1] + dg) }
                }
                dist[z * w + x] = d;
            }
        }
        Some(NearGrid { origin, w, h, dist })
    }

    /// The distance at `p` (scene space); None outside the grid.
    fn at(&self, p: [f32; 3]) -> Option<f32> {
        let (x, z) = ((p[0] - self.origin[0]) / NEAR_CELL, (p[2] - self.origin[1]) / NEAR_CELL);
        (x >= 0.0 && z >= 0.0 && (x as usize) < self.w && (z as usize) < self.h).then(|| self.dist[z as usize * self.w + x as usize])
    }
}

fn mid(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0]
}

/// Split every edge longer than `max` at its midpoint, whichever the triangle: an edge is split (or not)
/// by its own length and midpoint (`mid` is symmetric), so two triangles sharing it put the same vertices
/// on it and the swell displacement cannot open a crack between them (splitting only a triangle's
/// longest edge left T-junctions on the diagonals of an area). Depth only guards degenerate input.
fn subdivide_by<T: Copy>(t: [T; 3], max: &dyn Fn([f32; 3]) -> f32, out: &mut dyn FnMut([T; 3]), depth: u32, pos: &dyn Fn(&T) -> [f32; 3], half: &dyn Fn(&T, &T) -> T) {
    let long_edge = |a: &T, b: &T| {
        let (a, b) = (pos(a), pos(b));
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() > max(mid(a, b))
    };
    let long: [bool; 3] = std::array::from_fn(|i| long_edge(&t[i], &t[(i + 1) % 3]));
    let n = long.iter().filter(|&&l| l).count();
    if n == 0 || depth >= 14 {
        out(t);
        return;
    }
    // midpoints of the long edges; edge i runs t[i] -> t[i + 1]
    let m: [Option<T>; 3] = std::array::from_fn(|i| long[i].then(|| half(&t[i], &t[(i + 1) % 3])));
    let mut parts: Vec<[T; 3]> = Vec::new();
    match n {
        3 => {
            let (m0, m1, m2) = (m[0].unwrap_or(t[0]), m[1].unwrap_or(t[1]), m[2].unwrap_or(t[2]));
            parts.extend([[t[0], m0, m2], [m0, t[1], m1], [m2, m1, t[2]], [m0, m1, m2]]);
        }
        2 => {
            // v is the corner between the two long edges, `ma` on the edge into it and `mb` on the one out
            let v = (0..3).find(|&i| long[(i + 2) % 3] && long[i]).unwrap_or(0);
            let (ma, mb) = (m[(v + 2) % 3].unwrap_or(t[v]), m[v].unwrap_or(t[v]));
            let (p, q) = (t[(v + 1) % 3], t[(v + 2) % 3]);
            // ma lies between q and v, mb between v and p
            parts.extend([[ma, t[v], mb], [mb, p, q], [mb, q, ma]]);
        }
        _ => {
            let i = long.iter().position(|&l| l).unwrap_or(0);
            let mi = m[i].unwrap_or(t[i]);
            parts.extend([[t[i], mi, t[(i + 2) % 3]], [mi, t[(i + 1) % 3], t[(i + 2) % 3]]]);
        }
    }
    for part in parts {
        subdivide_by(part, max, out, depth + 1, pos, half);
    }
}

/// The reserved texture name of the world's untextured polygons (`Scene::world_tri_texture` = `u32::MAX`),
/// for `Water Texture WATT+untextured` (#456).
const UNTEXTURED: &str = "untextured";

/// The world texture indices (`Scene::world_tri_texture`) named `name` in `names`, case-insensitive, with or
/// without `.iff`. `untextured` is the polygons without a texture.
fn texture_ids(names: &[String], name: &str) -> Vec<u32> {
    let want = name.to_ascii_lowercase();
    let want = want.strip_suffix(".iff").unwrap_or(&want).to_string();
    if want == UNTEXTURED {
        return vec![u32::MAX];
    }
    let ids: Vec<u32> = names.iter().enumerate()
        .filter(|(_, n)| { let n = n.to_ascii_lowercase(); n.strip_suffix(".iff").unwrap_or(&n) == want })
        .map(|(i, _)| i as u32).collect();
    if ids.is_empty() {
        log::warn!(target: "render", "water: no world texture '{name}'");
    }
    ids
}

/// The world triangles (indices into `Scene::world_tri_texture`) of texture `name`. `WATT+Sandv2`:
/// the first texture is the water; the others join only where they lie flat at one of its levels
/// (the original's dark shallows, Olympos `Sandv2` at y −32.2). `untextured` is a texture too: Olympos's far sea
/// is 429 flat untextured quads at y −32.2 west of `WATT` (#456).
fn texture_tris(s: &Scene, name: &str) -> Vec<usize> {
    let ids = |name: &str| texture_ids(&s.world_textures, name);
    let mut names = name.split('+').filter(|n| !n.is_empty());
    let main = names.next().map(ids).unwrap_or_default();
    let extra: Vec<u32> = names.flat_map(ids).collect();
    let tri_at = |ti: usize| (s.tris.len() >= ti * 3 + 3).then(|| &s.tris[ti * 3..ti * 3 + 3]);
    let mut levels: Vec<f32> = Vec::new();
    for (ti, &t) in s.world_tri_texture.iter().enumerate() {
        if let Some(v) = tri_at(ti).filter(|_| main.contains(&t)) {
            let y = v[0].pos[1];
            if v.iter().all(|q| (q.pos[1] - y).abs() < LEVEL_TOLERANCE) && !levels.iter().any(|l| (l - y).abs() < LEVEL_TOLERANCE) {
                levels.push(y);
            }
        }
    }
    let mut out = Vec::new();
    for (ti, &t) in s.world_tri_texture.iter().enumerate() {
        let Some(v) = tri_at(ti) else { continue };
        if main.contains(&t) || (extra.contains(&t) && levels.iter().any(|l| v.iter().all(|q| (q.pos[1] - l).abs() < LEVEL_TOLERANCE))) {
            out.push(ti);
        }
    }
    out
}

/// The world triangles (indices into `Scene::world_tri_texture`) a texture scope names, shared by water bodies and glass
/// styles (`procgen::glass`): every triangle of texture `name` (`texture_tris`, `+` joins as there), or with `piece`
/// (game coordinates) only the connected piece of them at that point (`pick`, `pieces`). `what` names the caller in the
/// warning when the point finds nothing.
pub(crate) fn texture_scope(s: &Scene, name: &str, piece: Option<[f32; 3]>, what: &str) -> Vec<usize> {
    let all = texture_tris(s, name);
    let Some(p) = piece else { return all };
    let pos: Vec<[[f32; 3]; 3]> = all.iter().map(|&ti| std::array::from_fn(|k| s.tris[ti * 3 + k].pos)).collect();
    // game coordinates -> scene (z negated)
    match pick(&pos, [p[0], p[1], -p[2]]) {
        Some(hit) => {
            let id = pieces(&pos);
            all.iter().enumerate().filter(|(i, _)| id[*i] == id[hit]).map(|(_, &ti)| ti).collect()
        }
        None => {
            log::warn!(target: "render", "{what}: no '{name}' triangle for piece {} {} {}", p[0], p[1], p[2]);
            Vec::new()
        }
    }
}

/// A closed loop of a shoreline: its vertices in walk order, their XZ points and the area it encloses (XZ, signed:
/// positive = counter-clockwise in (x, z)).
pub(crate) struct ShoreLoop {
    pub(crate) ring: Vec<[f32; 3]>,
    pub(crate) pts: Vec<[f32; 2]>,
    pub(crate) area: f32,
}

/// The simple closed loops of a triangle soup's shoreline (1 cm grid, every vertex on exactly two shore edges). A loop
/// that touches another one at a vertex is left out. Deterministic (#536): sorted maps, so every loop starts at its
/// smallest vertex and is walked the same way on every run.
pub(crate) fn shore_loops(tris: &[[[f32; 3]; 3]]) -> Vec<ShoreLoop> {
    use std::collections::BTreeMap;
    // vertex key -> its shore neighbours and its position
    type Nodes = BTreeMap<[i64; 3], (Vec<[i64; 3]>, [f32; 3])>;
    let mut at = Nodes::new();
    for [a, b] in shoreline(tris) {
        let (ka, kb) = (grid_key(a), grid_key(b));
        at.entry(ka).or_insert((Vec::new(), a)).0.push(kb);
        at.entry(kb).or_insert((Vec::new(), b)).0.push(ka);
    }
    let mut seen: std::collections::HashSet<[i64; 3]> = Default::default();
    let mut loops = Vec::new();
    for &start in at.keys() {
        if seen.contains(&start) {
            continue;
        }
        // walk the loop; `simple` = all its vertices have exactly two neighbours
        let (mut ring, mut simple, mut prev, mut cur) = (Vec::new(), true, [i64::MIN; 3], start);
        loop {
            seen.insert(cur);
            let (nb, pos) = &at[&cur];
            ring.push(*pos);
            simple &= nb.len() == 2;
            let Some(&next) = nb.iter().find(|&&k| k != prev).filter(|_| nb.len() == 2) else { simple = false; break };
            prev = cur;
            cur = next;
            if cur == start || seen.contains(&cur) {
                simple &= cur == start;
                break;
            }
        }
        if simple && ring.len() >= 3 {
            let pts: Vec<[f32; 2]> = ring.iter().map(|p| [p[0], p[2]]).collect();
            let area = (0..pts.len()).map(|i| { let (a, b) = (pts[i], pts[(i + 1) % pts.len()]); a[0] * b[1] - b[0] * a[1] }).sum::<f32>() / 2.0;
            loops.push(ShoreLoop { ring, pts, area });
        }
    }
    loops
}

/// Whether `p` lies inside the polygon `poly` (XZ, even-odd).
fn inside_xz(p: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let n = poly.len();
    (0..n).filter(|&i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
    }).count() % 2 == 1
}

/// Triangles closing the interior holes of a triangle soup: the simple loops of its shoreline (`shore_loops`) that lie
/// inside a larger loop and enclose at most `max_area` m² in XZ. The loop heights are kept, so a hole in flat water is
/// closed flat. Deterministic (#536): the same holes close with the same triangles on every run.
pub(crate) fn hole_patches(tris: &[[[f32; 3]; 3]], max_area: f32) -> Vec<[[f32; 3]; 3]> {
    let loops = shore_loops(tris);
    let mut out = Vec::new();
    // a hole lies inside a larger loop (the outer edge, which is never closed)
    for l in &loops {
        let area = l.area.abs();
        if area <= max_area && loops.iter().any(|o| o.area.abs() > area && inside_xz(l.pts[0], &o.pts)) {
            out.extend(super::fill::triangulate(&l.pts).into_iter().map(|t| [l.ring[t[0]], l.ring[t[1]], l.ring[t[2]]]));
        }
    }
    out
}

/// `extension`: the outward directions are averaged over this much shoreline (metres either side) so a stepped edge
/// sends its rays out fanned, not crossing (Atlantika's SE end) [design choice]
const EXTEND_SMOOTH: f32 = 40.0;
/// `extension`: a vertex whose ray meets land closer than this (metres) keeps its shore [design choice]
const EXTEND_MIN: f32 = 15.0;
/// `extension`: world triangles this far (metres) or less above the water do not stop it (a flat slab at the sea's
/// level, Atlantika's dark block at its NW corner) [design choice]
const LAND_CLEAR: f32 = 0.3;
/// `extension`: neighbouring rays whose reach differs by more than this (metres) get a fan of rays between them that
/// follows the coast [design choice]
const FAN_GAP: f32 = 30.0;
/// `extension`: angle between the rays of such a fan (degrees) [design choice]
const FAN_STEP: f32 = 5.0;
/// `extension`: XZ grid cell (metres) of the land triangles
const LAND_CELL: f32 = 16.0;

/// The open sea past a texture body's outer edge (`Extend`, #536) [design choice, APPROX]: from every vertex of each
/// outer shoreline loop (a simple loop inside no larger one), a ray runs outward (the edge normals averaged over
/// `EXTEND_SMOOTH`) until it meets land, capped at `reach` metres. Land = a world triangle of `land` (the world without
/// this body) that rises over `LAND_CLEAR` above the vertex and does not stand over the body's own water (Atlantika's
/// floating barrier `_korkbr`); its XZ outline counts, so walls stop the ray too. A ray that meets the body's own shore
/// first (a bay between piers) or land within `EXTEND_MIN` makes none. Neighbouring vertices with rays give a quad that
/// shares their edge, so the old edge is no longer a shore; a quad whose rays cross is left out.
/// Returns the triangles and the keys (`grid_key`) of the rim points whose ray ran the full `reach`: open sea, not shore.
pub(crate) fn extension(tris: &[[[f32; 3]; 3]], land: &[[[f32; 3]; 3]], reach: f32) -> (Vec<[[f32; 3]; 3]>, std::collections::BTreeSet<[i64; 3]>) {
    let mut out = Vec::new();
    let mut open = std::collections::BTreeSet::new();
    if reach <= 0.0 {
        return (out, open);
    }
    let loops = shore_loops(tris);
    let outer: Vec<&ShoreLoop> = loops.iter().filter(|l| !loops.iter().any(|o| o.area.abs() > l.area.abs() && inside_xz(l.pts[0], &o.pts))).collect();
    let shore = shoreline(tris);
    // land triangles in an XZ grid, padded by a march step so a step between two cells still finds them
    let step = LAND_CELL / 4.0;
    let cell = |v: f32| (v / LAND_CELL).floor() as i32;
    let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
    let over_own = |t: &[[f32; 3]; 3]| {
        let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
        outer.iter().any(|l| inside_xz(c, &l.pts))
    };
    // XZ outline, heights, top
    let mut kept: Vec<([[f32; 2]; 3], [f32; 3], f32)> = Vec::new();
    for t in land.iter().filter(|t| !over_own(t)) {
        let top = t.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let i = kept.len();
        kept.push(([[t[0][0], t[0][2]], [t[1][0], t[1][2]], [t[2][0], t[2][2]]], [t[0][1], t[1][1], t[2][1]], top));
        let (lo, hi) = (t.iter().fold([f32::MAX; 2], |m, p| [m[0].min(p[0]), m[1].min(p[2])]), t.iter().fold([f32::MIN; 2], |m, p| [m[0].max(p[0]), m[1].max(p[2])]));
        for x in cell(lo[0] - step)..=cell(hi[0] + step) {
            for z in cell(lo[1] - step)..=cell(hi[1] + step) {
                grid.entry((x, z)).or_default().push(i);
            }
        }
    }
    let mut shore_grid: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
    for (i, s) in shore.iter().enumerate() {
        for x in cell(s[0][0].min(s[1][0]) - step)..=cell(s[0][0].max(s[1][0]) + step) {
            for z in cell(s[0][2].min(s[1][2]) - step)..=cell(s[0][2].max(s[1][2]) + step) {
                shore_grid.entry((x, z)).or_default().push(i);
            }
        }
    }
    // where along p + t·d (t in 0..1) the segment crosses a -> b (and where along a -> b), if it does
    let cross = |p: [f32; 2], d: [f32; 2], a: [f32; 2], b: [f32; 2]| -> Option<(f32, f32)> {
        let e = [b[0] - a[0], b[1] - a[1]];
        let den = d[0] * e[1] - d[1] * e[0];
        if den.abs() < 1e-9 {
            return None;
        }
        let w = [a[0] - p[0], a[1] - p[1]];
        let (t, u) = ((w[0] * e[1] - w[1] * e[0]) / den, (w[0] * d[1] - w[1] * d[0]) / den);
        ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some((t, u))
    };
    // the height of the triangle at `p` when its XZ outline contains it
    let in_tri = |p: [f32; 2], t: &[[f32; 2]; 3], y: &[f32; 3]| -> Option<f32> {
        let d = (t[1][1] - t[2][1]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][1] - t[2][1]);
        if d.abs() < 1e-9 {
            return None;
        }
        let a = ((t[1][1] - t[2][1]) * (p[0] - t[2][0]) + (t[2][0] - t[1][0]) * (p[1] - t[2][1])) / d;
        let b = ((t[2][1] - t[0][1]) * (p[0] - t[2][0]) + (t[0][0] - t[2][0]) * (p[1] - t[2][1])) / d;
        let c = 1.0 - a - b;
        (a >= -1e-4 && b >= -1e-4 && c >= -1e-4).then_some(a * y[0] + b * y[1] + c * y[2])
    };
    // how far the ray from `v` (key `k`) along `n` runs; None: it meets the body's own shore first
    let ray = |v: [f32; 3], k: [i64; 3], n: [f32; 2]| -> Option<f32> {
        let o = [v[0], v[2]];
        let mut t0 = 0.0f32;
        while t0 < reach {
            let t1 = (t0 + step).min(reach);
            let (p, d) = ([o[0] + n[0] * t0, o[1] + n[1] * t0], [n[0] * (t1 - t0), n[1] * (t1 - t0)]);
            let cells = [(cell(p[0]), cell(p[1])), (cell(p[0] + d[0]), cell(p[1] + d[1]))];
            let mut hit: Option<(f32, bool)> = None;
            let mut take = |t: f32, own: bool| if hit.is_none_or(|h| t < h.0) { hit = Some((t, own)) };
            for c in cells {
                for &i in grid.get(&c).map(Vec::as_slice).unwrap_or(&[]) {
                    // land counts where it stands above the water: a rock sloping in under the shore does not stop it
                    let (tri, y, top) = &kept[i];
                    let clear = v[1] + LAND_CLEAR;
                    if *top <= clear {
                        continue;
                    }
                    if t0 == 0.0 && in_tri(p, tri, y).is_some_and(|h| h > clear) {
                        take(0.0, false);
                    }
                    for e in 0..3 {
                        let f = (e + 1) % 3;
                        if let Some((t, _)) = cross(p, d, tri[e], tri[f]).filter(|&(_, u)| y[e] + u * (y[f] - y[e]) > clear) {
                            take(t, false);
                        }
                    }
                }
                for &i in shore_grid.get(&c).map(Vec::as_slice).unwrap_or(&[]) {
                    let s = shore[i];
                    if grid_key(s[0]) == k || grid_key(s[1]) == k {
                        continue;
                    }
                    if let Some((t, _)) = cross(p, d, [s[0][0], s[0][2]], [s[1][0], s[1][2]]) {
                        take(t, true);
                    }
                }
            }
            if let Some((t, own)) = hit {
                return (!own).then_some(t0 + t * (t1 - t0));
            }
            t0 = t1;
        }
        Some(reach)
    };
    for l in outer {
        let n = l.ring.len();
        let sign = if l.area > 0.0 { 1.0 } else { -1.0 };
        // per edge (i -> i + 1): its outward normal (the interior lies left of a counter-clockwise loop), length, and
        // where its middle lies along the loop
        let mut edges: Vec<([f32; 2], f32, f32)> = Vec::with_capacity(n);
        let mut arc = 0.0f32;
        for i in 0..n {
            let (a, b) = (l.pts[i], l.pts[(i + 1) % n]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dz).max(1e-6);
            edges.push(([sign * dz / len, -sign * dx / len], len, arc + len / 2.0));
            arc += len;
        }
        let total = arc;
        // vertex i sits at the start of edge i
        let at: Vec<f32> = edges.iter().map(|e| e.2 - e.1 / 2.0).collect();
        let mut dirs: Vec<Option<[f32; 2]>> = (0..n).map(|i| {
            let mut s = [0.0f32; 2];
            for (j, e) in edges.iter().enumerate() {
                let gap = (e.2 - at[i]).abs();
                let gap = gap.min(total - gap);
                // the vertex's own two edges always count, the rest within the window
                if gap <= EXTEND_SMOOTH || j == i || j == (i + n - 1) % n {
                    s = [s[0] + e.0[0] * e.1, s[1] + e.0[1] * e.1];
                }
            }
            let len = s[0].hypot(s[1]);
            (len >= 1e-6).then(|| [s[0] / len, s[1] / len])
        }).collect();
        let cast = |i: usize, d: Option<[f32; 2]>| d.and_then(|d| ray(l.ring[i], grid_key(l.ring[i]), d)).filter(|&r| r >= EXTEND_MIN);
        let mut reach_of: Vec<Option<f32>> = (0..n).map(|i| cast(i, dirs[i])).collect();
        // neighbouring rays that cross (a stepped or concave stretch) take their mean direction and are cast again, until
        // none cross: parallel rays never do, so this settles
        let end = |i: usize, d: [f32; 2], r: f32| [l.pts[i][0] + d[0] * r, l.pts[i][1] + d[1] * r];
        for _ in 0..64 {
            let mut changed = false;
            for i in 0..n {
                let j = (i + 1) % n;
                let (Some(di), Some(dj), Some(ri), Some(rj)) = (dirs[i], dirs[j], reach_of[i], reach_of[j]) else { continue };
                let (pi, pj) = (l.pts[i], l.pts[j]);
                let (ei, ej) = (end(i, di, ri), end(j, dj, rj));
                let hit = cross(pi, [ei[0] - pi[0], ei[1] - pi[1]], pj, ej).is_some_and(|(t, u)| t > 1e-4 && u > 1e-4);
                if hit {
                    let m = [di[0] + dj[0], di[1] + dj[1]];
                    let len = m[0].hypot(m[1]).max(1e-6);
                    let m = Some([m[0] / len, m[1] / len]);
                    (dirs[i], dirs[j]) = (m, m);
                    (reach_of[i], reach_of[j]) = (cast(i, m), cast(j, m));
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let rims: Vec<Option<([f32; 3], bool)>> = (0..n).map(|i| {
            let (d, r, v) = (dirs[i]?, reach_of[i]?, l.ring[i]);
            Some(([v[0] + d[0] * r, v[1], v[2] + d[1] * r], r >= reach))
        }).collect();
        let signed = |t: &[[f32; 3]; 3]| (t[1][0] - t[0][0]) * (t[2][2] - t[0][2]) - (t[1][2] - t[0][2]) * (t[2][0] - t[0][0]);
        // a fan of rays from vertex `a` (the longer ray), turning from its own direction toward vertex `b` until a ray
        // meets land nearer than `b`'s rim: the rim then follows the coast instead of cutting a straight chord across
        // the void from a far rim to a near one (Atlantika's NW cove). The rims of the fan, in order.
        let fan = |a: usize, b: usize| -> Vec<([f32; 3], bool)> {
            let (Some(d), Some(rb)) = (dirs[a], reach_of[b]) else { return Vec::new() };
            let (pa, pb) = (l.pts[a], l.pts[b]);
            let e = [pb[0] - pa[0], pb[1] - pa[1]];
            // signed angle from the ray's direction to the edge toward `b`
            let total = (d[0] * e[1] - d[1] * e[0]).atan2(d[0] * e[0] + d[1] * e[1]);
            let (steps, ray_b) = ((total.abs() / FAN_STEP.to_radians()).ceil() as usize, (pb, end(b, dirs[b].unwrap_or(d), rb)));
            let mut out = Vec::new();
            for k in 1..steps {
                let ang = total * k as f32 / steps as f32;
                let (c, s) = (ang.cos(), ang.sin());
                let f = [d[0] * c - d[1] * s, d[0] * s + d[1] * c];
                let Some(r) = cast(a, Some(f)).filter(|&r| r > rb) else { break };
                let tip = end(a, f, r);
                // never past the neighbour's own ray
                if cross(pa, [tip[0] - pa[0], tip[1] - pa[1]], ray_b.0, ray_b.1).is_some_and(|(t, u)| t > 1e-4 && u > 1e-4) {
                    break;
                }
                let v = l.ring[a];
                out.push(([tip[0], v[1], tip[1]], r >= reach));
            }
            out
        };
        for i in 0..n {
            let j = (i + 1) % n;
            let (Some((ri, oi)), Some((rj, oj))) = (rims[i], rims[j]) else { continue };
            let (vi, vj) = (l.ring[i], l.ring[j]);
            let (gi, gj) = (reach_of[i].unwrap_or(0.0), reach_of[j].unwrap_or(0.0));
            // the outline of this piece: the old edge, then the rims; a fan replaces the chord between rims far apart
            let tris: Vec<[[f32; 3]; 3]> = if gi - gj > FAN_GAP || gj - gi > FAN_GAP {
                let (a, b, (ra, oa), (rb, ob)) = if gi > gj { (i, j, (ri, oi), (rj, oj)) } else { (j, i, (rj, oj), (ri, oi)) };
                let mut pts = vec![(ra, oa)];
                pts.extend(fan(a, b));
                pts.extend([(rb, ob), (l.ring[b], false)]);
                let fanned: Vec<[[f32; 3]; 3]> = pts.windows(2).map(|w| [l.ring[a], w[0].0, w[1].0]).collect();
                let s0 = signed(&fanned[0]).signum();
                if fanned.iter().all(|t| signed(t).signum() == s0 && signed(t).abs() > 1e-3) {
                    for &(r, o) in &pts {
                        if o {
                            open.insert(grid_key(r));
                        }
                    }
                    fanned
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if !tris.is_empty() {
                out.extend(tris);
                continue;
            }
            let (a, b) = ([vi, vj, rj], [vi, rj, ri]);
            // outside a counter-clockwise loop the quad runs clockwise; anything else means crossing rays
            if signed(&a) * sign >= -1e-3 || signed(&b) * sign >= -1e-3 {
                continue;
            }
            out.extend([a, b]);
            for (r, o) in [(ri, oi), (rj, oj)] {
                if o {
                    open.insert(grid_key(r));
                }
            }
        }
    }
    (out, open)
}

/// A vertex on the 1 cm grid, so the world's shared vertices pair up.
fn grid_key(p: [f32; 3]) -> [i64; 3] {
    p.map(|c| (c * 100.0).round() as i64)
}

/// The connected piece of each triangle: triangles sharing a vertex (1 cm grid) are one piece.
/// Returns a piece id per triangle (the lowest triangle index of the piece).
pub(crate) fn pieces(tris: &[[[f32; 3]; 3]]) -> Vec<usize> {
    use std::collections::HashMap;
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..tris.len()).collect();
    let mut first: HashMap<[i64; 3], usize> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        for &p in t {
            let other = *first.entry(grid_key(p)).or_insert(ti);
            let (a, b) = (find(&mut parent, ti), find(&mut parent, other));
            // the lower index becomes the root, so ids are the piece's lowest triangle
            parent[a.max(b)] = a.min(b);
        }
    }
    (0..tris.len()).map(|i| find(&mut parent, i)).collect()
}

/// The triangle at point `p` (scene space): the one whose XZ outline contains it, nearest in
/// height; none contain it: the one with the nearest centroid.
pub(crate) fn pick(tris: &[[[f32; 3]; 3]], p: [f32; 3]) -> Option<usize> {
    let inside = |t: &[[f32; 3]; 3]| -> Option<f32> {
        let d = (t[1][2] - t[2][2]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][2] - t[2][2]);
        if d.abs() < 1e-9 {
            return None;
        }
        let a = ((t[1][2] - t[2][2]) * (p[0] - t[2][0]) + (t[2][0] - t[1][0]) * (p[2] - t[2][2])) / d;
        let b = ((t[2][2] - t[0][2]) * (p[0] - t[2][0]) + (t[0][0] - t[2][0]) * (p[2] - t[2][2])) / d;
        let c = 1.0 - a - b;
        (a >= -1e-4 && b >= -1e-4 && c >= -1e-4).then(|| (a * t[0][1] + b * t[1][1] + c * t[2][1] - p[1]).abs())
    };
    let best = tris.iter().enumerate().filter_map(|(i, t)| inside(t).map(|dy| (i, dy))).min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = best {
        return Some(i);
    }
    let dist = |t: &[[f32; 3]; 3]| {
        let c: [f32; 3] = std::array::from_fn(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
        (0..3).map(|k| (c[k] - p[k]).powi(2)).sum::<f32>()
    };
    tris.iter().enumerate().min_by(|a, b| dist(a.1).total_cmp(&dist(b.1))).map(|(i, _)| i)
}

/// Metres per repeat of a bed texture [design choice: the fill ground's default].
const BED_TILE: f32 = 4.0;

/// How the track's own polygons with texture `name` look: its layer and their mean baked colour
/// (weighted by area), for a bed made from nothing (`Water Area ... Bed NAME`). None: the track
/// has no such textured polygon.
fn bed_look(s: &Scene, name: &str) -> Option<(f32, [f32; 4])> {
    let ids = texture_ids(&s.world_textures, name);
    let (mut layer, mut sum, mut area) = (None, [0.0f32; 4], 0.0f32);
    for ti in s.world_tri_texture.iter().enumerate().filter(|(_, t)| ids.contains(t)).map(|(ti, _)| ti) {
        let Some(v) = s.tris.get(ti * 3..ti * 3 + 3).filter(|v| v[0].layer >= 0.0) else { continue };
        layer.get_or_insert(v[0].layer);
        let e = |a: usize, b: usize| std::array::from_fn::<f32, 3, _>(|i| v[b].pos[i] - v[a].pos[i]);
        let (p, q) = (e(0, 1), e(0, 2));
        let c = [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
        let a = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / 2.0;
        for (k, c) in sum.iter_mut().enumerate() {
            *c += a * (v[0].color[k] + v[1].color[k] + v[2].color[k]) / 3.0;
        }
        area += a;
    }
    let layer = layer?;
    Some((layer, if area > 0.0 { sum.map(|c| c / area) } else { [1.0; 4] }))
}

/// A bed triangle made from nothing: `t` with the bed texture's look, uv = world metres /
/// `BED_TILE`, wound to face up like the fill's ground (the surface is drawn double-sided).
fn floor_tri(t: &[[f32; 3]; 3], layer: f32, color: [f32; 4]) -> [Vertex; 3] {
    let v = |p: [f32; 3]| Vertex { pos: p, uv: [p[0] / BED_TILE, p[2] / BED_TILE], color, layer, normal: [0.0, 1.0, 0.0], env: 0.0 };
    let (p, q) = ([t[1][0] - t[0][0], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][2] - t[0][2]]);
    if p[1] * q[0] - p[0] * q[1] > 0.0 { [v(t[0]), v(t[1]), v(t[2])] } else { [v(t[0]), v(t[2]), v(t[1])] }
}

/// Mesh the bodies of `bodies` against the world of `s`. Texture bodies take the world
/// triangles (same vertices, so the surface sits exactly where the original's did); areas are
/// triangulated. The first `MAX_BODIES` bodies count.
pub fn build(bodies: &[Body], s: &Scene) -> Mesh {
    build_with(bodies, s, false)
}

/// The surface only, for the World Editor while a drag is held [design choice]: no ocean subdivision, no bed and every
/// vertex calm (flat), so a big area stays cheap to re-mesh (the full mesh is up to `WATER_TRIS` triangles).
/// `hide` is as `build`'s; the full mesh follows on release.
pub fn preview(bodies: &[Body], s: &Scene) -> Mesh {
    build_with(bodies, s, true)
}

fn build_with(bodies: &[Body], s: &Scene, preview: bool) -> Mesh {
    let mut m = Mesh::default();
    let limit = EdgeLimit::new(s);
    if bodies.len() > MAX_BODIES {
        log::warn!(target: "render", "water: only the first {MAX_BODIES} of {} bodies are used", bodies.len());
    }
    let bodies = &bodies[..bodies.len().min(MAX_BODIES)];
    // the world triangles of each texture body; a `Piece` body keeps the connected piece at its point
    let sets: Vec<Option<Vec<usize>>> = bodies.iter().map(|b| match &b.source {
        Source::Texture { name, piece } => Some(texture_scope(s, name, *piece, "water")),
        Source::Area { .. } => None,
    }).collect();
    let claimed: std::collections::HashSet<usize> = bodies.iter().zip(&sets)
        .filter(|(b, _)| matches!(b.source, Source::Texture { piece: Some(_), .. }))
        .flat_map(|(_, set)| set.iter().flatten().copied()).collect();
    // each body's surface triangles, its bed (world vertices) and its open-sea rim (`extension`: not a shore)
    type Shape = (Vec<[[f32; 3]; 3]>, Vec<LitTri>, std::collections::BTreeSet<[i64; 3]>);
    let mut shapes: Vec<Shape> = Vec::new();
    for (bi, b) in bodies.iter().enumerate() {
        m.params.push(b.params.packed());
        let mut tris: Vec<[[f32; 3]; 3]> = Vec::new();
        // (#691 phase B: each triangle with its corners' lift bytes as floats, interpolated with the colour)
        let mut floor: Vec<LitTri> = Vec::new();
        let mut open = std::collections::BTreeSet::new();
        match &b.source {
            Source::Texture { piece, name } => {
                // the bed of joined untextured polygons (#456) takes the first texture's look, so the dark flat colour
                // of the original's far sea does not show as a seam against the `WATT` bed [design choice]
                let main_look = name.split('+').next().and_then(|n| bed_look(s, n));
                let mut own = std::collections::HashSet::new();
                for &ti in sets[bi].as_deref().unwrap_or_default() {
                    // a body without `Piece` leaves the pieces other bodies claimed to them
                    if piece.is_none() && claimed.contains(&ti) {
                        continue;
                    }
                    let v = &s.tris[ti * 3..ti * 3 + 3];
                    match main_look.filter(|_| s.world_tri_texture.get(ti) == Some(&u32::MAX)) {
                        Some((layer, color)) => floor.push(unlit(floor_tri(&[v[0].pos, v[1].pos, v[2].pos], layer, color))),
                        None => floor.push(([v[0], v[1], v[2]], std::array::from_fn(|k| s.world_lift.get(ti * 3 + k).map_or([0.0; 4], |l| l.map(f32::from))))),
                    }
                    if m.hide.is_empty() {
                        m.hide = vec![false; s.tris.len() / 3];
                    }
                    m.hide[ti] = true;
                    own.insert(ti);
                    tris.push([v[0].pos, v[1].pos, v[2].pos]);
                }
                // interior holes of the original's polygons become water too (`FillHoles`); they
                // have no world triangle to hide, and take the bed's look from the texture
                if b.params.fill_holes > 0.0 {
                    let patch = hole_patches(&tris, b.params.fill_holes);
                    if let Some((layer, color)) = main_look {
                        floor.extend(patch.iter().map(|t| unlit(floor_tri(t, layer, color))));
                    }
                    tris.extend(patch);
                }
                // the open sea runs on past the outer edge to the first land (`Extend`, #536); like the patches it has
                // no world triangle to hide and takes the bed's look from the texture
                if b.params.extend > 0.0 {
                    let land: Vec<[[f32; 3]; 3]> = (0..s.tris.len() / 3).filter(|ti| !own.contains(ti))
                        .map(|ti| std::array::from_fn(|k| s.tris[ti * 3 + k].pos)).collect();
                    let (ext, rim) = extension(&tris, &land, b.params.extend);
                    if let Some((layer, color)) = main_look {
                        floor.extend(ext.iter().map(|t| unlit(floor_tri(t, layer, color))));
                    }
                    tris.extend(ext);
                    open = rim;
                }
            }
            Source::Area { level, points } => {
                for t in super::fill::triangulate(points) {
                    let p = |i: usize| [points[t[i]][0], *level, -points[t[i]][1]];
                    tris.push([p(0), p(1), p(2)]);
                }
                // a `Bed` texture gives the area a floor (texture bodies have the hidden polygons)
                if let Some((layer, color)) = b.bed.as_deref().filter(|_| !preview).and_then(|n| bed_look(s, n)) {
                    floor.extend(tris.iter().map(|t| unlit(floor_tri(t, layer, color))));
                }
            }
        }
        shapes.push((tris, floor, open));
    }
    // a body is subdivided when it is an ocean (the swells displace it) or has a bed (its drop follows the shore); one
    // budget for all, since they share the vertex buffer (and their beds the bed buffer)
    let has_bed = |b: &Body, floor: &[LitTri]| b.params.bed_depth > 0.0 && !floor.is_empty();
    let subdivided: Vec<(&[[[f32; 3]; 3]], bool)> = bodies.iter().zip(&shapes)
        .map(|(b, (tris, floor, _))| (tris.as_slice(), !preview && (b.params.style == Style::Ocean || has_bed(b, floor)))).collect();
    // with `Extend`, the swells' outline coarsens with the distance from the land (the world left in the Remaster draw)
    // rather than from the world's bounds (#536); without it every body grades as before
    let mut limit = limit;
    let extend = bodies.iter().map(|b| b.params.extend).fold(0.0f32, f32::max);
    if extend > 0.0 && !preview {
        let land: Vec<[[f32; 3]; 3]> = (0..s.tris.len() / 3).filter(|&ti| !m.hide.get(ti).copied().unwrap_or(false))
            .map(|ti| std::array::from_fn(|k| s.tris[ti * 3 + k].pos)).collect();
        limit.near = NearGrid::new(&land, extend + NEAR_CELL).map(std::sync::Arc::new);
    }
    let limit = limit.budgeted(&subdivided);
    for (bi, (b, (tris, floor, open))) in bodies.iter().zip(shapes.iter()).enumerate() {
        let ocean = b.params.style == Style::Ocean;
        // the shore distance calms the ocean's swells (still water is not displaced) and shapes the bed
        let calm = calm_distance(&b.params);
        if preview {
            m.verts.extend(tris.iter().flatten().map(|&p| vertex(p, bi, if ocean { 0.0 } else { 1.0 })));
            continue;
        }
        let bed = has_bed(b, floor);
        let reach = if bed { calm.max(b.params.bed_depth / BED_SLOPE) } else { calm };
        // the open-sea rim of `extension` is not a shore: the swell and the bed's depth run on to it
        let shore = shoreline(tris).into_iter().filter(|e| !open.contains(&grid_key(e[0])) && !open.contains(&grid_key(e[1]))).collect();
        let grid = (ocean || bed).then(|| ShoreGrid::new(shore, reach));
        let mut fine = Vec::new();
        for &t in tris {
            if ocean { subdivide(t, &|p| limit.at(p), &mut |t| fine.push(t)) } else { fine.push(t) }
        }
        for t in fine {
            m.verts.extend(t.iter().map(|&p| vertex(p, bi, if ocean { grid.as_ref().map_or(1.0, |g| (g.distance(p) / calm).min(1.0)) } else { 1.0 })));
        }
        if let Some(g) = grid.as_ref().filter(|_| bed) {
            let mut fine = Vec::new();
            for &t in floor {
                subdivide_lit(t, &|p| limit.at(p), &mut |t| fine.push(t));
            }
            for (mut v, lift) in fine.into_iter().flat_map(|(v, l)| v.into_iter().zip(l)) {
                v.pos[1] -= bed_drop(&b.params, g.distance(v.pos));
                m.bed.push(v);
                m.bed_lift.push(lift.map(|x| x.round().clamp(0.0, 255.0) as u8));
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let line = "Texture WATT Style ocean WaveHeight 2 Deep 0 0 1 Shore 1 0.5 0 Extinction 3 Tiling 2 FoamHeight 0.5";
        let b = parse(&line.split_whitespace().collect::<Vec<_>>()).unwrap();
        assert_eq!(b.params.wave_height, 2.0);
        assert_eq!(b.params.deep, [0.0, 0.0, 1.0]);
        assert_eq!((b.params.shore, b.params.extinction), ([1.0, 0.5, 0.0], 3.0));
        assert_eq!((b.params.tiling, b.params.foam_height), (2.0, 0.5));
        assert_eq!(bed_drop(&b.params, 2.0), 0.5);
        assert_eq!(bed_drop(&b.params, 100.0), b.params.bed_depth);
        let t = to_text(&b);
        let b2 = parse(&t.split_whitespace().skip(1).collect::<Vec<_>>()).unwrap();
        assert_eq!(b, b2);
        let a = parse(&["Area", "Level", "-3", "Point", "0", "0", "Point", "9", "0", "Point", "9", "9"]).unwrap();
        assert_eq!(parse(&to_text(&a).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), a);
        assert!(parse(&["Area", "Point", "0", "0"]).is_err());
        // an area's bed texture and the caustics strength survive the file, and are written only when set
        let a = parse(&["Area", "Level", "-3", "Point", "0", "0", "Point", "9", "0", "Point", "9", "9", "Bed", "Sandb.iff", "Caustics", "0.2"]).unwrap();
        assert_eq!((a.bed.as_deref(), a.params.caustics), (Some("Sandb.iff"), 0.2));
        assert_eq!(parse(&to_text(&a).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), a);
        assert!(!to_text(&b).contains("Bed") && !to_text(&b).contains("Caustics"));
        assert_eq!(a.params.packed()[6][1], 0.2);
    }

    #[test]
    fn untextured_is_a_texture_name() {
        let names = vec!["Watt.iff".to_string(), "Sandv2.iff".to_string()];
        assert_eq!(texture_ids(&names, "UNTEXTURED"), vec![u32::MAX]);
        assert_eq!(texture_ids(&names, "watt"), vec![0]);
        let b = parse(&["Texture", "WATT+Sandv2+untextured", "Style", "ocean"]).unwrap();
        assert_eq!(b.source, Source::Texture { name: "WATT+Sandv2+untextured".into(), piece: None });
        assert_eq!(parse(&to_text(&b).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), b);
    }

    #[test]
    fn piece_splits_a_texture_and_finds_its_point() {
        let sq = |x: f32, y: f32| {
            let (a, b, c, d) = ([x, y, 0.0], [x + 10.0, y, 0.0], [x + 10.0, y, 10.0], [x, y, 10.0]);
            [[a, b, c], [a, c, d]]
        };
        // two squares of two triangles, apart: two pieces
        let tris: Vec<[[f32; 3]; 3]> = sq(0.0, -3.0).into_iter().chain(sq(100.0, -5.0)).collect();
        let id = pieces(&tris);
        assert_eq!(id, vec![0, 0, 2, 2]);
        assert_eq!(pick(&tris, [105.0, -5.0, 2.0]).map(|i| id[i]), Some(2));
        assert_eq!(pick(&tris, [5.0, -3.0, 8.0]).map(|i| id[i]), Some(0));
        // off both: the nearest centroid
        assert_eq!(pick(&tris, [60.0, 0.0, 5.0]).map(|i| id[i]), Some(2));
        let t = "Texture WATT Piece 22 -15.2 -1240 Style still";
        let b = parse(&t.split_whitespace().collect::<Vec<_>>()).unwrap();
        assert_eq!(b.source, Source::Texture { name: "WATT".into(), piece: Some([22.0, -15.2, -1240.0]) });
        assert_eq!(parse(&to_text(&b).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), b);
    }

    #[test]
    fn holes_are_closed_up_to_their_area() {
        // a 3 x 3 grid of 10 m cells without the middle one: a 100 m² hole in a 900 m² outline
        let mut tris = Vec::new();
        for (cx, cz) in (0..9).map(|i| (i % 3, i / 3)).filter(|&c| c != (1, 1)) {
            let (x0, z0, x1, z1) = (cx as f32 * 10.0, cz as f32 * 10.0, cx as f32 * 10.0 + 10.0, cz as f32 * 10.0 + 10.0);
            let (a, b, c, d) = ([x0, -3.0, z0], [x1, -3.0, z0], [x1, -3.0, z1], [x0, -3.0, z1]);
            tris.extend([[a, b, c], [a, c, d]]);
        }
        assert!(hole_patches(&tris, 50.0).is_empty());
        let patch = hole_patches(&tris, 150.0);
        assert_eq!(patch.len(), 2);
        let area: f32 = patch.iter().map(|t| ((t[1][0] - t[0][0]) * (t[2][2] - t[0][2]) - (t[1][2] - t[0][2]) * (t[2][0] - t[0][0])).abs() / 2.0).sum();
        assert!((area - 100.0).abs() < 1e-3);
        // closed: only the outer 12 edges are left as shore
        let mut all = tris.clone();
        all.extend(patch);
        assert_eq!(shoreline(&all).len(), 12);
        // the outer boundary is never a hole, however large the limit
        assert_eq!(hole_patches(&tris, 1e9).len(), 2);
        let t = parse(&["Texture", "Pyttesnu", "Style", "ocean", "FillHoles", "1500"]).unwrap();
        assert_eq!(t.params.fill_holes, 1500.0);
        assert_eq!(parse(&to_text(&t).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), t);
    }

    #[test]
    fn hole_closing_is_deterministic() {
        // an asymmetric L-shaped hole in a 5 x 5 grid of 10 m cells: its ear clipping depends on where the walk starts
        // and which way it goes, so a HashMap's random order gave a different patch each run (#536)
        let hole = [(1, 1), (1, 2), (1, 3), (2, 1), (3, 1)];
        let mut tris = Vec::new();
        for (cx, cz) in (0..25).map(|i| (i % 5, i / 5)).filter(|c| !hole.contains(c)) {
            let (x0, z0, x1, z1) = (cx as f32 * 10.0, cz as f32 * 10.0, cx as f32 * 10.0 + 10.0, cz as f32 * 10.0 + 10.0);
            let (a, b, c, d) = ([x0, -3.0, z0], [x1, -3.0, z0], [x1, -3.0, z1], [x0, -3.0, z1]);
            tris.extend([[a, b, c], [a, c, d]]);
        }
        let first = (hole_patches(&tris, 1e4), shoreline(&tris));
        assert!(!first.0.is_empty());
        // every new HashMap has its own random state, so the old code differed within a handful of calls
        for _ in 0..16 {
            assert_eq!((hole_patches(&tris, 1e4), shoreline(&tris)), first);
        }
    }

    /// `cells` 10 m cells (x, z index) as two triangles each, at height `y`
    fn cells(cells: &[(i32, i32)], y: f32) -> Vec<[[f32; 3]; 3]> {
        let mut tris = Vec::new();
        for &(cx, cz) in cells {
            let (x0, z0, x1, z1) = (cx as f32 * 10.0, cz as f32 * 10.0, cx as f32 * 10.0 + 10.0, cz as f32 * 10.0 + 10.0);
            let (a, b, c, d) = ([x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]);
            tris.extend([[a, b, c], [a, c, d]]);
        }
        tris
    }

    /// an axis-aligned box top (two triangles) from (x0, z0) to (x1, z1) at height `y`
    fn slab(x0: f32, z0: f32, x1: f32, z1: f32, y: f32) -> [[[f32; 3]; 3]; 2] {
        let (a, b, c, d) = ([x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]);
        [[a, b, c], [a, c, d]]
    }

    #[test]
    fn the_open_sea_runs_on_to_the_first_land() {
        // a 100 m square sea at y 0; land 30 m off its east side, land touching its north side, a flat slab at the sea's
        // level off its south side, and a raised barrier over its own water across the west edge (#536)
        let sea = cells(&(0..100).map(|i| (i % 10, i / 10)).collect::<Vec<_>>(), 0.0);
        let mut land: Vec<[[f32; 3]; 3]> = Vec::new();
        land.extend(slab(130.0, -500.0, 140.0, 95.0, 5.0));
        land.extend(slab(-500.0, 100.0, 500.0, 110.0, 5.0));
        land.extend(slab(-50.0, -30.0, 90.0, -10.0, 0.2));
        land.push([[-5.0, 3.0, 45.0], [30.0, 3.0, 45.0], [30.0, 3.0, 55.0]]);
        let (ext, open) = extension(&sea, &land, 200.0);
        assert!(!ext.is_empty() && !open.is_empty());
        let pts: Vec<[f32; 3]> = ext.iter().flatten().copied().collect();
        // west (through the barrier) and south (over the slab) run the full 200 m
        let near = |p: &&[f32; 3], z: f32| (p[2] - z).abs() < 1.0;
        assert!(pts.iter().filter(|p| near(p, 50.0)).any(|p| (p[0] + 200.0).abs() < 0.5));
        assert!(pts.iter().any(|p| (p[2] + 200.0).abs() < 0.5 && (p[0] - 50.0).abs() < 1.0));
        // east stops at the land, north (land at the shore) gets nothing
        assert!(pts.iter().all(|p| p[0] <= 130.0 + 1e-2 && p[2] <= 100.0 + 1e-2));
        assert!(pts.iter().filter(|p| near(p, 50.0)).any(|p| (p[0] - 130.0).abs() < 0.5));
        // the full-length rims are open sea, the rim at the land is not
        assert!(open.contains(&grid_key([-200.0, 0.0, 50.0])));
        assert!(!open.contains(&grid_key([130.0, 0.0, 50.0])));
        // the old west edge is no longer a shore, the north one still is
        let mut all = sea.clone();
        all.extend(ext.iter().copied());
        let shore = shoreline(&all);
        assert!(!shore.iter().any(|e| e[0][0] == 0.0 && e[1][0] == 0.0 && e[0][2].max(e[1][2]) <= 90.0));
        assert!(shore.iter().any(|e| e[0][2] == 100.0 && e[1][2] == 100.0));
        // the round trip of the file option
        let t = parse(&["Texture", "Pyttesnu", "Style", "ocean", "FillHoles", "1500", "Extend", "800"]).unwrap();
        assert_eq!(t.params.extend, 800.0);
        assert_eq!(parse(&to_text(&t).split_whitespace().skip(1).collect::<Vec<_>>()).unwrap(), t);
        assert!(!to_text(&parse(&["Texture", "WATT", "Style", "ocean"]).unwrap()).contains("Extend"));
    }

    #[test]
    fn a_stepped_edge_extends_without_crossing() {
        // a staircase edge (Atlantika's SE end): every extension triangle winds the same way, none overlaps the sea, and
        // the result is the same on every call
        let steps: Vec<(i32, i32)> = (0..12).flat_map(|x| (0..(12 - x).min(8)).map(move |z| (x, z))).collect();
        let sea = cells(&steps, 0.0);
        let (ext, open) = extension(&sea, &[], 300.0);
        assert!(!ext.is_empty());
        let signed = |t: &[[f32; 3]; 3]| (t[1][0] - t[0][0]) * (t[2][2] - t[0][2]) - (t[1][2] - t[0][2]) * (t[2][0] - t[0][0]);
        let s0 = signed(&ext[0]).signum();
        assert!(ext.iter().all(|t| signed(t).signum() == s0 && signed(t).abs() > 1e-3));
        let pts: Vec<[f32; 2]> = shore_loops(&sea).remove(0).pts;
        for t in &ext {
            let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
            assert!(!inside_xz(c, &pts), "{c:?}");
        }
        for _ in 0..4 {
            assert_eq!(extension(&sea, &[], 300.0), (ext.clone(), open.clone()));
        }
    }

    #[test]
    fn near_grid_measures_from_the_land() {
        // a 10 m square of land at the origin: 0 on it, about the distance out to 200 m, nothing past the margin (#536)
        let g = NearGrid::new(&slab(-5.0, -5.0, 5.0, 5.0, 1.0), 200.0).unwrap();
        assert_eq!(g.at([0.0, 0.0, 0.0]), Some(0.0));
        let d = g.at([120.0, 0.0, 0.0]).unwrap();
        assert!((d - 120.0).abs() <= 2.0 * NEAR_CELL, "{d}");
        assert!(g.at([90.0, 0.0, 90.0]).unwrap() > g.at([90.0, 0.0, 0.0]).unwrap());
        assert_eq!(g.at([400.0, 0.0, 0.0]), None);
        // the limit far from land is coarser than by the land, also inside the world's bounds
        let limit = EdgeLimit { bounds: Some(([-500.0, -500.0], [500.0, 500.0])), scale: 1.0, near: Some(std::sync::Arc::new(g)) };
        assert_eq!(limit.at([0.0, 0.0, 0.0]), OCEAN_EDGE);
        assert!(limit.at([180.0, 0.0, 0.0]) > 2.0 * OCEAN_EDGE);
    }

    #[test]
    fn shore_distance() {
        // a 20 x 20 square of two triangles: the diagonal is inside, the four sides are shore
        let (a, b, c, d) = ([0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 0.0, 20.0], [0.0, 0.0, 20.0]);
        let shore = shoreline(&[[a, b, c], [a, c, d]]);
        assert_eq!(shore.len(), 4);
        let g = ShoreGrid::new(shore, 50.0);
        assert!((g.distance([10.0, 0.0, 10.0]) - 10.0).abs() < 1e-4);
        assert!((g.distance([3.0, 0.0, 10.0]) - 3.0).abs() < 1e-4);
        assert!(g.distance([0.0, 0.0, 5.0]) < 1e-4);
    }

    #[test]
    fn tiny_cap_does_not_blow_up_the_buckets() {
        // one 200 m edge with a 1 cm cap: 1 cm buckets would be 20000 cells along it (and millions for a diagonal)
        let seg = vec![[[0.0, 0.0, 0.0], [200.0, 0.0, 150.0]]];
        let g = ShoreGrid::new(seg.clone(), 0.01);
        assert!((g.distance([0.0, 0.0, 0.005]) - 0.004).abs() < 1e-3);
        assert_eq!(g.distance([0.0, 0.0, 5.0]), 0.01);
        // the same distances as the brute-force minimum, capped
        for p in [[10.0, 0.0, 7.4], [10.0, 0.0, 7.5075], [150.0, 0.0, 112.5], [150.0, 0.0, 112.504]] {
            assert_eq!(g.distance(p), segment_distance(p, seg[0]).min(0.01));
        }
    }

    #[test]
    fn subdivided_neighbours_share_their_edge_vertices() {
        // two triangles of a quad: the shared diagonal must carry the same points from both sides
        let (a, b, c, d) = ([0.0, 0.0, 0.0], [37.0, 0.0, 3.0], [41.0, 0.0, 29.0], [-2.0, 0.0, 22.0]);
        let (mut t1, mut t2) = (Vec::new(), Vec::new());
        subdivide([a, b, c], &|_| 4.0, &mut |t| t1.push(t));
        subdivide([a, c, d], &|_| 4.0, &mut |t| t2.push(t));
        let on_diagonal = |ts: &[[[f32; 3]; 3]]| {
            let mut v: Vec<[i32; 3]> = ts.iter().flatten().filter(|p| {
                let (ac, ap) = ((c[0] - a[0], c[2] - a[2]), (p[0] - a[0], p[2] - a[2]));
                (ac.0 * ap.1 - ac.1 * ap.0).abs() < 1e-2
            }).map(|p| p.map(|x| (x * 100.0).round() as i32)).collect();
            v.sort();
            v.dedup();
            v
        };
        assert!(on_diagonal(&t1).len() > 4);
        assert_eq!(on_diagonal(&t1), on_diagonal(&t2));
    }

    /// the triangles `tris` subdivide into under `limit`
    fn fine(tris: &[[[f32; 3]; 3]], limit: &EdgeLimit) -> Vec<[[f32; 3]; 3]> {
        let mut out = Vec::new();
        for &t in tris {
            subdivide(t, &|p| limit.at(p), &mut |t| out.push(t));
        }
        out
    }

    /// a square of side `w` centred on the origin, two triangles at y 0
    fn square(w: f32) -> Vec<[[f32; 3]; 3]> {
        let h = w / 2.0;
        let (a, b, c, d) = ([-h, 0.0, -h], [h, 0.0, -h], [h, 0.0, h], [-h, 0.0, h]);
        vec![[a, b, c], [a, c, d]]
    }

    #[test]
    fn water_buffer_fits_the_gpu_limit() {
        // #523: all bodies' surfaces share one vertex buffer; wgpu's default max_buffer_size is 256 MiB
        assert!(WATER_TRIS * 3 * std::mem::size_of::<Vertex>() <= 256 << 20);
    }

    #[test]
    fn huge_ocean_stays_in_budget() {
        // #523: a 3 km area around a 1 km world was 4.2 M triangles at 4 m
        let limit = EdgeLimit { bounds: Some(([-500.0, -500.0], [500.0, 500.0])), scale: 1.0, near: None };
        let tris = square(3000.0);
        let b = limit.budgeted(&[(&tris, true)]);
        assert_eq!(b.scale, 1.0);
        let n = fine(&tris, &b).len();
        assert!(n <= WATER_TRIS && n > WATER_TRIS / 4, "{n}");
        // no world at all: the budget alone bounds it, also shared by two such bodies
        let b = EdgeLimit { bounds: None, scale: 1.0, near: None }.budgeted(&[(&tris, true), (&tris, true)]);
        assert!(b.scale > 1.0);
        assert!(2 * fine(&tris, &b).len() <= WATER_TRIS);
    }

    #[test]
    fn water_near_the_world_keeps_4_m() {
        // a 200 m body inside the world's bounds subdivides exactly as before #523
        let limit = EdgeLimit { bounds: Some(([-500.0, -500.0], [500.0, 500.0])), scale: 1.0, near: None }.budgeted(&[(&square(200.0), true)]);
        assert_eq!(limit.scale, 1.0);
        let mut old = Vec::new();
        for t in square(200.0) {
            subdivide(t, &|_| OCEAN_EDGE, &mut |t| old.push(t));
        }
        assert_eq!(fine(&square(200.0), &limit), old);
    }

    #[test]
    fn graded_neighbours_share_their_edge_vertices() {
        // a quad from inside the bounds to 400 m out: the shared diagonal carries the same points from both sides
        let limit = EdgeLimit { bounds: Some(([-100.0, -100.0], [0.0, 0.0])), scale: 1.0, near: None };
        let (a, b, c, d) = ([-30.0, 0.0, -20.0], [400.0, 0.0, -10.0], [380.0, 0.0, 300.0], [-20.0, 0.0, 280.0]);
        let (t1, t2) = (fine(&[[a, b, c]], &limit), fine(&[[a, c, d]], &limit));
        let on_diagonal = |ts: &[[[f32; 3]; 3]]| {
            let mut v: Vec<[i32; 3]> = ts.iter().flatten().filter(|p| {
                let (ac, ap) = ((c[0] - a[0], c[2] - a[2]), (p[0] - a[0], p[2] - a[2]));
                (ac.0 * ap.1 - ac.1 * ap.0).abs() / (ac.0.hypot(ac.1)) < 1e-2
            }).map(|p| p.map(|x| (x * 100.0).round() as i32)).collect();
            v.sort();
            v.dedup();
            v
        };
        assert!(on_diagonal(&t1).len() > 8);
        assert_eq!(on_diagonal(&t1), on_diagonal(&t2));
        // and the far corner is coarser than the near one
        let longest = |ts: &[[[f32; 3]; 3]], q: [f32; 3]| ts.iter().filter(|t| t.contains(&q)).map(|t| (0..3).map(|k| {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            (u[0] - v[0]).hypot(u[2] - v[2])
        }).fold(0.0f32, f32::max)).fold(0.0f32, f32::max);
        assert!(longest(&t1, a) <= OCEAN_EDGE + 1e-3);
        assert!(longest(&t1, b) > 2.0 * OCEAN_EDGE);
    }

    #[test]
    fn subdivide_limits_edges() {
        let mut out = Vec::new();
        subdivide([[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [0.0, 0.0, 20.0]], &|_| 4.0, &mut |t| out.push(t));
        assert!(out.len() > 8);
        for t in out {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                assert!(((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() <= 4.0 + 1e-3);
            }
        }
    }
}
