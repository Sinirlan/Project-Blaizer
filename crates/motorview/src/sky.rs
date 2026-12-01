//! REMASTER sky dome (09-remaster 9.32) [design choice]: an equirectangular HDRI (Poly Haven
//! style `.exr`, user-supplied in `<install>/remaster/sky/trackNN.exr`) drawn behind the world
//! in place of the original's flat Top/BottomColour. Decoded here, uploaded by `Gpu::load`.
//! A missing or unreadable file is not an error: the track keeps the Classic sky.
//!
//! Optional `<install>/remaster/sky/sky.cfg`, one line per track, `Key value` pairs after the name:
//! `Track06 File sunset.exr Yaw 20 Exposure -0.5 Sun off`. `File` replaces `trackNN.exr`; `Yaw` (degrees)
//! and `Exposure` (stops) add to the F11 sky dome values; `Sun off` keeps the track's own sun for the
//! light and shadows of cars and props (`SkyTune::sun`). The F11 Sky page's "save for track"
//! writes that line (`save`).
//!
//! REMASTER rain sky (#639) [design choice]: a wet race takes Goldbridge's photo (`RAIN_SKY_TRACK`, a grey storm deck) in
//! place of a sunny day photo, at the track's brightness (`RAIN_PHOTO`), lifted by `RAIN_LIGHT_STOPS` in light rain; the
//! night tracks keep their own photo. A `Track06Rain File x.exr Yaw 0 Exposure -0.5` line overrides that for the wet race
//! (its `File` defaults to Goldbridge's `track08.exr`; the F11 Sky page writes it while the race is wet). Without the rain
//! photo the dry one stays.

use std::path::{Path, PathBuf};

// Largest value kept from the file (f16 tops out at 65504; the sun disc of a clear-sky HDRI
// is far above it and would turn into inf in the mips).
motor_tune::tunable! {
    /// Largest value kept from a sky HDRI file (f16 tops out at 65504; the sun disc would turn into inf in the mips).
    /// range: 1000..65000
    /// applies: reload
    /// area: Graphics/Sky
    MAX_RADIANCE: f32 = 60000.0;
}

/// Columns of the mip level the irradiance is projected from (the sky is smooth at that size).
const SH_WIDTH: usize = 512;

// Texels brighter than this many times the upper half's median luminance are scaled down to it
// before the irradiance projection: the sun is `Globals::sun`, not ambient light.
motor_tune::tunable! {
    /// Texels brighter than this many times the upper half's median luminance are scaled down before the irradiance projection: the sun is `Globals::sun`, not ambient light.
    /// range: 1..64
    /// applies: reload
    /// area: Graphics/Sky
    SH_SUN_CLIP: f32 = 8.0;
}

// REMASTER rain sky (#639) [design choice]: the HDRI a wet race takes (module doc).
/// The track whose photo a wet race takes (Goldbridge's grey storm deck).
pub const RAIN_SKY_TRACK: u32 = 8;
/// The tracks that take `RAIN_SKY_TRACK`'s photo when wet, with its exposure (stops) there; the others (NeoCity, RuhrStadt,
/// Goldbridge: night skies) keep their own photo. RedRock is never rolled wet, but `--weather rain` can force it.
const RAIN_PHOTO: [(u32, f32); 5] = [(1, 0.0), (2, 0.0), (4, 0.0), (5, 0.0), (6, 0.0)];
motor_tune::tunable! {
    /// Rain sky photo (HDRI mode): exposure lift in light rain (stops), so a light shower is a brighter grey than the storm.
    /// range: -2..3
    /// unit: stops
    /// applies: reload
    /// area: Graphics/Sky
    RAIN_LIGHT_STOPS: f32 = 2.0;
}

