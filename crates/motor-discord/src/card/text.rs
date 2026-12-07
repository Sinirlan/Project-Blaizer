//! The cards' text (#784 phase 4, our design): the game's Glass fonts (`assets/fonts`, as `ui_font.rs` uses them), each
//! string turned into one path of glyph outlines that the canvas fills, so a skew (the screen title), a gradient or a
//! blurred copy (shadow, glow) is no extra work. Sizes are CSS em sizes and letter-spacing in card px, like the mockup's
//! `glass.css`. A character missing in the face is taken from Inter (Cyrillic, Greek); one missing there too is a box.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, GlyphId, OutlineCurve};
use tiny_skia::{Path, PathBuilder, Rect};

/// The faces of the Glass menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Rajdhani Bold: values, names, times
    Bold,
    /// Rajdhani SemiBold: captions and notes
    Semi,
    /// Orbitron ExtraBold: the brand
    Brand,
    /// Motorhead: the big skewed screen title
    Title,
}

struct Faces {
    bold: FontRef<'static>,
    semi: FontRef<'static>,
    brand: FontRef<'static>,
    title: FontRef<'static>,
    fallback: FontRef<'static>,
}

fn faces() -> &'static Faces {
    static FACES: OnceLock<Faces> = OnceLock::new();
    FACES.get_or_init(|| {
        let f = |b: &'static [u8]| FontRef::try_from_slice(b).expect("a font of assets/fonts");
        Faces {
            bold: f(include_bytes!("../../../../assets/fonts/Rajdhani-Bold.ttf")),
            semi: f(include_bytes!("../../../../assets/fonts/Rajdhani-SemiBold.ttf")),
            brand: f(include_bytes!("../../../../assets/fonts/Orbitron-ExtraBold.ttf")),
            title: f(include_bytes!("../../../../assets/fonts/Motorhead.ttf")),
            fallback: f(include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf")),
        }
    })
}

impl Face {
    fn font(self) -> &'static FontRef<'static> {
        let f = faces();
        match self {
            Face::Bold => &f.bold,
            Face::Semi => &f.semi,
            Face::Brand => &f.brand,
            Face::Title => &f.title,
        }
    }
}

/// A CSS font: face, size (em, card px), letter-spacing (card px), skew (degrees, the top leans right).
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub face: Face,
    pub px: f32,
    pub ls: f32,
    pub skew: f32,
}

impl Style {
    pub const fn new(face: Face, px: f32, ls: f32) -> Style {
        Style { face, px, ls, skew: 0.0 }
    }

    pub const fn skew(self, deg: f32) -> Style {
        Style { skew: deg, ..self }
    }

    /// The height of a capital above the baseline.
    pub fn cap(&self) -> f32 {
        let font = self.face.font();
        let h = font.glyph_id('H');
        // ab_glyph keeps an outline's top in `min.y` (its bounds are y-down)
        let top = font.outline(h).map_or(font.ascent_unscaled() * 0.7, |o| o.bounds.min.y);
        top * self.px / upem(font)
    }

    /// The width of `text` as it is drawn (no spacing after the last letter).
    pub fn width(&self, text: &str) -> f32 {
        layout(self, text).1
    }

