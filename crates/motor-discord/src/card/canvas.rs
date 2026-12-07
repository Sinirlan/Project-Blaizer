//! Drawing a card (#784 phase 4): the Glass look of the game's Remaster menus in plain 2D (tiny-skia). Values are the
//! mockup's (`reference_materials/ui-overhaul/multi-overhaul/assets/glass.css`) and the game's (`menu_modern.rs`:
//! `glass_backdrop`, `glass_overlays`, `glass_card`), design px of 1280x720 times `K`.

use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, Transform,
};

use super::text::Style;

/// The card's size: 16:9, as Discord shows a big embed image.
pub const W: u32 = 1200;
pub const H: u32 = 675;
/// Design px (the game's 1280x720) to card px.
pub const K: f32 = W as f32 / 1280.0;

// menu_modern.rs colour tokens (MM:1508-1524) and multi_draw.rs:32-37
pub const G_TEXT: u32 = 0xbfe3f3;
pub const G_DIM: u32 = 0x8fb5c9;
pub const G_ORANGE: u32 = 0xff9a3c;
/// `--orange-text`: the title's code line
pub const G_ORANGE_TEXT: u32 = 0xffb26a;
pub const G_LINE: u32 = 0xbee6ff;
pub const G_S1: u32 = 0x8fd0ff;
pub const NOTE: u32 = 0x8fb5c9;
pub const NOTE_A: f32 = 0.75;
pub const GREEN: u32 = 0x7cf0a8;
pub const BAD: u32 = 0xff8a7a;
pub const WHITE: u32 = 0xffffff;
pub const PLATE: u32 = 0xaab4c2;
/// `.title`: linear-gradient(180deg, ...)
const TITLE: [(f32, u32); 5] = [(0.0, 0xffd9b0), (0.3, 0xffa04e), (0.6, 0xc4601a), (0.8, 0xff9a4a), (1.0, 0x8a3a0c)];

pub fn hex(rgb: u32, a: f32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn shaded(s: Shader<'static>) -> Paint<'static> {
    Paint { shader: s, anti_alias: true, ..Paint::default() }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_xywh(x, y, w.max(0.01), h.max(0.01)).expect("a finite rectangle")
}

/// A rounded rectangle (circle-arc corners).
pub fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    // the cubic that makes a quarter circle
    let c = r * (1.0 - 0.552_284_8);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - c, y, x + w, y + c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - c, x + w - c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + c, y + h, x, y + h - c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + c, x + c, y, x + r, y);
    pb.close();
    pb.finish().expect("a rounded rectangle")
}

pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Path {
    PathBuilder::from_oval(rect(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry)).expect("an ellipse")
}

/// How text is placed on its x.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
    Right,
}

pub struct Canvas {
    pub px: Pixmap,
    /// the ground blurred, for the glass cards' frost (`backdrop-filter: blur(12px)`)
    frost: Option<Pixmap>,
}

impl Default for Canvas {
    fn default() -> Canvas {
        Canvas::new()
    }
}

impl Canvas {
    pub fn new() -> Canvas {
        Canvas { px: Pixmap::new(W, H).expect("the card's size"), frost: None }
    }

    pub fn fill(&mut self, path: &Path, c: Color) {
        self.px.fill_path(path, &paint(c), FillRule::Winding, Transform::identity(), None);
    }