pub struct Hdri {
    /// the file it was decoded from (`load_for`: whether a change of weather needs another photo)
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    /// RGBA16F, all mip levels one after the other (mip 0 first)
    pub data: Vec<u8>,
    /// azimuth of the sun in the image, in the shader's convention (`atan2(x, -z)`, radians);
    /// the dome is turned by (track sun azimuth - this) so both suns agree
    pub sun_azimuth: f32,
    /// elevation of the sun above the horizon in the image (radians); the light of cars and
    /// props takes it when `SkyTune::sun` is on, so their shadows fall away from the visible sun
    pub sun_elevation: f32,
    /// REMASTER fog colour (17-fog-rework.md): mean radiance of the ring just above the horizon
    /// (elevation 0..5 degrees), linear, before the exposure
    pub horizon: [f32; 3],
    /// REMASTER sky ambient (09-remaster 9.32): `irradiance_sh`, linear, before the exposure
    pub sh: [[f32; 3]; 9],
    /// sky.cfg: extra turn (degrees) and exposure (stops), and whether the light follows the image's sun
    pub yaw: f32,
    pub exposure: f32,
    /// `Pick::lift`: light rain's extra exposure on the rain photo (in `dome`, never saved)
    pub lift: f32,
    pub follow_sun: bool,
}

/// What the renderer keeps of an `Hdri` besides its texture.
#[derive(Clone, Copy, Debug)]
pub struct Dome {
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    /// `Hdri::horizon`
    pub horizon: [f32; 3],
    /// `Hdri::sh`
    pub sh: [[f32; 3]; 9],
    pub yaw: f32,
    pub exposure: f32,
    pub follow_sun: bool,
}

impl Hdri {
    pub fn dome(&self) -> Dome {
        Dome { sun_azimuth: self.sun_azimuth, sun_elevation: self.sun_elevation, horizon: self.horizon, sh: self.sh, yaw: self.yaw, exposure: self.exposure + self.lift, follow_sun: self.follow_sun }
    }
}

/// Does this sky.cfg line name `track` (`Track06 ...`), or with `rain` its wet race (`Track06Rain ...`)?
fn names_track(name: &str, track: u32, rain: bool) -> bool {
    let Some(rest) = name.get(..5).filter(|p| p.eq_ignore_ascii_case("track")).map(|_| &name[5..]) else { return false };
    let num = if rain {
        match rest.len().checked_sub(4).and_then(|i| rest.get(i..).filter(|s| s.eq_ignore_ascii_case("rain")).map(|_| &rest[..i])) {
            Some(n) => n,
            None => return false,
        }
    } else {
        rest
    };
    num.parse::<u32>() == Ok(track)
}

/// One track's line of sky.cfg.
struct Entry {
    file: Option<String>,
    yaw: f32,
    exposure: f32,
    follow_sun: bool,
}

/// `track`'s line of sky.cfg (with `rain` its `TrackNNRain` line), and whether there is one.
fn entry(root: &Path, track: u32, rain: bool) -> (Entry, bool) {
    let mut e = Entry { file: None, yaw: 0.0, exposure: 0.0, follow_sun: true };
    let mut found = false;
    let Ok(text) = std::fs::read_to_string(root.join("remaster/sky/sky.cfg")) else { return (e, found) };
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("");
        let mut t = line.split_whitespace();
        let Some(name) = t.next() else { continue };
        if !names_track(name, track, rain) {
            continue;
        }
        found = true;
        while let (Some(k), Some(v)) = (t.next(), t.next()) {
            match k.to_ascii_lowercase().as_str() {
                "file" => e.file = Some(v.to_string()),
                "yaw" => e.yaw = v.parse().unwrap_or(e.yaw),
                "exposure" => e.exposure = v.parse().unwrap_or(e.exposure),
                "sun" => e.follow_sun = !matches!(v.to_ascii_lowercase().as_str(), "off" | "0" | "no" | "false"),
                _ => log::warn!(target: "render", "sky.cfg: unknown key {k}"),
            }
        }
    }
    (e, found)
}

