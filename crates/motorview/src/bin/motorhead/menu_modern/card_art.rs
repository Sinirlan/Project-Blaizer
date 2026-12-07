//! #784 phase 3: the Discord poster's art pack (`motorhead GAME --card-art DIR`). Each installed car as the Personal
//! screen's REMASTER preview shows it (garage studio light, three-quarter view, stock paint) and each track's Glass map
//! disc as on the Track screen, written as transparent PNGs with an `art.txt` index. The server host has no game data
//! or GPU: the art is made once on a PC with the game and copied there (re-notes/23-netcode.md "Art pack").
//!
//! Alpha [design choice]: every picture is drawn twice through the game's own paths, over black and over white, and
//! un-mixed (`matte`). Both paths blend linearly over what is below (the studio composite premultiplied, the UI
//! straight alpha plus additive glow, in gamma space), so the matte is exact; the UI pipelines' own alpha channel is
//! not coverage over a transparent target. Nothing the game draws changes.

use super::personal::{PREVIEW_ANGLE, PREVIEW_PITCH, PREVIEW_ZOOM};
use super::*;

/// The art pack's format; `art.txt` names it (the poster checks it).
pub(crate) const ART_VERSION: u32 = 1;
/// Car renders: the square the car's bounding sphere fills, before the crop (window px).
const CAR_RENDER: u32 = 1024;
/// Transparent margin kept round a car's cropped picture (px).
const CAR_MARGIN: u32 = 8;
/// Track maps: the square the disc with its arc fills (px).
const MAP_SIZE: u32 = 640;
/// Design px per half square: the map disc's arc (radius 143 + its glow) fits inside 160 round the centre.
const MAP_HALF: f32 = 160.0;
/// The design's centre (the Glass canvas maps it onto the square's centre).
const CENTRE: (f32, f32) = (640.0, 360.0);

/// One picture of the pack: its file name, size and the thing's name.
pub(crate) struct ArtFile {
    pub(crate) n: u32,
    pub(crate) file: String,
    pub(crate) size: (u32, u32),
    pub(crate) name: String,
}

impl Game {
    /// The Glass scale that maps `half` design px round `CENTRE` onto half of a square output.
    fn card_glass(size: (u32, u32), half: f32) -> (Canvas, Glass) {
        let canvas = Canvas::hud(size);
        let px = 1.0 / canvas.transform(size).0;
        let s = 240.0 / half;
        (canvas, Glass { s, cw: canvas.w, px, ox: 0.0 })
    }

    /// The car of list index `k` over `bg`: the Personal screen's preview (`preview_pose`, the DRIVER tab's angle and
    /// pitch) with its bounding sphere filling the square `size`, stock paint.
    fn card_car_draw(&mut self, gpu: &Gpu, k: usize, bg: [f64; 3], size: (u32, u32)) -> Result<Vec<u8>, String> {
        self.settings.car = k;
        let (canvas, d) = Self::card_glass(size, MAP_HALF);
        let p = self.preview_pose(size, d, CENTRE, 2.0 * MAP_HALF, (PREVIEW_ANGLE, PREVIEW_PITCH), PREVIEW_ZOOM).ok_or("no car pose")?;
        if p.cars.is_empty() {
            return Err("the garage scene has no car parts".into());
        }
        let paint = self.preview_paint(None);
        let view = &self.settings.view;
        Ok(gpu.offscreen(size.0, size.1, |g, enc, target, depth| {
            g.draw_ui(enc, target, size, canvas, &[], Some(bg), None);
            // as `Game::render` draws `Layer::Preview`: the studio frame, multisampled offscreen and composited
            let mut f = Frame::new(&p.cars, &[]);
            (f.overlay, f.cars_only, f.viewport, f.paint, f.studio) = (true, true, Some(p.viewport), Some(paint), true);
            g.draw(enc, target, depth, size, &p.cam, view, &f);
        }))
    }