    /// `text`, cut with "…" at its end so it is at most `max` wide.
    pub fn fit(&self, text: &str, max: f32) -> String {
        if self.width(text) <= max {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        for n in (0..chars.len()).rev() {
            let s: String = chars[..n].iter().collect::<String>().trim_end().to_owned() + "\u{2026}";
            if self.width(&s) <= max {
                return s;
            }
        }
        "\u{2026}".to_owned()
    }

    /// The outlines of `text` with its first letter's origin at `x` on the baseline `base`; `None` = nothing to draw.
    pub fn path(&self, text: &str, x: f32, base: f32) -> Option<Path> {
        let (glyphs, _) = layout(self, text);
        let tan = self.skew.to_radians().tan();
        let mut pb = PathBuilder::new();
        for g in glyphs {
            let at = |p: ab_glyph::Point| (x + g.x + p.x * g.k + tan * p.y * g.k, base - p.y * g.k);
            match g.what {
                What::Glyph(font, id) => {
                    let Some(o) = font.outline(id) else { continue };
                    let mut last: Option<ab_glyph::Point> = None;
                    for c in &o.curves {
                        let (first, end) = match *c {
                            OutlineCurve::Line(a, b) => (a, b),
                            OutlineCurve::Quad(a, _, b) => (a, b),
                            OutlineCurve::Cubic(a, _, _, b) => (a, b),
                        };
                        if last != Some(first) {
                            if last.is_some() {
                                pb.close();
                            }
                            let (px, py) = at(first);
                            pb.move_to(px, py);
                        }
                        match *c {
                            OutlineCurve::Line(_, b) => {
                                let (bx, by) = at(b);
                                pb.line_to(bx, by);
                            }
                            OutlineCurve::Quad(_, c1, b) => {
                                let ((cx, cy), (bx, by)) = (at(c1), at(b));
                                pb.quad_to(cx, cy, bx, by);
                            }
                            OutlineCurve::Cubic(_, c1, c2, b) => {
                                let ((ax, ay), (cx, cy), (bx, by)) = (at(c1), at(c2), at(b));
                                pb.cubic_to(ax, ay, cx, cy, bx, by);
                            }
                        }
                        last = Some(end);
                    }
                    if last.is_some() {
                        pb.close();
                    }
                }
                What::Missing(w) => {
                    // a hollow box a cap high
                    let h = self.cap();
                    let s = (self.px * 0.08).max(1.0);
                    if let (Some(outer), Some(inner)) = (Rect::from_xywh(x + g.x, base - h, w, h), Rect::from_xywh(x + g.x + s, base - h + s, w - 2.0 * s, h - 2.0 * s)) {
                        pb.push_rect(outer);
                        // the inner square the other way round: a hole under the non-zero rule
                        pb.move_to(inner.left(), inner.top());
                        pb.line_to(inner.left(), inner.bottom());
                        pb.line_to(inner.right(), inner.bottom());
                        pb.line_to(inner.right(), inner.top());
                        pb.close();
                    }
                }
            }
        }
        pb.finish()
    }
}

fn upem(font: &FontRef<'static>) -> f32 {
    font.units_per_em().unwrap_or(1000.0)
}

enum What {
    Glyph(&'static FontRef<'static>, GlyphId),
    /// no face has it: a box this wide
    Missing(f32),
}

struct Placed {
    what: What,
    /// pen position from the text's origin
    x: f32,
    /// font units to px
    k: f32,
}

/// Glyphs and pen positions of `text`, and its width.
fn layout(st: &Style, text: &str) -> (Vec<Placed>, f32) {
    let main = st.face.font();
    let fallback = &faces().fallback;
    let mut out = Vec::new();
    let (mut pen, mut end) = (0.0f32, 0.0f32);
    let mut prev: Option<(&'static FontRef<'static>, GlyphId)> = None;
    for c in text.chars().filter(|c| !c.is_control()) {
        let id = main.glyph_id(c);
        let (what, adv, k) = if id.0 != 0 || c == ' ' {
            let k = st.px / upem(main);
            (What::Glyph(main, id), main.h_advance_unscaled(id) * k, k)
        } else if fallback.glyph_id(c).0 != 0 {
            let id = fallback.glyph_id(c);
            let k = st.px / upem(fallback);
            (What::Glyph(fallback, id), fallback.h_advance_unscaled(id) * k, k)
        } else {
            let w = st.px * 0.5;
            (What::Missing(w), w + st.px * 0.1, 0.0)
        };
        if let (Some((pf, pid)), What::Glyph(f, gid)) = (prev, &what) {
            if std::ptr::eq(pf, *f) {
                pen += f.kern_unscaled(pid, *gid) * k;
            }
        }
        prev = match what {
            What::Glyph(f, gid) => Some((f, gid)),
            What::Missing(_) => None,
        };
        out.push(Placed { what, x: pen, k });
        end = pen + adv;
        pen = end + st.ls;
    }
    (out, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_cuts_and_strange_letters() {
        let st = Style::new(Face::Bold, 24.0, 0.5);
        let (a, b) = (st.width("AB"), st.width("ABAB"));
        assert!(a > 10.0 && b > 2.0 * a - 1.0, "{a} {b}");
        assert!(st.cap() > 10.0 && st.cap() < 24.0);
        let cut = st.fit("A very long driver name indeed", 120.0);
        assert!(cut.ends_with('\u{2026}') && st.width(&cut) <= 120.0, "{cut}");
        assert_eq!(st.fit("Ann", 120.0), "Ann");
        // Cyrillic from the fallback face, CJK as boxes, controls dropped: never a panic, always a width
        for s in ["Пётр", "李小龍", "a\u{7}b", ""] {
            let w = st.width(s);
            assert!(w >= 0.0 && (s.is_empty() || st.path(s, 0.0, 30.0).is_some()), "{s}");
        }
        assert!(Style::new(Face::Title, 70.0, 0.0).skew(14.0).path("weekly", 0.0, 70.0).is_some());
    }
}