/// Write `track`'s line of `<root>/remaster/sky/sky.cfg` (with `rain` its `TrackNNRain` line; its `File` is kept, other
/// lines and comments stay as they are) and return the path.
pub fn save(root: &Path, track: u32, rain: bool, yaw: f32, exposure: f32, follow_sun: bool) -> std::io::Result<PathBuf> {
    let path = root.join("remaster/sky/sky.cfg");
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let round = |x: f32| (x * 100.0).round() / 100.0;
    let new_line = |file: Option<&str>| {
        let file = file.map_or(String::new(), |f| format!(" File {f}"));
        let sun = if follow_sun { "" } else { " Sun off" };
        let wet = if rain { "Rain" } else { "" };
        format!("Track{track:02}{wet}{file} Yaw {} Exposure {}{sun}", round(yaw), round(exposure))
    };
    let mut done = false;
    let mut lines: Vec<String> = old
        .lines()
        .map(|l| {
            let mut t = l.split("//").next().unwrap_or("").split_whitespace();
            if t.next().is_none_or(|n| !names_track(n, track, rain)) {
                return l.to_string();
            }
            let file = std::iter::from_fn(|| Some((t.next()?, t.next()?))).find(|(k, _)| k.eq_ignore_ascii_case("file")).map(|(_, v)| v);
            done = true;
            new_line(file)
        })
        .collect();
    if !done {
        lines.push(new_line(None));
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&path, lines.join("\n") + "\n")?;
    Ok(path)
}

/// Which photo a race takes and how (`pick`), before it is decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub path: PathBuf,
    pub yaw: f32,
    /// sky.cfg's (or `RAIN_PHOTO`'s) exposure, what F11 > Sky saves
    pub exposure: f32,
    /// `RAIN_LIGHT_STOPS` in light rain on the rain photo, else 0 (on top of `exposure`, never saved)
    pub lift: f32,
    pub follow_sun: bool,
}

/// The photo of a race on `track` in weather `w` (None: none is installed). Dry: `trackNN.exr` or its `TrackNN` line's.
/// Wet (#639): the tracks of `RAIN_PHOTO` take Goldbridge's photo at their exposure, the others their dry photo; a
/// `TrackNNRain` line overrides the turn, exposure and sun, and its `File` the photo. A missing rain photo = the dry one.
pub fn pick(root: &Path, track: u32, w: motor_sim::Weather) -> Option<Pick> {
    let dir = root.join("remaster/sky");
    let (dry, _) = entry(root, track, false);
    let dry_file = dry.file.clone().unwrap_or_else(|| format!("track{track:02}.exr"));
    let dry_pick = || Some(dir.join(&dry_file)).filter(|p| p.is_file()).map(|path| Pick { path, yaw: dry.yaw, exposure: dry.exposure, lift: 0.0, follow_sun: dry.follow_sun });
    if !w.wet() {
        return dry_pick();
    }
    let photo = RAIN_PHOTO.iter().find(|(t, _)| *t == track).map(|&(_, x)| x);
    let (e, line) = entry(root, track, true);
    let file = e.file.clone().unwrap_or_else(|| if photo.is_some() { format!("track{RAIN_SKY_TRACK:02}.exr") } else { dry_file.clone() });
    let path = dir.join(file);
    if !path.is_file() {
        return dry_pick();
    }
    let base = match (line, photo) {
        (true, _) => (e.yaw, e.exposure, e.follow_sun),
        (false, Some(x)) => (0.0, x, true),
        // a night track's own photo, as dry
        (false, None) => (dry.yaw, dry.exposure, dry.follow_sun),
    };
    let lift = if w == motor_sim::Weather::LightRain && photo.is_some() { RAIN_LIGHT_STOPS.get() } else { 0.0 };
    Some(Pick { path, yaw: base.0, exposure: base.1, lift, follow_sun: base.2 })
}

/// The photo `p` names, decoded (None: it does not decode, logged).
pub fn load_pick(p: &Pick) -> Option<Hdri> {
    match decode(&p.path) {
        Ok(h) => Some(Hdri { yaw: p.yaw, exposure: p.exposure, lift: p.lift, follow_sun: p.follow_sun, ..h }),
        Err(e) => {
            log::warn!(target: "render", "sky: {}: {e}", p.path.display());
            None
        }
    }
}

/// `<root>/remaster/sky/track{NN}.exr` (or its sky.cfg `File`), if it is there and decodes.
pub fn load(root: &Path, track: u32) -> Option<Hdri> {
    load_for(root, track, motor_sim::Weather::Dry)
}

