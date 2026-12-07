//! REMASTER texture pack (Gitea #211): upscaled colour, normal and roughness maps that replace
//! the originals' art, read from the user's install and falling back to the original per texture.
//!
//! Files, per IFF base name (`triroad.iff` -> `triroad`), first in `remaster/textures/trackNN/`,
//! then in `remaster/textures/`, matched case-insensitively:
//! `NAME.png` colour, `NAME_n.png` tangent-space normal (OpenGL, green up), `NAME_r.png`
//! roughness (grey, 1 = rough) or `NAME_nr.png` = normal rgb + roughness in alpha (the layout
//! of the carbon / tyre assets), `NAME_e.png` the night glow (#663: emissive RGB, black = none, alpha
//! ignored; added by the night weight, #852: a night track's own night too, times the recipe's `GlowGain`). Every part is optional. The contract: 09-remaster 9.37.

use std::path::Path;

/// One decoded map, RGBA8.
pub struct Map {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// The files found for one texture.
#[derive(Default)]
pub struct Material {
    pub colour: Option<Map>,
    /// normal in rgb; the alpha is the roughness (255 = fully rough when there is no map)
    pub normal: Option<Map>,
    pub has_rough: bool,
    /// #663 the night glow, RGB (alpha set to 255)
    pub emissive: Option<Map>,
}

impl Material {
    pub fn is_empty(&self) -> bool {
        self.colour.is_none() && self.normal.is_none() && self.emissive.is_none()
    }