    /// The map disc of track list index `t` over `bg`: the Track screen's (`MapDisc::track`: tick ring, bezel, face,
    /// arc, the lap in its sector colours, the start tick and the turns) in the middle of the square `size`.
    fn card_map_draw(&self, gpu: &Gpu, t: usize, bg: [f64; 3], size: (u32, u32)) -> Vec<u8> {
        let (canvas, d) = Self::card_glass(size, MAP_HALF);
        let mut b = Batch::sharp_text(&self.assets, canvas, 1.0);
        Self::glass_map(&mut b, d, &self.tracks[t], &MapDisc { c: CENTRE, ..MapDisc::track() }, &[]);
        let sdf = self.assets.sdf();
        gpu.offscreen(size.0, size.1, |g, enc, target, _| {
            // as the `Layer::Ui` arm of `Game::render`: the clear, the glow under the batch, the batch
            g.draw_ui(enc, target, size, canvas, &[], Some(bg), None);
            if !b.glow.is_empty() {
                g.draw_glow(enc, target, size, canvas, &b.glow, sdf);
            }
            g.draw_ui(enc, target, size, canvas, &b.verts, None, Some(sdf));
        })
    }

    /// Write the art pack into `dir`: `carNN.png` for each installed car, `trackN.png` for each track, `art.txt`.
    /// Needs REMASTER graphics with the modern menu (the caller's settings) and `garage_wait` (a headless game).
    pub(crate) fn write_card_art(&mut self, gpu: &mut Gpu, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        self.settings.custom_car_colours = false;
        // the Personal screen draws from the garage scene: built at once (`garage_wait`), uploaded by `prepare`
        self.go(Screen::Personal);
        self.update(1.0 / 60.0, &HashSet::new());
        self.prepare(gpu);
        if self.loaded != Loaded::Menu || self.menu_scene.is_none() {
            return Err("the garage scene did not load (see the log)".into());
        }
        let mut cars = Vec::new();
        for k in 0..self.cars.len() {
            let sq = (CAR_RENDER, CAR_RENDER);
            let black = self.card_car_draw(gpu, k, [0.0; 3], sq)?;
            let white = self.card_car_draw(gpu, k, [1.0; 3], sq)?;
            let (px, size) = crop(&matte(&black, &white), sq, CAR_MARGIN);
            let id = self.cars[k].id;
            let file = format!("car{id:02}.png");
            write_png(&dir.join(&file), size, &px)?;
            cars.push(ArtFile { n: id, file, size, name: self.cars[k].name.clone() });
        }
        cars.sort_by_key(|c| c.n);
        let mut tracks = Vec::new();
        for t in 0..self.tracks.len() {
            let sq = (MAP_SIZE, MAP_SIZE);
            let px = matte(&self.card_map_draw(gpu, t, [0.0; 3], sq), &self.card_map_draw(gpu, t, [1.0; 3], sq));
            let n = self.tracks[t].n;
            let file = format!("track{n}.png");
            write_png(&dir.join(&file), sq, &px)?;
            tracks.push(ArtFile { n, file, size: sq, name: self.tracks[t].name.clone() });
        }
        tracks.sort_by_key(|t| t.n);
        let index = art_index(motor_version::DISPLAY, &cars, &tracks);
        std::fs::write(dir.join("art.txt"), index).map_err(|e| format!("art.txt: {e}"))?;
        println!("wrote {} cars and {} track maps to {}", cars.len(), tracks.len(), dir.display());
        Ok(())
    }
}

/// `art.txt`: plain `Key value` lines like the game's configs. `Car N FILE WxH NAME` / `Track N FILE WxH NAME` (the
/// name is the rest of the line, the game's `CarName` / `TrackName`).
pub(crate) fn art_index(game: &str, cars: &[ArtFile], tracks: &[ArtFile]) -> String {
    let mut s = format!("ArtVersion {ART_VERSION}\nGame {game}\n");
    for (key, list) in [("Car", cars), ("Track", tracks)] {
        for a in list {
            s += &format!("{key} {} {} {}x{} {}\n", a.n, a.file, a.size.0, a.size.1, a.name);
        }
    }
    s
}