/// The photo of a race on `track` in weather `w` (`pick`), decoded; a wet race whose rain photo does not decode takes the dry one.
pub fn load_for(root: &Path, track: u32, w: motor_sim::Weather) -> Option<Hdri> {
    let p = pick(root, track, w)?;
    load_pick(&p).or_else(|| if w.wet() { load(root, track) } else { None })
}

impl Hdri {
    /// The weather changed to `p` (`pick`): take its turn, exposure and sun; true when `p` is this photo (false: decode
    /// it with `load_pick`; the turn and exposure alone need no new texture).
    pub fn retune(&mut self, p: &Pick) -> bool {
        (self.yaw, self.exposure, self.lift, self.follow_sun) = (p.yaw, p.exposure, p.lift, p.follow_sun);
        self.path == p.path
    }
}

fn decode(path: &Path) -> Result<Hdri, String> {
    let img = exr::prelude::read_first_rgba_layer_from_file(
        path,
        |res, _| (res.width(), res.height(), vec![[0f32; 4]; res.width() * res.height()]),
        |(w, _, px): &mut (usize, usize, Vec<[f32; 4]>), pos, (r, g, b, a): (f32, f32, f32, f32)| px[pos.y() * *w + pos.x()] = [r, g, b, a],
    )
    .map_err(|e| e.to_string())?;
    let (w, h, mut px) = img.layer_data.channel_data.pixels;
    if w < 2 || h < 2 {
        return Err("image too small".into());
    }
    for p in &mut px {
        for c in &mut p[..3] {
            *c = if c.is_finite() { c.clamp(0.0, MAX_RADIANCE.get()) } else { 0.0 };
        }
        p[3] = 1.0;
    }
    let (sun_azimuth, sun_elevation) = sun(&px, w, h);
    let horizon = horizon(&px, w, h);
    let mip_levels = (w.max(h).ilog2() + 1).min(10);
    let mut sh = [[0.0; 3]; 9];
    let mut have_sh = false;
    let mut data = Vec::with_capacity(w * h * 8 * 4 / 3);
    let (mut lw, mut lh) = (w, h);
    let mut level = px;
    for l in 0..mip_levels {
        // the irradiance needs no more than 512 columns
        if lw <= SH_WIDTH && !have_sh {
            sh = irradiance_sh(&level, lw, lh);
            have_sh = true;
        }
        for p in &level {
            for c in p {
                data.extend_from_slice(&half::f16::from_f32(*c).to_bits().to_le_bytes());
            }
        }
        if l + 1 < mip_levels {
            (level, lw, lh) = downsample(&level, lw, lh);
        }
    }
    Ok(Hdri { width: w as u32, height: h as u32, mip_levels, data, sun_azimuth, sun_elevation, horizon, sh, yaw: 0.0, exposure: 0.0, lift: 0.0, follow_sun: true, path: path.to_path_buf() })
}

/// 2x2 box filter (the u axis wraps by itself, v is clamped).
fn downsample(src: &[[f32; 4]], w: usize, h: usize) -> (Vec<[f32; 4]>, usize, usize) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![[0f32; 4]; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let mut s = [0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = src[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                for k in 0..4 {
                    s[k] += p[k] * 0.25;
                }
            }
            out[y * nw + x] = s;
        }
    }
    (out, nw, nh)
}

/// Mean radiance of the rows from the horizon up to 5 degrees above it (the fog colour's source).
/// Texels brighter than 4x the ring's median luminance (the sun disc and its glare on a sunset
/// image) are left out, so the haze takes the sky's colour, not the sun's.
pub(crate) fn horizon(px: &[[f32; 4]], w: usize, h: usize) -> [f32; 3] {
    let rows = (h / 2).saturating_sub((h as f32 * 5.0 / 180.0).ceil() as usize)..h / 2;
    let ring = &px[rows.start * w..rows.end * w];
    let luma = |p: &[f32; 4]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let mut lumas: Vec<f32> = ring.iter().map(luma).collect();
    if lumas.is_empty() {
        return [0.5; 3];
    }
    let mid = lumas.len() / 2;
    let limit = 4.0 * *lumas.select_nth_unstable_by(mid, f32::total_cmp).1;
    let mut s = [0f64; 3];
    let mut n = 0usize;
    for p in ring.iter().filter(|p| luma(p) <= limit) {
        for k in 0..3 {
            s[k] += p[k] as f64;
        }
        n += 1;
    }
    s.map(|c| if n > 0 { (c / n as f64) as f32 } else { 0.5 })
}