    pub fn stroke(&mut self, path: &Path, width: f32, c: Color) {
        let st = Stroke { width, ..Stroke::default() };
        self.px.stroke_path(path, &paint(c), &st, Transform::identity(), None);
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Color) {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            self.stroke(&p, width, c);
        }
    }

    /// A horizontal line fading from `c` at `x` to nothing at `x + w` (the title's rule).
    pub fn fade_line(&mut self, x: f32, y: f32, w: f32, c: u32) {
        let g = LinearGradient::new(Point::from_xy(x, y), Point::from_xy(x + w, y), vec![GradientStop::new(0.0, hex(c, 1.0)), GradientStop::new(1.0, hex(c, 0.0))], SpreadMode::Pad, Transform::identity());
        if let Some(g) = g {
            self.px.fill_rect(rect(x, y, w, 1.0), &shaded(g), Transform::identity(), None);
        }
    }

    /// A dashed rule (`.dashed`: 6 on, 4 off).
    pub fn dashes(&mut self, x: f32, y: f32, w: f32, c: Color) {
        let mut at = x;
        while at < x + w {
            let d = (x + w - at).min(6.0 * K);
            self.px.fill_rect(rect(at, y, d, 1.0), &paint(c), Transform::identity(), None);
            at += 10.0 * K;
        }
    }

    /// A disc of `c` at `a` in the middle fading to nothing at `r`.
    pub fn pool(&mut self, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
        let stops = vec![GradientStop::new(0.0, hex(c, a)), GradientStop::new(1.0, hex(c, 0.0))];
        if let Some(g) = RadialGradient::new(Point::from_xy(cx, cy), Point::from_xy(cx, cy), r, stops, SpreadMode::Pad, Transform::identity()) {
            self.px.fill_rect(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), &shaded(g), Transform::identity(), None);
        }
    }

    /// `glass_backdrop`: the navy gradient, two blue light pools, the 32 and 160 px grids and the halftone dots.
    pub fn ground(&mut self) {
        let (w, h) = (W as f32, H as f32);
        let stops = vec![GradientStop::new(0.0, Color::from_rgba(0.02, 0.03, 0.05, 1.0).unwrap()), GradientStop::new(1.0, Color::from_rgba(0.015, 0.04, 0.08, 1.0).unwrap())];
        if let Some(g) = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), stops, SpreadMode::Pad, Transform::identity()) {
            self.px.fill_rect(rect(0.0, 0.0, w, h), &shaded(g), Transform::identity(), None);
        }
        let (cx, cy) = (622.0 * K, 360.0 * K);
        self.pool(cx - 150.0, cy + 150.0, 330.0, 0x08338c, 0.40);
        self.pool(cx + 60.0, cy - 30.0, 380.0, 0x0d2440, 0.30);
        for (step, a) in [(32.0 * K, 0.05), (160.0 * K, 0.09)] {
            let c = hex(G_S1, a);
            let mut x = 0.0;
            while x < w {
                self.px.fill_rect(rect(x, 0.0, 1.0, h), &paint(c), Transform::identity(), None);
                x += step;
            }
            let mut y = 0.0;
            while y < h {
                self.px.fill_rect(rect(0.0, y, w, 1.0), &paint(c), Transform::identity(), None);
                y += step;
            }
        }
        // glass_dots: 26 px cells of 14 px dots, masked out by 230 px from the corner
        for j in 0..9 {
            for i in 0..12 {
                let (x, y) = (13.0 + 26.0 * i as f32, 13.0 + 26.0 * j as f32);
                let d = (x * x + y * y).sqrt();
                let mask = if d < 120.0 { 1.0 - 0.4 * d / 120.0 } else { (0.6 * (1.0 - (d - 120.0) / 110.0)).max(0.0) };
                if mask > 0.0 {
                    self.fill(&ellipse(x * K, y * K, 7.0 * K, 7.0 * K), hex(0x8a94a6, 0.4 * mask));
                }
            }
        }
    }

    /// `glass_overlays`: the vignette, the orange wash from the left, the title's glow and the four colour orbs.
    pub fn overlays(&mut self) {
        let (w, h) = (W as f32, H as f32);
        // the vignette: clear to 58 % of the ellipse, black .55 at its rim
        let (cx, cy) = (w * 0.5, h * 0.55);
        let stops = vec![GradientStop::new(0.0, hex(0, 0.0)), GradientStop::new(0.58, hex(0, 0.0)), GradientStop::new(1.0, hex(0, 0.55))];
        let t = Transform::from_scale(1.0, h / w * 1.1).post_translate(0.0, cy * (1.0 - h / w * 1.1));
        if let Some(g) = RadialGradient::new(Point::from_xy(cx, cy), Point::from_xy(cx, cy), w * 0.5 * 2f32.sqrt(), stops, SpreadMode::Pad, t) {
            self.px.fill_rect(rect(0.0, 0.0, w, h), &shaded(g), Transform::identity(), None);
        }
        let wash = vec![GradientStop::new(0.0, hex(0xff7828, 0.18)), GradientStop::new(1.0, hex(0xff7828, 0.0))];
        if let Some(g) = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.24 * w, 0.0), wash, SpreadMode::Pad, Transform::identity()) {
            self.px.fill_rect(rect(0.0, 0.0, 0.24 * w, h), &shaded(g), Transform::identity(), None);
        }
        // .title-wash: radial 0xff8228 .2 over (-80, -110, 560, 360)
        let (gx, gy, gw, gh) = (-80.0 * K, -110.0 * K, 560.0 * K, 360.0 * K);
        let stops = vec![GradientStop::new(0.0, hex(0xff8228, 0.2)), GradientStop::new(1.0, hex(0xff8228, 0.0))];
        let t = Transform::from_scale(1.0, gh / gw).post_translate(0.0, (gy + gh * 0.5) * (1.0 - gh / gw));
        if let Some(g) = RadialGradient::new(Point::from_xy(gx + gw * 0.5, gy + gh * 0.5), Point::from_xy(gx + gw * 0.5, gy + gh * 0.5), gw * 0.5, stops, SpreadMode::Pad, t) {
            self.px.fill_rect(rect(0.0, 0.0, gx + gw, gy + gh), &shaded(g), Transform::identity(), None);
        }
        for (x, y, size, c, a) in [(60.0, 70.0, 100.0, 0xff963c, 0.2), (1130.0, 270.0, 130.0, 0x50aaff, 0.16), (20.0, 560.0, 80.0, 0x50aaff, 0.16), (1100.0, 580.0, 70.0, 0xff963c, 0.16)] {
            self.pool((x + size * 0.5) * K, (y + size * 0.5) * K, size * 0.5 * K, c, a);
        }
    }

    /// The furniture: the corner brackets, the top ruler and the header line (`glass_furniture`).
    pub fn furniture(&mut self, header: &str) {
        let line = hex(G_LINE, 0.6);
        let (w, h) = (W as f32, H as f32);
        let b = 16.0 * K;
        let m = 8.0 * K;
        for (x, y, sx, sy) in [(m, m, 1.0, 1.0), (w - m, m, -1.0, 1.0), (m, h - m, 1.0, -1.0), (w - m, h - m, -1.0, -1.0)] {
            self.px.fill_rect(rect(x.min(x + sx * b), if sy > 0.0 { y } else { y - 2.0 }, b, 2.0), &paint(line), Transform::identity(), None);
            self.px.fill_rect(rect(if sx > 0.0 { x } else { x - 2.0 }, y.min(y + sy * b), 2.0, b), &paint(line), Transform::identity(), None);
        }
        let (rx, rw) = (500.0 * K, 440.0 * K);
        let mut x = rx;
        let mut i = 0;
        while x <= rx + rw {
            let major = i % 5 == 0;
            let c = if major { Color::from_rgba8(230, 246, 255, 217) } else { hex(G_LINE, 0.5) };
            self.px.fill_rect(rect(x, 0.0, 1.0, if major { 15.0 * K } else { 8.0 * K }), &paint(c), Transform::identity(), None);
            x += 8.0 * K;
            i += 1;
        }
        self.text(&Style::new(super::text::Face::Semi, 14.0, 2.5), header, rx, 30.0 * K, Align::Left, hex(G_DIM, 1.0));
    }

    /// A shape filled with `c`, blurred by `sigma` and moved by (dx, dy): shadows, glows, halos.
    pub fn soft(&mut self, path: &Path, sigma: f32, dx: f32, dy: f32, c: Color) {
        let b = path.bounds();
        let m = (sigma * 3.0).ceil();
        let (x0, y0) = ((b.left() - m).floor(), (b.top() - m).floor());
        let (w, h) = ((b.width() + 2.0 * m).ceil() as u32 + 1, (b.height() + 2.0 * m).ceil() as u32 + 1);
        let Some(mut layer) = Pixmap::new(w, h) else { return };
        layer.fill_path(path, &paint(c), FillRule::Winding, Transform::from_translate(-x0, -y0), None);
        blur(&mut layer, sigma);
        self.px.draw_pixmap((x0 + dx) as i32, (y0 + dy) as i32, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    /// Keep the ground as it is now, blurred, for the glass cards drawn after.
    pub fn freeze_frost(&mut self) {
        let mut f = self.px.clone();
        blur(&mut f, 12.0 * K);
        self.frost = Some(f);
    }

    /// `glass_card` (MM:1763): the drop shadow (dy 10, blur 26, black .45), the frost, a white fill .13 to .04 (a
    /// panel: .11 to .03 over rgba(6,14,28,.38)), the rim of `G_LINE` .36 and the top highlight of white .35.
    pub fn glass(&mut self, x: f32, y: f32, w: f32, h: f32, panel: bool) {
        let r = 12.0 * K;
        let body = rrect(x, y, w, h, r);
        self.soft(&body, 13.0 * K, 0.0, 10.0 * K, hex(0, 0.45));
        if let Some(f) = &self.frost {
            let mut mask = Mask::new(W, H).expect("the card's size");
            mask.fill_path(&body, FillRule::Winding, true, Transform::identity());
            self.px.draw_pixmap(0, 0, f.as_ref(), &PixmapPaint::default(), Transform::identity(), Some(&mask));
        }
        let (top, bot) = if panel {
            self.fill(&body, Color::from_rgba8(6, 14, 28, 97));
            (0.11, 0.03)
        } else {
            (0.13, 0.04)
        };
        let stops = vec![GradientStop::new(0.0, hex(WHITE, top)), GradientStop::new(1.0, hex(WHITE, bot))];
        if let Some(g) = LinearGradient::new(Point::from_xy(0.0, y), Point::from_xy(0.0, y + h), stops, SpreadMode::Pad, Transform::identity()) {
            self.px.fill_path(&body, &shaded(g), FillRule::Winding, Transform::identity(), None);
        }
        self.stroke(&rrect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, r), 1.0, hex(G_LINE, 0.36));
        self.px.fill_rect(rect(x + r, y + 1.5 * K, w - 2.0 * r, 1.0), &paint(hex(WHITE, 0.35)), Transform::identity(), None);
    }

    /// The weekly table's own row (`weekly_centre`): radius 9, `G_S1` fill .10, rim .5 and a halo of 0x50aaff .18.
    pub fn you_row(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let body = rrect(x, y, w, h, 9.0 * K);
        self.soft(&body, 7.0 * K, 0.0, 0.0, hex(0x50aaff, 0.18));
        self.fill(&body, hex(G_S1, 0.10));
        self.stroke(&rrect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 9.0 * K), 1.0, hex(G_S1, 0.5));
    }

    /// A chip (`tier_chip`): `c` at .12 inside, .6 on the rim, its text in `c`; returns its width.
    #[allow(clippy::too_many_arguments)]
    pub fn chip(&mut self, st: &Style, text: &str, x: f32, y: f32, h: f32, c: u32, align: Align) -> f32 {
        let pad = h * 0.45;
        let w = st.width(text) + 2.0 * pad;
        let x = match align {
            Align::Left => x,
            Align::Centre => x - w * 0.5,
            Align::Right => x - w,
        };
        let body = rrect(x, y, w, h, h * 0.375);
        self.fill(&body, hex(c, 0.12));
        self.stroke(&rrect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, h * 0.375), 1.0, hex(c, 0.6));
        self.text(st, text, x + pad, y + (h - st.cap()) * 0.5, Align::Left, hex(c, 1.0));
        w
    }

    /// `text` with its capitals' top at `top`; returns its width.
    pub fn text(&mut self, st: &Style, text: &str, x: f32, top: f32, align: Align, c: Color) -> f32 {
        let w = st.width(text);
        let x = match align {
            Align::Left => x,
            Align::Centre => x - w * 0.5,
            Align::Right => x - w,
        };
        if let Some(p) = st.path(text, x, top + st.cap()) {
            self.fill(&p, c);
        }
        w
    }

    /// The screen title (`glass_title`): Motorhead, skewed 14 degrees, an orange glow behind, a shadow 6 px down and the
    /// title gradient; `top` is the capitals' top. Returns its width.
    pub fn title(&mut self, st: &Style, text: &str, x: f32, top: f32) -> f32 {
        let base = top + st.cap();
        let Some(p) = st.path(text, x, base) else { return 0.0 };
        self.soft(&p, 9.0 * K, 0.0, 0.0, hex(0xff781e, 0.4));
        self.soft(&p, 6.0 * K, 0.0, 6.0 * K, hex(0, 0.6));
        let stops = TITLE.iter().map(|&(t, c)| GradientStop::new(t, hex(c, 1.0))).collect();
        if let Some(g) = LinearGradient::new(Point::from_xy(0.0, top), Point::from_xy(0.0, base), stops, SpreadMode::Pad, Transform::identity()) {
            self.px.fill_path(&p, &shaded(g), FillRule::Winding, Transform::identity(), None);
        }
        p.bounds().right() - x
    }

    /// `img` scaled to fit into (x, y, w, h), centred; returns where it went.
    pub fn image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, opacity: f32) -> Rect {
        let k = (w / img.width() as f32).min(h / img.height() as f32);
        let (iw, ih) = (img.width() as f32 * k, img.height() as f32 * k);
        let (ix, iy) = (x + (w - iw) * 0.5, y + (h - ih) * 0.5);
        let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bicubic, ..PixmapPaint::default() };
        self.px.draw_pixmap(0, 0, img.as_ref(), &paint, Transform::from_scale(k, k).post_translate(ix, iy), None);
        rect(ix, iy, iw, ih)
    }

    /// The car blurred big behind the stage, as the menus' hologram (`hologram_dial`) sits behind the cards.
    pub fn backdrop(&mut self, img: &Pixmap, cx: f32, cy: f32, w: f32) {
        let mut layer = Pixmap::new(W, H).expect("the card's size");
        let k = w / img.width() as f32;
        let (iw, ih) = (w, img.height() as f32 * k);
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
        layer.draw_pixmap(0, 0, img.as_ref(), &paint, Transform::from_scale(k, k).post_translate(cx - iw * 0.5, cy - ih * 0.5), None);
        blur(&mut layer, 10.0);
        // tinted towards the hologram's blue
        for p in layer.pixels_mut() {
            let a = p.alpha();
            // premultiplied: every channel stays at most the alpha
            let l = (p.red() as u32 + p.green() as u32 + p.blue() as u32) / 3;
            let tint = |k: u32| (l * k / 100).min(a as u32) as u8;
            *p = tiny_skia::PremultipliedColorU8::from_rgba(tint(35), tint(70), tint(115), a).unwrap_or(*p);
        }
        self.px.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint { opacity: 0.45, ..PixmapPaint::default() }, Transform::identity(), None);
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        self.px.encode_png().map_err(|e| format!("PNG: {e}"))
    }
}