    /// The layers this material takes in the pack array (colour, normal); the night glow has its own (#669).
    pub fn layers(&self) -> usize {
        self.colour.is_some() as usize + self.normal.is_some() as usize
    }
}

/// `TRIROAD.IFF` / `Data\x\triroad.iff` -> `triroad`
pub fn stem(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase();
    base.strip_suffix(".iff").map(String::from).unwrap_or(base)
}

/// Any 8/16-bit PNG (grey, grey+alpha, RGB, RGBA, palette) as RGBA8.
pub fn decode_png(bytes: &[u8]) -> Option<Map> {
    let mut dec = ::png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(::png::Transformations::EXPAND | ::png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    if info.bit_depth != ::png::BitDepth::Eight || info.width == 0 || info.height == 0 {
        return None;
    }
    let n = info.buffer_size();
    let rgba: Vec<u8> = match info.color_type {
        // the decoder's buffer itself: a copy would double the peak memory of a big picture (#571)
        ::png::ColorType::Rgba => {
            buf.truncate(n);
            buf
        }
        ::png::ColorType::Rgb => buf[..n].as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        ::png::ColorType::Grayscale => buf[..n].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        ::png::ColorType::GrayscaleAlpha => buf[..n].as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        ::png::ColorType::Indexed => return None,
    };
    Some(Map { w: info.width, h: info.height, rgba })
}

fn read_map(root: &Path, dirs: &[String], file: &str) -> Option<Map> {
    dirs.iter().find_map(|d| motor_data::fs::read(root, &format!("{d}/{file}")).ok()).and_then(|b| decode_png(&b))
}

/// The pack's files of texture `name` on `track`; `notes` collects a line per file that exists
/// but cannot be decoded (the original is used for that part).
pub fn find(root: &Path, track: u32, name: &str, notes: &mut Vec<String>) -> Material {
    let s = stem(name);
    let dirs = [format!("remaster/textures/track{track:02}"), "remaster/textures".to_string()];
    let mut get = |suffix: &str| {
        let file = format!("{s}{suffix}.png");
        let m = read_map(root, &dirs, &file);
        if m.is_none() && dirs.iter().any(|d| motor_data::fs::find_ci(root, &format!("{d}/{file}")).is_some()) {
            notes.push(format!("{file} unreadable"));
        }
        m
    };
    let colour = get("");
    let n = get("_n");
    let r = get("_r");
    let nr = get("_nr");
    let emissive = get("_e").map(|mut e| {
        e.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        e
    });
    let mut m = Material { colour, emissive, ..Default::default() };
    // a separate normal map wins over a packed one
    match (n, nr) {
        (Some(mut n), _) => {
            n.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            m.normal = Some(n);
        }
        (None, Some(packed)) => {
            m.normal = Some(packed);
            m.has_rough = true;
        }
        (None, None) => {}
    }
    if let Some(r) = r {
        // the roughness map (its red channel) rides in the normal's alpha; without a normal map
        // it carries a flat normal
        let n = m.normal.get_or_insert_with(|| Map { w: r.w, h: r.h, rgba: [128, 128, 255, 255].repeat((r.w * r.h) as usize) });
        let r = if (r.w, r.h) == (n.w, n.h) { r } else { resize(&r, n.w, n.h) };
        n.rgba.as_chunks_mut::<4>().0.iter_mut().zip(r.rgba.as_chunks::<4>().0.iter()).for_each(|(d, s)| d[3] = s[0]);
        m.has_rough = true;
    }
    m
}

/// The recipe line key of a texture's mapping (`NAME Mapping world`, #521) and of its density
/// (`NAME Density 25.4`, texels of the original per metre).
pub const MAPPING_KEY: &str = "Mapping";
pub const DENSITY_KEY: &str = "Density";

/// REMASTER World mapping (#521): the textures whose recipe says `NAME Mapping world`, by upper-case
/// stem, with their `NAME Density` (None: measure it from the meshes). Read from `motortex.cfg` in
/// the track's pack folder, then the shared one; the first file that names a texture wins.
/// Other recipe lines are motortex's and ignored here.
pub fn mapping(root: &Path, track: u32) -> std::collections::HashMap<String, Option<f32>> {
    let mut out = std::collections::HashMap::new();
    for d in [format!("remaster/textures/track{track:02}"), "remaster/textures".to_string()] {
        let Ok(b) = motor_data::fs::read(root, &format!("{d}/motortex.cfg")) else { continue };
        for (name, v) in parse_mapping(&String::from_utf8_lossy(&b)) {
            out.entry(name).or_insert(v);
        }
    }
    out
}

/// The recipe line key of a texture's night glow gain (`NAME GlowGain 3`, #852): the glow map's colour is multiplied by it
/// where it is added (shader.wgsl `emit_gain`), so a neon tube can be drawn at 8-bit full and still reach the bloom. Default 1.
pub const GLOW_GAIN_KEY: &str = "GlowGain";
/// The range of `GlowGain` (motortex's slider takes the same).
pub const GLOW_GAIN_RANGE: (f32, f32) = (0.0, 8.0);

/// REMASTER night glow gain (#852): the textures whose recipe has a `NAME GlowGain x` line, by upper-case stem. Read from
/// `motortex.cfg` like `mapping`: the track's pack folder, then the shared one; the first file that names a texture wins.
pub fn glow_gain(root: &Path, track: u32) -> std::collections::HashMap<String, f32> {
    let mut out = std::collections::HashMap::new();
    for d in [format!("remaster/textures/track{track:02}"), "remaster/textures".to_string()] {
        let Ok(b) = motor_data::fs::read(root, &format!("{d}/motortex.cfg")) else { continue };
        for (name, v) in parse_glow_gain(&String::from_utf8_lossy(&b)) {
            out.entry(name).or_insert(v);
        }
    }
    out
}

/// `NAME GlowGain x` lines of a recipe, the value clamped to `GLOW_GAIN_RANGE`; a bad number is ignored.
fn parse_glow_gain(text: &str) -> Vec<(String, f32)> {
    let mut out = std::collections::BTreeMap::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let mut w = line.split_whitespace();
        let (Some(name), Some(key), Some(value)) = (w.next(), w.next(), w.next()) else { continue };
        if key.eq_ignore_ascii_case(GLOW_GAIN_KEY) {
            if let Some(v) = value.parse::<f32>().ok().filter(|v| v.is_finite()) {
                out.insert(name.to_ascii_uppercase(), v.clamp(GLOW_GAIN_RANGE.0, GLOW_GAIN_RANGE.1));
            }
        }
    }
    out.into_iter().collect()
}

/// The recipe line keys of a texture's glass (#694, motortex forge/recipe.rs): `NAME GlassRect X0,Y0,X1,Y1` marks the
/// texture as glass (motortex writes its mask into `NAME_r.png`: roughness 0.02 on the panes), the rest tune it.
pub const GLASS_RECT_KEY: &str = "GlassRect";
/// #730 a pane as a polygon (`NAME GlassPoly X,Y X,Y X,Y ...`, motortex draws it anti-aliased into the same mask): also
/// marks the texture as glass
pub const GLASS_POLY_KEY: &str = "GlassPoly";
pub const GLASS_TINT_KEY: &str = "GlassTint";
pub const GLASS_REFLECT_KEY: &str = "GlassReflect";
pub const GLASS_SEE_KEY: &str = "GlassSee";
pub const GLASS_REACH_KEY: &str = "GlassReach";

/// REMASTER frameless glass (#694): one texture-wide frameless style (`procgen::glass::Style::frameless`) per texture
/// whose recipe has a `GlassRect` or `GlassPoly` (#730) line, its look from the `Glass*` lines. Read from `motortex.cfg` like `mapping`: the
/// track's pack folder, then the shared one; the first file that names a texture wins. Sorted by name.
pub fn glass(root: &Path, track: u32) -> Vec<crate::procgen::glass::Style> {
    let mut out: Vec<crate::procgen::glass::Style> = Vec::new();
    for d in [format!("remaster/textures/track{track:02}"), "remaster/textures".to_string()] {
        let Ok(b) = motor_data::fs::read(root, &format!("{d}/motortex.cfg")) else { continue };
        for st in parse_glass(&String::from_utf8_lossy(&b)) {
            if !out.iter().any(|o| o.name == st.name) {
                out.push(st);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The glass styles of a recipe's text (`glass`): textures with a `GlassRect` or `GlassPoly`, the `Glass*` values clamped
/// as motortex clamps them; a tuning line without a pane is ignored.
fn parse_glass(text: &str) -> Vec<crate::procgen::glass::Style> {
    use crate::procgen::glass::{Style, REACH_RANGE};
    let mut by = std::collections::BTreeMap::<String, (bool, Style)>::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let mut w = line.split_whitespace();
        let (Some(name), Some(key), Some(value)) = (w.next(), w.next(), w.next()) else { continue };
        let up = name.to_ascii_uppercase();
        let e = by.entry(up.clone()).or_insert_with(|| (false, Style::frameless(&up)));
        let num = || value.parse::<f32>().ok().filter(|v| v.is_finite());
        if key.eq_ignore_ascii_case(GLASS_RECT_KEY) || key.eq_ignore_ascii_case(GLASS_POLY_KEY) {
            e.0 = true;
        } else if key.eq_ignore_ascii_case(GLASS_TINT_KEY) {
            let c: Option<Vec<f32>> = value.split(',').map(|x| x.trim().parse::<f32>().ok()).collect();
            if let Some([r, g, b]) = c.and_then(|c| <[f32; 3]>::try_from(c).ok()) {
                e.1.tint = [r, g, b].map(|v| (v / 255.0).clamp(0.0, 1.0));
            }
        } else if key.eq_ignore_ascii_case(GLASS_REFLECT_KEY) {
            if let Some(v) = num() {
                e.1.reflect = v.clamp(0.0, 1.0);
            }
        } else if key.eq_ignore_ascii_case(GLASS_SEE_KEY) {
            if let Some(v) = num() {
                e.1.see = v.clamp(0.0, 1.0);
            }
        } else if key.eq_ignore_ascii_case(GLASS_REACH_KEY) {
            if let Some(v) = num() {
                e.1.reach = v.clamp(REACH_RANGE.0, REACH_RANGE.1);
            }
        }
    }
    by.into_values().filter(|(on, _)| *on).map(|(_, st)| st).collect()
}

/// `NAME Mapping world` / `NAME Density x` lines of a recipe; a Density without World is ignored.
fn parse_mapping(text: &str) -> Vec<(String, Option<f32>)> {
    let mut world = std::collections::BTreeMap::<String, (bool, Option<f32>)>::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let mut w = line.split_whitespace();
        let (Some(name), Some(key), Some(value)) = (w.next(), w.next(), w.next()) else { continue };
        let e = world.entry(name.to_ascii_uppercase());
        if key.eq_ignore_ascii_case(MAPPING_KEY) {
            e.or_default().0 = value.eq_ignore_ascii_case("world");
        } else if key.eq_ignore_ascii_case(DENSITY_KEY) {
            e.or_default().1 = value.parse().ok().filter(|d: &f32| d.is_finite() && *d > 0.0);
        }
    }
    world.into_iter().filter(|(_, (on, _))| *on).map(|(n, (_, d))| (n, d)).collect()
}

/// The planar projection the Remaster shader (`fs_remaster`, `world_uv`) makes for a World mapped
/// texture, in view space: u along the face's horizontal (to the right as seen from its front),
/// v down its slope; a level face uses x and z. `scale` = texels per metre / the original's size.
/// Kept here for the tests; the shader is the one that draws.
pub fn world_uv(pos: [f32; 3], n: [f32; 3], scale: [f32; 2]) -> [f32; 2] {
    let (p, n) = (glam::Vec3::from(pos), glam::Vec3::from(n).normalize());
    let h = glam::Vec3::Y.cross(n);
    let t = if h.length_squared() > 1e-6 { h.normalize() } else { glam::Vec3::X };
    let b = n.cross(t);
    [p.dot(t) * scale[0], -p.dot(b) * scale[1]]
}

/// What a scene keeps of the pack: square layers (RGBA8, `size`²) for the GPU's second array, the
/// night glow layers (`glow_size`², an array of their own, #669) and, per base texture layer, the ids
/// of its colour and normal+roughness layers in `layers` and of its glow in `glow` (-1 = the original,
/// no glow).
#[derive(Clone, Default)]
pub struct Pack {
    pub size: u32,
    pub layers: Vec<Vec<u8>>,
    /// #669 the night glow maps: flat panes from pictures of at most `GLOW_MAX` px, so a smaller array than the
    /// pack's, outside its budget
    pub glow_size: u32,
    pub glow: Vec<Vec<u8>>,
    /// #852 per glow layer, the recipe's `GlowGain` (a layer past the end, or an old pack: 1)
    pub glow_gain: Vec<f32>,
    pub map: Vec<[i32; 3]>,
    /// per base texture layer, the World mapping scale (u, v) = texels per metre / the original's
    /// width, height; [0, 0] = its own UVs (#521)
    pub world: Vec<[f32; 2]>,
    /// textures with a colour, a normal, a roughness and a night glow map
    pub counts: [usize; 4],
    pub notes: Vec<String>,
}

impl Pack {
    pub fn stats(&self) -> String {
        if self.layers.is_empty() && self.glow.is_empty() && self.notes.is_empty() {
            return String::new();
        }
        let mut s = format!("; texture pack {}px: {} colour, {} normal, {} roughness", self.size, self.counts[0], self.counts[1], self.counts[2]);
        if self.counts[3] > 0 {
            s.push_str(&format!(", {} night glow {}px", self.counts[3], self.glow_size));
        }
        if !self.notes.is_empty() {
            s.push_str(&format!(" ({})", self.notes.join(", ")));
        }
        s
    }
}

/// Area-average halving while the source is at least twice the target and even.
fn halve(m: &Map) -> Map {
    let (w, h) = ((m.w / 2) as usize, (m.h / 2) as usize);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let at = |dx: usize, dy: usize| m.rgba[((2 * y + dy) * m.w as usize + 2 * x + dx) * 4 + c] as u32;
                out[(y * w + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
            }
        }
    }
    Map { w: w as u32, h: h as u32, rgba: out }
}

/// Resample to `w` x `h`: box halving while it still reduces, then bilinear with the texture's
/// repeat (the road tiles).
pub fn resize(m: &Map, w: u32, h: u32) -> Map {
    if (m.w, m.h) == (w, h) {
        return Map { w, h, rgba: m.rgba.clone() };
    }
    let mut cur = Map { w: m.w, h: m.h, rgba: m.rgba.clone() };
    while cur.w >= 2 * w && cur.h >= 2 * h && cur.w.is_multiple_of(2) && cur.h.is_multiple_of(2) {
        cur = halve(&cur);
    }
    let (sw, sh) = (cur.w as i64, cur.h as i64);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as i64 {
        let fy = (y as f32 + 0.5) * sh as f32 / h as f32 - 0.5;
        let (y0, ty) = (fy.floor(), fy - fy.floor());
        for x in 0..w as i64 {
            let fx = (x as f32 + 0.5) * sw as f32 / w as f32 - 0.5;
            let (x0, tx) = (fx.floor(), fx - fx.floor());
            let tap = |dx: i64, dy: i64, c: usize| cur.rgba[((((y0 as i64 + dy).rem_euclid(sh)) * sw + (x0 as i64 + dx).rem_euclid(sw)) * 4) as usize + c] as f32;
            for c in 0..4 {
                let top = tap(0, 0, c) * (1.0 - tx) + tap(1, 0, c) * tx;
                let bot = tap(0, 1, c) * (1.0 - tx) + tap(1, 1, c) * tx;
                out[((y * w as i64 + x) * 4) as usize + c] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
            }
        }
    }
    Map { w, h, rgba: out }
}

/// The edge of the square layers for the pack's largest map: a power of two in 256..=1024,
/// halved while `layers` of them would pass `BUDGET`.
pub fn layer_size(largest: u32, layers: usize) -> u32 {
    const BUDGET: usize = 768 << 20;
    let mut s = largest.max(1).next_power_of_two().clamp(256, 1024) as usize;
    // x 4/3 for the mip chain
    while s > 256 && layers * s * s * 4 / 3 * 4 > BUDGET {
        s /= 2;
    }
    s as u32
}

/// #669 the edge of the night glow layers: the largest glow map's, a power of two in 256..`GLOW_MAX`.
/// [design choice] 1024 (#852: thin neon tubes on a 2048 px sign): the glow maps are flat panes, the largest of the other
/// maps in the 2026 pack is 512 px, so those tracks' arrays stay at 512.
pub const GLOW_MAX: u32 = 1024;
pub fn glow_size(largest: u32) -> u32 {
    largest.max(1).next_power_of_two().clamp(256, GLOW_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32, color: ::png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = ::png::Encoder::new(&mut out, w, h);
        e.set_color(color);
        e.set_depth(::png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    #[test]
    fn stem_strips_path_and_extension() {
        assert_eq!(stem("Data\\TRIROAD.IFF"), "triroad");
        assert_eq!(stem("road"), "road");
    }

    #[test]
    fn decodes_grey_and_rgb() {
        let g = decode_png(&png_bytes(2, 1, ::png::ColorType::Grayscale, &[10, 200])).unwrap();
        assert_eq!(g.rgba, [10, 10, 10, 255, 200, 200, 200, 255]);
        let c = decode_png(&png_bytes(1, 1, ::png::ColorType::Rgb, &[1, 2, 3])).unwrap();
        assert_eq!(c.rgba, [1, 2, 3, 255]);
        assert!(decode_png(b"not a png").is_none());
    }

    /// #571 an RGBA picture is the decoder's own buffer, not a copy of it: the same texels
    #[test]
    fn decodes_rgba_and_grey_alpha() {
        let px: Vec<u8> = (0..3 * 2 * 4).map(|i| (i * 11 + 5) as u8).collect();
        let m = decode_png(&png_bytes(3, 2, ::png::ColorType::Rgba, &px)).unwrap();
        assert_eq!((m.w, m.h), (3, 2));
        assert_eq!(m.rgba, px);
        let ga = decode_png(&png_bytes(2, 1, ::png::ColorType::GrayscaleAlpha, &[10, 20, 200, 30])).unwrap();
        assert_eq!(ga.rgba, [10, 10, 10, 20, 200, 200, 200, 30]);
    }

    /// #663 a night glow map alone is a material: found in the track's folder, its alpha set opaque
    #[test]
    fn finds_a_lone_night_glow_map() {
        let root = std::env::temp_dir().join(format!("motorhead-texpack-glow-{}", std::process::id()));
        let dir = root.join("remaster/textures/track02");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Front_E.png"), png_bytes(1, 1, ::png::ColorType::Rgba, &[255, 200, 120, 0])).unwrap();
        let mut notes = Vec::new();
        let m = find(&root, 2, "Data\\FRONT.IFF", &mut notes);
        let _ = std::fs::remove_dir_all(&root);
        assert!(notes.is_empty() && !m.is_empty() && m.colour.is_none() && m.normal.is_none());
        assert_eq!(m.emissive.map(|e| e.rgba), Some(vec![255, 200, 120, 255]));
        assert_eq!(find(&root, 2, "FRONT", &mut notes).layers(), 0);
    }

    #[test]
    fn resize_keeps_flat_colour_and_wraps() {
        let m = Map { w: 4, h: 4, rgba: [100, 120, 140, 255].repeat(16) };
        let up = resize(&m, 16, 16);
        assert!(up.rgba.as_chunks::<4>().0.iter().all(|p| p == &[100, 120, 140, 255]));
        let down = resize(&Map { w: 64, h: 64, rgba: [9, 9, 9, 255].repeat(64 * 64) }, 8, 8);
        assert!(down.rgba.as_chunks::<4>().0.iter().all(|p| p == &[9, 9, 9, 255]));
        // a stripe at the left edge blends with the right edge through the wrap
        let mut s = Map { w: 4, h: 1, rgba: [0, 0, 0, 255].repeat(4) };
        s.rgba[0] = 255;
        let r = resize(&s, 8, 1);
        assert!(r.rgba[7 * 4] > 0 && r.rgba[0] > r.rgba[7 * 4]);
    }

    #[test]
    fn layer_size_clamps() {
        assert_eq!(layer_size(100, 4), 256);
        assert_eq!(layer_size(600, 4), 1024);
        assert_eq!(layer_size(4096, 4), 1024);
        assert!(layer_size(1024, 400) < 1024);
    }

    #[test]
    fn glow_size_clamps() {
        assert_eq!(glow_size(0), 256);
        assert_eq!(glow_size(100), 256);
        assert_eq!(glow_size(300), 512);
        assert_eq!(glow_size(512), 512);
        assert_eq!(glow_size(1024), 1024);
        assert_eq!(glow_size(2048), 1024);
    }

    /// #694 the day glass: a texture with a `GlassRect` is a frameless style, its values clamped; tuning alone is nothing
    #[test]
    fn glass_lines() {
        let g = parse_glass("// x\nbuswin GlassRect 2,11,61,18\nBUSWIN GlassRect 2,23,61,40\nBUSWIN GlassTint 255,0,128\nBUSWIN GlassSee 2\nBUSWIN GlassReach 1 // c\nOTHER GlassSee 0.5\nLANE Mapping world\n");
        assert_eq!(g.len(), 1);
        let s = &g[0];
        assert_eq!((s.name.as_str(), s.frameless, s.grid, s.bow), ("BUSWIN", true, [1.0, 1.0], 0.0));
        assert_eq!((s.tint, s.see, s.reach, s.reflect), ([1.0, 0.0, 128.0 / 255.0], 1.0, crate::procgen::glass::REACH_RANGE.0, 0.4));
    }

    /// #730 a polygon pane alone makes a texture glass too
    #[test]
    fn glass_polygon_lines() {
        let g = parse_glass("S-GRAIL GlassPoly 6,0 12,0 13,14\nS-GRAIL GlassSee 0.5\n");
        assert_eq!(g.iter().map(|s| (s.name.as_str(), s.frameless, s.see)).collect::<Vec<_>>(), [("S-GRAIL", true, 0.5)]);
    }

    #[test]
    fn mapping_lines() {
        let r = "Colour x.jpg\nMaterialSize 4\n_brick3 Mapping World // a wall\n_BRICK3 Density 22.5\nROAD1 Density 9\nWALL Mapping world\nOLD Mapping original\n";
        let mut m = parse_mapping(r);
        m.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(m, vec![("WALL".to_string(), None), ("_BRICK3".to_string(), Some(22.5))]);
    }

    #[test]
    fn glow_gain_lines() {
        let r = "_club28 GlowGain 3 // neon\nWALL GlowGain 99\nBAD GlowGain x\nROAD1 Density 9\n";
        assert_eq!(parse_glow_gain(r), vec![("WALL".to_string(), 8.0), ("_CLUB28".to_string(), 3.0)]);
    }

    #[test]
    fn world_uv_is_level_and_unmirrored() {
        // a wall facing the viewer (+z in view space): u to the right (+x), v down (-y)
        let s = [0.5, 0.25];
        assert_eq!(world_uv([2.0, 4.0, 7.0], [0.0, 0.0, 1.0], s), [1.0, -1.0]);
        // the same wall turned 90°: still u along the wall, v from height alone
        let a = world_uv([3.0, 4.0, 2.0], [1.0, 0.0, 0.0], s);
        assert!((a[1] + 1.0).abs() < 1e-6 && (a[0] - -1.0).abs() < 1e-6, "{a:?}");
        // a level floor: x and z
        let f = world_uv([2.0, 0.0, 8.0], [0.0, 1.0, 0.0], [1.0, 1.0]);
        assert!((f[0] - 2.0).abs() < 1e-6 && (f[1].abs() - 8.0).abs() < 1e-6, "{f:?}");
    }
}