/// Azimuth and elevation of the brightest region: the luminance-weighted mean direction of the
/// texels within half of the peak luminance (the sun disc, or the glow of the brightest
/// cloud or lamp).
fn sun(px: &[[f32; 4]], w: usize, h: usize) -> (f32, f32) {
    let luma = |p: &[f32; 4]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let peak = px.iter().map(luma).fold(0.0, f32::max);
    if peak <= 0.0 {
        return (0.0, std::f32::consts::FRAC_PI_4);
    }
    let (mut sx, mut sy, mut sup, mut sk) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for y in 0..h {
        // solid angle of the row
        let area = ((y as f32 + 0.5) / h as f32 * std::f32::consts::PI).sin() as f64;
        for x in 0..w {
            let l = luma(&px[y * w + x]);
            if l >= 0.5 * peak {
                let a = ((x as f32 + 0.5) / w as f32 - 0.5) * std::f32::consts::TAU;
                let k = l as f64 * area;
                sx += k * a.sin() as f64;
                sy += k * a.cos() as f64;
                sup += k * ((y as f32 + 0.5) / h as f32 * std::f32::consts::PI).cos() as f64;
                sk += k;
            }
        }
    }
    (sx.atan2(sy) as f32, (sup / sk).clamp(-1.0, 1.0).asin() as f32)
}

/// REMASTER sky ambient (09-remaster 9.32) [design choice]: the cosine-convolved irradiance of the
/// image as nine L2 spherical-harmonic terms (Ramamoorthi & Hanrahan), linear radiance, texels
/// weighted by solid angle. The cosine-lobe factors (pi, 2pi/3, pi/4) and the basis constants are
/// folded in, so with d in the image frame (x right, y up, z, the shader's `-z` forward)
///   E(d) = c0 + c1 y + c2 z + c3 x + c4 x y + c5 y z + c6 (3 z^2 - 1) + c7 x z + c8 (x^2 - y^2)
/// and a constant sky of radiance L gives E = pi L. The direction of a texel is the dome's
/// (`dome_radiance`): azimuth `a = (u - 0.5) 2pi`, polar angle `v pi`, d = (sin t sin a, cos t, -sin t cos a).
/// The sun is clipped first (`SH_SUN_CLIP`).
pub(crate) fn irradiance_sh(px: &[[f32; 4]], w: usize, h: usize) -> [[f32; 3]; 9] {
    let luma = |p: &[f32; 4]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let mut upper: Vec<f32> = px[..w * h / 2].iter().map(luma).collect();
    let mid = upper.len() / 2;
    let limit = SH_SUN_CLIP.get() * upper.select_nth_unstable_by(mid, f32::total_cmp).1.max(1e-4);
    let mut sh = [[0f64; 3]; 9];
    for y in 0..h {
        let t = (y as f32 + 0.5) / h as f32 * std::f32::consts::PI;
        let area = (t.sin() * std::f32::consts::TAU / w as f32 * std::f32::consts::PI / h as f32) as f64;
        for x in 0..w {
            let a = ((x as f32 + 0.5) / w as f32 - 0.5) * std::f32::consts::TAU;
            let (dx, dy, dz) = ((t.sin() * a.sin()) as f64, t.cos() as f64, (-t.sin() * a.cos()) as f64);
            let p = &px[y * w + x];
            let k = (limit / luma(p).max(1e-9)).min(1.0);
            let basis = [
                0.282095,
                0.488603 * dy,
                0.488603 * dz,
                0.488603 * dx,
                1.092548 * dx * dy,
                1.092548 * dy * dz,
                0.315392 * (3.0 * dz * dz - 1.0),
                1.092548 * dx * dz,
                0.546274 * (dx * dx - dy * dy),
            ];
            for (b, s) in basis.iter().zip(sh.iter_mut()) {
                for c in 0..3 {
                    s[c] += (p[c] * k) as f64 * b * area;
                }
            }
        }
    }
    // band factor * the basis constant the shader no longer has
    let pi = std::f64::consts::PI;
    let scale = [pi, 2.0 * pi / 3.0, 2.0 * pi / 3.0, 2.0 * pi / 3.0, pi / 4.0, pi / 4.0, pi / 4.0, pi / 4.0, pi / 4.0];
    let basis = [0.282095, 0.488603, 0.488603, 0.488603, 1.092548, 1.092548, 0.315392, 1.092548, 0.546274];
    std::array::from_fn(|i| sh[i].map(|c| (c * scale[i] * basis[i]) as f32))
}