/// A Gaussian-like blur of `sigma` px: three box blurs each way (premultiplied RGBA, so edges stay clean).
pub fn blur(p: &mut Pixmap, sigma: f32) {
    if sigma < 0.5 {
        return;
    }
    // three boxes of about the same variance (W3C filter effects: d = floor(s * 3 * sqrt(2 pi) / 4 + 0.5))
    let d = (sigma * 3.0 * (2.0 * std::f32::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize;
    let r = (d / 2).max(1);
    let (w, h) = (p.width() as usize, p.height() as usize);
    let data = p.data_mut();
    let mut line = vec![0u8; w.max(h) * 4];
    for _ in 0..3 {
        for y in 0..h {
            box_line(data, y * w * 4, 4, w, r, &mut line);
        }
        for x in 0..w {
            box_line(data, x * 4, w * 4, h, r, &mut line);
        }
    }
}

/// One box pass over `n` pixels from `start`, `stride` bytes apart, radius `r` (edges clamped to clear).
fn box_line(data: &mut [u8], start: usize, stride: usize, n: usize, r: usize, tmp: &mut [u8]) {
    for i in 0..n {
        tmp[i * 4..i * 4 + 4].copy_from_slice(&data[start + i * stride..start + i * stride + 4]);
    }
    let span = (2 * r + 1) as u32;
    let mut sum = [0u32; 4];
    for i in 0..=r.min(n - 1) {
        for (c, s) in sum.iter_mut().enumerate() {
            *s += tmp[i * 4 + c] as u32;
        }
    }
    for i in 0..n {
        let o = start + i * stride;
        for c in 0..4 {
            data[o + c] = ((sum[c] + span / 2) / span) as u8;
        }
        let add = i + r + 1;
        if add < n {
            for (c, s) in sum.iter_mut().enumerate() {
                *s += tmp[add * 4 + c] as u32;
            }
        }
        if i >= r {
            let sub = i - r;
            for (c, s) in sum.iter_mut().enumerate() {
                *s -= tmp[sub * 4 + c] as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_keeps_the_light_and_stays_premultiplied() {
        let mut p = Pixmap::new(40, 40).unwrap();
        p.fill_rect(rect(15.0, 15.0, 10.0, 10.0), &paint(hex(0xff8000, 1.0)), Transform::identity(), None);
        let before: u32 = p.pixels().iter().map(|c| c.alpha() as u32).sum();
        blur(&mut p, 3.0);
        let after: u32 = p.pixels().iter().map(|c| c.alpha() as u32).sum();
        assert!(before.abs_diff(after) * 50 < before, "{before} {after}");
        assert!(p.pixels().iter().all(|c| c.red() <= c.alpha() && c.green() <= c.alpha()));
        assert!(p.pixel(20, 20).unwrap().alpha() < 255 && p.pixel(13, 20).unwrap().alpha() > 0);
    }
}