/// Straight-alpha RGBA from one picture drawn over black and over white: per pixel, white - black = (1 - alpha) in
/// each channel (the mean of the three is taken), and the black one holds the colour times alpha.
pub(crate) fn matte(black: &[u8], white: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(black.len());
    for (b, w) in black.as_chunks::<4>().0.iter().zip(white.as_chunks::<4>().0) {
        let gap = (0..3).map(|c| f32::from(w[c]) - f32::from(b[c])).sum::<f32>() / 3.0;
        let a = (1.0 - gap / 255.0).clamp(0.0, 1.0);
        let a8 = (a * 255.0).round() as u8;
        if a8 == 0 {
            out.extend_from_slice(&[0; 4]);
            continue;
        }
        let a = f32::from(a8) / 255.0;
        for &v in &b[..3] {
            out.push((f32::from(v) / a).round().min(255.0) as u8);
        }
        out.push(a8);
    }
    out
}

/// The part of `px` (`size`) that holds any coverage, with `margin` transparent px round it (within the picture).
pub(crate) fn crop(px: &[u8], size: (u32, u32), margin: u32) -> (Vec<u8>, (u32, u32)) {
    let (w, h) = size;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if px[((y * w + x) * 4 + 3) as usize] > 0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 {
        return (px.to_vec(), size);
    }
    let (x0, y0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
    let (x1, y1) = ((x1 + margin).min(w), (y1 + margin).min(h));
    let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        out.extend_from_slice(&px[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize]);
    }
    (out, (x1 - x0, y1 - y0))
}

/// A compressed RGBA PNG (the `png` crate; `motorview::png` stores its blocks uncompressed).
fn write_png(path: &Path, (w, h): (u32, u32), px: &[u8]) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    let mut enc = ::png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(::png::ColorType::Rgba);
    enc.set_depth(::png::BitDepth::Eight);
    enc.set_compression(::png::Compression::Best);
    let mut wr = enc.write_header().map_err(|e| err(&e))?;
    wr.write_image_data(px).map_err(|e| err(&e))?;
    wr.finish().map_err(|e| err(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matte_unmixes_coverage_and_colour() {
        // opaque red, half-covered white, empty, and a 25 % orange: each as drawn over black and over white
        let over = |c: [f32; 3], a: f32, bg: f32| c.map(|v| ((v * a + bg * (1.0 - a)) * 255.0).round() as u8);
        let cases = [([1.0, 0.0, 0.0], 1.0), ([1.0, 1.0, 1.0], 0.5), ([0.0, 0.0, 0.0], 0.0), ([1.0, 0.6, 0.2], 0.25)];
        let (mut black, mut white) = (Vec::new(), Vec::new());
        for (c, a) in cases {
            black.extend(over(c, a, 0.0).into_iter().chain([255]));
            white.extend(over(c, a, 1.0).into_iter().chain([255]));
        }
        let m = matte(&black, &white);
        assert_eq!(&m[0..4], &[255, 0, 0, 255]);
        assert_eq!(m[7], 128);
        assert!(m[4..7].iter().all(|&v| v >= 253), "{:?}", &m[4..8]);
        assert_eq!(&m[8..12], &[0, 0, 0, 0]);
        assert_eq!(m[15], 64);
        let orange = [255.0, 153.0, 51.0];
        assert!(m[12..15].iter().zip(orange).all(|(&v, o)| (f32::from(v) - o).abs() <= 3.0), "{:?}", &m[12..16]);
    }

    #[test]
    fn crop_keeps_coverage_and_margin() {
        let (w, h) = (10, 8);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for (x, y) in [(4, 3), (6, 4)] {
            px[((y * w + x) * 4 + 3) as usize] = 200;
        }
        let (out, size) = crop(&px, (w, h), 1);
        assert_eq!(size, (5, 4));
        assert_eq!(out.len(), 5 * 4 * 4);
        assert_eq!(out[((5 + 1) * 4 + 3) as usize], 200);
        // nothing covered: the picture as it is
        assert_eq!(crop(&[0; 16], (2, 2), 1).1, (2, 2));
    }

    #[test]
    fn index_lists_cars_and_tracks() {
        let car = ArtFile { n: 9, file: "car09.png".into(), size: (900, 400), name: "R-Build 2".into() };
        let track = ArtFile { n: 2, file: "track2.png".into(), size: (640, 640), name: "NolbyHills".into() };
        let s = art_index("0.9.0-alpha abc", &[car], &[track]);
        assert_eq!(s, "ArtVersion 1\nGame 0.9.0-alpha abc\nCar 9 car09.png 900x400 R-Build 2\nTrack 2 track2.png 640x640 NolbyHills\n");
    }
}