/// Evaluates what `irradiance_sh` returns towards `d` (the shader's `sky_ambient` in Rust; the clouds' light from the
/// sky, `cumulus.rs`).
pub(crate) fn eval_sh(sh: &[[f32; 3]; 9], d: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = d;
    let t = [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y];
    std::array::from_fn(|c| sh.iter().zip(t).map(|(s, t)| s[c] * t).sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Vec<[f32; 4]> {
        (0..w * h).map(|i| { let c = f(i % w, i / w); [c[0], c[1], c[2], 1.0] }).collect()
    }

    #[test]
    fn sh_constant_sky_is_pi_l() {
        let sh = irradiance_sh(&image(64, 32, |_, _| [0.5, 1.0, 2.0]), 64, 32);
        for d in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            let e = eval_sh(&sh, d);
            for (e, l) in e.iter().zip([0.5, 1.0, 2.0]) {
                assert!((e - std::f32::consts::PI * l).abs() < 0.02 * l, "{d:?}: {e} vs {}", std::f32::consts::PI * l);
            }
        }
    }

    #[test]
    fn sh_bright_top_half() {
        // white above the horizon, black below: E(up) = pi, E(down) = 0, E(side) = pi / 2 (L2 rings a little)
        let sh = irradiance_sh(&image(128, 64, |_, y| if y < 32 { [1.0; 3] } else { [0.0; 3] }), 128, 64);
        let up = eval_sh(&sh, [0.0, 1.0, 0.0])[0];
        let down = eval_sh(&sh, [0.0, -1.0, 0.0])[0];
        let side = eval_sh(&sh, [1.0, 0.0, 0.0])[0];
        assert!((up - std::f32::consts::PI).abs() < 0.3 && down.abs() < 0.3 && (side - std::f32::consts::FRAC_PI_2).abs() < 0.1, "{up} {down} {side}");
    }

    #[test]
    fn sh_dome_azimuth_convention() {
        // radiance only in the half of the image around u = 0.5 (azimuth 0 = -z): it lights normals facing -z
        let sh = irradiance_sh(&image(128, 64, |x, _| if (32..96).contains(&x) { [1.0; 3] } else { [0.0; 3] }), 128, 64);
        assert!(eval_sh(&sh, [0.0, 0.0, -1.0])[0] > eval_sh(&sh, [0.0, 0.0, 1.0])[0] + 0.5);
    }

    #[test]
    fn sh_clips_the_sun() {
        let plain = image(64, 32, |_, _| [1.0; 3]);
        let mut sunny = plain.clone();
        sunny[5 * 64 + 10] = [60000.0; 4];
        let (a, b) = (irradiance_sh(&plain, 64, 32), irradiance_sh(&sunny, 64, 32));
        assert!((a[0][0] - b[0][0]).abs() < 0.05 * a[0][0], "{} vs {}", a[0][0], b[0][0]);
    }

    #[test]
    fn save_rewrites_one_line() {
        let root = std::env::temp_dir().join(format!("motorhead-sky-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("remaster/sky")).unwrap();
        std::fs::write(root.join("remaster/sky/sky.cfg"), "// my skies\nTrack02 File a.exr Yaw 1\nTrack06 File sunset.exr Yaw 20 Exposure -0.5 // old\nTrack07 Sun off\n").unwrap();
        save(&root, 6, false, 35.25, -1.5, false).unwrap();
        save(&root, 3, false, 0.0, 0.0, true).unwrap();
        let text = std::fs::read_to_string(root.join("remaster/sky/sky.cfg")).unwrap();
        assert_eq!(
            text,
            "// my skies\nTrack02 File a.exr Yaw 1\nTrack06 File sunset.exr Yaw 35.25 Exposure -1.5 Sun off\nTrack07 Sun off\nTrack03 Yaw 0 Exposure 0\n"
        );
        let e = entry(&root, 6, false).0;
        assert_eq!((e.file.as_deref(), e.yaw, e.exposure, e.follow_sun), (Some("sunset.exr"), 35.25, -1.5, false));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rain_line_is_its_own() {
        for (name, track, rain, hit) in [("Track02", 2, false, true), ("Track02Rain", 2, true, true), ("track2rain", 2, true, true), ("Track02Rain", 2, false, false), ("Track02", 2, true, false), ("Track12Rain", 2, true, false), ("Rain", 2, true, false), ("TrackRain", 2, true, false)] {
            assert_eq!(names_track(name, track, rain), hit, "{name} {track} {rain}");
        }
        let root = std::env::temp_dir().join(format!("motorhead-sky-rain-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("remaster/sky")).unwrap();
        std::fs::write(root.join("remaster/sky/sky.cfg"), "Track02 Yaw 5\nTrack02Rain File storm.exr Exposure -1\n").unwrap();
        save(&root, 2, true, 10.0, -0.5, true).unwrap();
        save(&root, 4, true, 0.0, 0.25, false).unwrap();
        let text = std::fs::read_to_string(root.join("remaster/sky/sky.cfg")).unwrap();
        assert_eq!(text, "Track02 Yaw 5\nTrack02Rain File storm.exr Yaw 10 Exposure -0.5\nTrack04Rain Yaw 0 Exposure 0.25 Sun off\n");
        assert_eq!(entry(&root, 2, false).0.yaw, 5.0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// #639: which file a wet race takes (the files only need to exist for `pick`).
    #[test]
    fn rain_pick() {
        use motor_sim::Weather::{Dry, LightRain, Rain};
        let root = std::env::temp_dir().join(format!("motorhead-sky-pick-test-{}", std::process::id()));
        let dir = root.join("remaster/sky");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["track02.exr", "track03.exr", "track04.exr"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let file = |p: Option<Pick>| p.map(|p| p.path.file_name().unwrap().to_string_lossy().into_owned());
        // no Goldbridge photo: the dry one stays
        assert_eq!(file(pick(&root, 2, Rain)), Some("track02.exr".into()));
        std::fs::write(dir.join("track08.exr"), "").unwrap();
        assert_eq!(file(pick(&root, 2, Dry)), Some("track02.exr".into()));
        assert_eq!(file(pick(&root, 2, Rain)), Some("track08.exr".into()));
        // a night track keeps its own
        assert_eq!(file(pick(&root, 3, Rain)), Some("track03.exr".into()));
        let (heavy, light) = (pick(&root, 2, Rain).unwrap(), pick(&root, 2, LightRain).unwrap());
        assert_eq!((heavy.lift, light.lift, light.exposure), (0.0, RAIN_LIGHT_STOPS.get(), heavy.exposure));
        assert_eq!(pick(&root, 3, LightRain).unwrap().lift, 0.0);
        // a rain line: its exposure, its file
        std::fs::write(dir.join("sky.cfg"), "Track04Rain Exposure -2\nTrack03Rain File track04.exr\n").unwrap();
        assert_eq!(pick(&root, 4, Rain).map(|p| (file(Some(p.clone())), p.exposure)), Some((Some("track08.exr".into()), -2.0)));
        assert_eq!(file(pick(&root, 3, Rain)), Some("track04.exr".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
