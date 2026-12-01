//! CLASSIC (#595): new front-end art made from the install's own MENU.SPR, so an item the original never had
//! (the Single dial's Knockout) looks like the ones it had. Nothing of the game is embedded: every pixel comes
//! from the user's install at load.
//!
//! - **Labels** (`word`): the dial labels are 8-frame sprites: frame 0 dim and sharp, 1 bright and sharp, 2..7 the
//!   bright frame smeared sideways ever more (the selected label pulses through them, `Game::glow`). Their font
//!   is set with a 1 px gap between letters, so frames 0 and 1 of a new word are the original letters cut out
//!   of labels whose text is known (`SOURCES`) and joined [O pixels; frame 1 softens each letter's outer columns
//!   toward its neighbours, so there a joined letter keeps a trace of its source word's]. Frames 2..7 are not cut:
//!   the smear runs across the gaps, and joined pieces would show seams. They come from `Blur`, a horizontal filter fitted to
//!   every 8-frame label of the bank and snapped to the colours each frame uses (APPROX: the original's frames
//!   were made by hand in a paint program and dithered, no exact rule maps frame 1 to them).
//! - **Ring** (`ring_with_mirrored_notch`): the dial ring `msel` with its five notches drawn in. A sixth is one of
//!   the five mirrored about the needle's pivot (original pixels, no resampling).

use std::collections::HashMap;

use motor_data::sprpos::SprPos;

/// One RGBA image (one sprite frame), rows top down.
#[derive(Debug, Clone, PartialEq)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

impl Img {
    fn blank(w: usize, h: usize) -> Img {
        Img { w, h, rgba: vec![0; w * h * 4] }
    }

    fn opaque(&self, x: usize, y: usize) -> bool {
        self.rgba[(y * self.w + x) * 4 + 3] > 0
    }

    fn px(&self, x: usize, y: usize) -> [u8; 4] {
        let o = (y * self.w + x) * 4;
        [self.rgba[o], self.rgba[o + 1], self.rgba[o + 2], self.rgba[o + 3]]
    }

    fn set(&mut self, x: usize, y: usize, p: [u8; 4]) {
        let o = (y * self.w + x) * 4;
        self.rgba[o..o + 4].copy_from_slice(&p);
    }
}

/// The atlas sprite name of the Single dial's Knockout label (drawn like a MENU.SPR sprite, `m:tknoc:N`).
pub const KNOCKOUT: &str = "tknoc";
/// The Single dial's ring with Knockout's notch (`m:msel6:0`).
pub const SINGLE_RING: &str = "msel6";

/// CLASSIC: the Single dial's sprpos set, the ring's slot, the needle pivot's slot and the first needle stop's
/// slot (`front.rs` `SINGLE_DIAL`, 0x46a1dc) [O].
const SINGLE_SET: usize = 10;
const RING_SLOT: usize = 3;
const PIVOT_SLOT: usize = 0x1e;
const STOP_SLOT: usize = 0x18;
/// The stop whose notch is mirrored for Knockout: single race (left, ~10° above level), whose mirror image lies
/// halfway between time attack and ghost mode [D: stops 2552 / 1851, mirror 2213].
const MIRRORED_STOP: usize = 1;

/// Label sprites with known text (read off the sprites), in the order letters are taken from: the first source
/// that has a letter gives it (Knockout: k, c, u from quick race; o, t from ghost mode; n from single race). A source
/// whose letter count does not match its runs of columns (letters that touch) is skipped.
const SOURCES: [(&str, &str); 5] =
    [("tquic", "quick race"), ("tghos", "ghost mode"), ("tsing", "single race"), ("tleag", "league race"), ("tatta", "time attack")];
/// Letters that hang below the baseline (not used to find it).
const DESCENDERS: &str = "gjpqy";
/// The originals' margins around the letters, frame 0 (blur room) [O: tquic, tghos, tsing].
const LEFT: usize = 8;
const RIGHT: usize = 9;

/// The needle angle (4096ths of a turn, `front.rs` `dial_needle`: 0 points left) mirrored about the vertical:
/// the stop of a notch made by `ring_with_mirrored_notch`.
pub fn mirror_q(q: f32) -> f32 {
    (2048.0 - q).rem_euclid(4096.0)
}

/// The Single dial's extra art for the atlas: (sprite name, frames). Empty pieces are left out (the caller falls
/// back to the plain look).
pub fn single_dial(menu: &HashMap<String, Vec<Img>>, sp: &SprPos) -> Vec<(&'static str, Vec<Img>)> {
    let mut out = Vec::new();
    if let Some(frames) = word(menu, "knockout") {
        out.push((KNOCKOUT, frames));
    }
    if let Some(ring) = menu.get("msel").and_then(|f| f.first()) {
        let pivot = (sp.x(SINGLE_SET, PIVOT_SLOT) - sp.x(SINGLE_SET, RING_SLOT), sp.y(SINGLE_SET, PIVOT_SLOT) - sp.y(SINGLE_SET, RING_SLOT));
        let stop = STOP_SLOT + MIRRORED_STOP;
        let q = (sp.x(SINGLE_SET, stop) * 8 + sp.y(SINGLE_SET, stop)) as f32;
        if let Some(r) = ring_with_mirrored_notch(ring, pivot, q) {
            out.push((SINGLE_RING, vec![r]));
        }
    }
    out
}

/// The runs of opaque columns of an image (its letters, in a label's frame 0): [start, end).
fn runs(img: &Img) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for x in 0..=img.w {
        let on = x < img.w && (0..img.h).any(|y| img.opaque(x, y));
        match (on, start) {
            (true, None) => start = Some(x),
            (false, Some(s)) => {
                out.push((s, x));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// One letter of a source label: the sprite's frames, its columns [s, e) and the sprite's baseline row.
struct Glyph<'a> {
    frames: &'a [Img],
    s: usize,
    e: usize,
    base: usize,
}

/// The letters of the known labels, first source first.
fn glyphs(menu: &HashMap<String, Vec<Img>>) -> HashMap<char, Glyph<'_>> {
    let mut out = HashMap::new();
    for (name, text) in SOURCES {
        let Some(frames) = menu.get(name).filter(|f| f.len() == 8 && f.iter().all(|i| (i.w, i.h) == (f[0].w, f[0].h))) else { continue };
        let letters: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
        let cols = runs(&frames[0]);
        if cols.len() != letters.len() || cols.first().is_none_or(|c| c.0 == 0) || cols.last().is_some_and(|c| c.1 >= frames[0].w) {
            continue;
        }
        // the baseline: the lowest opaque row of the letters without descenders
        let base = letters
            .iter()
            .zip(&cols)
            .filter(|(c, _)| !DESCENDERS.contains(**c))
            .filter_map(|(_, &(s, e))| (0..frames[0].h).rev().find(|&y| (s..e).any(|x| frames[0].opaque(x, y))))
            .max();
        let Some(base) = base else { continue };
        for (&c, &(s, e)) in letters.iter().zip(&cols) {
            out.entry(c).or_insert(Glyph { frames, s, e, base });
        }
    }
    out
}

/// The 8 frames of a label spelling `text` (lower case letters and spaces) in the labels' font, or `None` when a
/// letter is not in the known labels or the bank's labels do not fit the blur model.
pub fn word(menu: &HashMap<String, Vec<Img>>, text: &str) -> Option<Vec<Img>> {
    let blur = Blur::fit(menu.iter().filter(|(n, _)| n.starts_with('t')).map(|(_, f)| f.as_slice()))?;
    let lib = glyphs(menu);
    // a word gap: the originals' space is 7 columns from letter to letter (quick race, ghost mode) [O]
    const SPACE: usize = 7;
    let mut parts: Vec<Option<&Glyph>> = Vec::new();
    for c in text.chars() {
        parts.push(if c == ' ' { None } else { Some(lib.get(&c)?) });
    }
    let used: Vec<&Glyph> = parts.iter().flatten().copied().collect();
    let base = used.iter().map(|g| g.base).max()?;
    let h = used.iter().map(|g| g.frames[0].h + base - g.base).max()?;
    // each letter brings its own right gap column, the first its left one (frame 1 is a pixel wider than frame 0)
    let width: usize = parts.iter().map(|p| p.map_or(SPACE - 1, |g| g.e - g.s + 1)).sum::<usize>() + 1;
    let w = LEFT - 1 + width + RIGHT - 1;
    let mut frames = Vec::with_capacity(8);
    for f in 0..2 {
        let mut img = Img::blank(w, h);
        let mut x = LEFT - 1;
        let mut first = true;
        for p in &parts {
            let Some(g) = p else {
                x += SPACE - 1;
                continue;
            };
            let src = &g.frames[f];
            let dy = base - g.base;
            let from = if first { g.s - 1 } else { g.s };
            for sx in from..(g.e + 1).min(src.w) {
                for sy in 0..src.h {
                    if src.opaque(sx, sy) {
                        img.set(x + sx - from, sy + dy, src.px(sx, sy));
                    }
                }
            }
            x += g.e + 1 - from;
            first = false;
        }
        frames.push(img);
    }
    for f in 2..8 {
        let img = blur.frame(&frames[1], f);
        frames.push(img);
    }
    Some(frames)
}

/// Taps on each side of a pixel the blur reads.
const TAPS: usize = 6;
const N: usize = 2 * TAPS + 2;

/// APPROX: frames 2..7 of a label from its frame 1: per frame, RGB = a linear filter over the row's luminance
/// (`TAPS` each side, plus a constant), opaque where the predicted blue clears a threshold, snapped to the nearest
/// colour that frame uses in the bank. Least squares over every 8-frame label (the mean error is 6..18 of 255
/// from frame 2 to 7, and the alpha agrees on 98..99.6 % of the pixels).
struct Blur {
    /// frames 2..7
    frames: Vec<FrameFit>,
}

/// One blur frame's fit: the filter weights (N x RGB), the alpha threshold on the predicted blue, its colours.
struct FrameFit {
    w: [[f64; 3]; N],
    thr: f64,
    pal: Vec<[u8; 3]>,
}

/// The filter's inputs at (x, y) of a frame 1: luminance at x - TAPS ..= x + TAPS (0 outside and where clear), 1.
fn features(img: &Img, y: usize, x: usize) -> [f64; N] {
    let mut v = [0.0; N];
    for (k, t) in v.iter_mut().take(N - 1).enumerate() {
        let sx = x as isize + k as isize - TAPS as isize;
        if sx >= 0 && (sx as usize) < img.w {
            let p = img.px(sx as usize, y);
            if p[3] > 0 {
                *t = (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0;
            }
        }
    }
    v[N - 1] = 1.0;
    v
}

impl Blur {
    fn fit<'a>(labels: impl Iterator<Item = &'a [Img]>) -> Option<Blur> {
        let labels: Vec<&[Img]> = labels.filter(|f| f.len() == 8 && f.iter().all(|i| (i.w, i.h) == (f[0].w, f[0].h))).collect();
        if labels.is_empty() {
            return None;
        }
        let mut xtx = [[0.0f64; N]; N];
        let mut xty = vec![[[0.0f64; 3]; N]; 6];
        let mut colours: Vec<Vec<[u8; 3]>> = vec![Vec::new(); 6];
        let mut samples = Vec::new();
        for frames in &labels {
            let one = &frames[1];
            for y in 0..one.h {
                for x in 0..one.w {
                    let v = features(one, y, x);
                    for (row, &vi) in xtx.iter_mut().zip(&v) {
                        for (x, &vj) in row.iter_mut().zip(&v) {
                            *x += vi * vj;
                        }
                    }
                    let mut opaque = [false; 6];
                    for f in 0..6 {
                        let p = frames[f + 2].px(x, y);
                        opaque[f] = p[3] > 0;
                        if p[3] > 0 {
                            colours[f].push([p[0], p[1], p[2]]);
                            for (i, &vi) in v.iter().enumerate() {
                                for c in 0..3 {
                                    xty[f][i][c] += vi * p[c] as f64;
                                }
                            }
                        }
                    }
                    samples.push((v, opaque));
                }
            }
        }
        let mut out = Vec::with_capacity(6);
        for f in 0..6 {
            let w = solve(xtx, xty[f])?;
            // the threshold on the predicted blue that agrees best with the frame's own see-through pixels
            let blue: Vec<(f64, bool)> = samples.iter().map(|(v, opaque)| (dot(v, &w, 2), opaque[f])).collect();
            let mut best = (0, 0.0);
            for t in (5..=120).step_by(5) {
                let hits = blue.iter().filter(|&&(b, o)| (b > t as f64) == o).count();
                if hits > best.0 {
                    best = (hits, t as f64);
                }
            }
            let mut pal = std::mem::take(&mut colours[f]);
            pal.sort_unstable();
            pal.dedup();
            if pal.is_empty() {
                return None;
            }
            out.push(FrameFit { w, thr: best.1, pal });
        }
        Some(Blur { frames: out })
    }

    /// Frame `f` (2..7) of a label whose frame 1 is `one`.
    fn frame(&self, one: &Img, f: usize) -> Img {
        let FrameFit { w, thr, pal } = &self.frames[f - 2];
        let mut img = Img::blank(one.w, one.h);
        for y in 0..one.h {
            for x in 0..one.w {
                let v = features(one, y, x);
                let p = [dot(&v, w, 0), dot(&v, w, 1), dot(&v, w, 2)];
                if p[2] <= *thr {
                    continue;
                }
                let d = |c: &[u8; 3]| (0..3).map(|k| (c[k] as f64 - p[k]).powi(2)).sum::<f64>();
                let c = pal.iter().min_by(|a, b| d(a).total_cmp(&d(b))).copied().unwrap_or([0; 3]);
                img.set(x, y, [c[0], c[1], c[2], 255]);
            }
        }
        img
    }
}

fn dot(v: &[f64; N], w: &[[f64; 3]; N], c: usize) -> f64 {
    v.iter().zip(w).map(|(a, b)| a * b[c]).sum()
}

/// Solves `a x = b` for three right-hand sides (Gauss-Jordan, partial pivoting, a small ridge for the taps no
/// label reaches).
fn solve(mut a: [[f64; N]; N], mut b: [[f64; 3]; N]) -> Option<[[f64; 3]; N]> {
    for (i, row) in a.iter_mut().enumerate() {
        row[i] += 1e-6;
    }
    for col in 0..N {
        let piv = (col..N).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in 0..N {
            if r == col {
                continue;
            }
            let k = a[r][col] / a[col][col];
            if k == 0.0 {
                continue;
            }
            let (pa, pb) = (a[col], b[col]);
            for (x, p) in a[r].iter_mut().zip(pa).skip(col) {
                *x -= k * p;
            }
            for (x, p) in b[r].iter_mut().zip(pb) {
                *x -= k * p;
            }
        }
    }
    for (i, row) in b.iter_mut().enumerate() {
        for v in row.iter_mut() {
            *v /= a[i][i];
        }
    }
    Some(b)
}

/// The ring with one of its notches mirrored about the vertical through `pivot` (the needle's centre, in the
/// ring's pixels): the notch nearest the needle's direction at angle `q` (4096ths, `mirror_q`). The ring is the
/// image's largest 8-connected blob, the notches the others. `None` when no notch is found or its mirror falls
/// outside the image.
pub fn ring_with_mirrored_notch(ring: &Img, pivot: (i32, i32), q: f32) -> Option<Img> {
    let (w, h) = (ring.w, ring.h);
    let mut label = vec![0usize; w * h];
    let mut blobs: Vec<Vec<(usize, usize)>> = Vec::new();
    for y0 in 0..h {
        for x0 in 0..w {
            if !ring.opaque(x0, y0) || label[y0 * w + x0] != 0 {
                continue;
            }
            let id = blobs.len() + 1;
            let mut blob = Vec::new();
            let mut stack = vec![(x0, y0)];
            label[y0 * w + x0] = id;
            while let Some((x, y)) = stack.pop() {
                blob.push((x, y));
                for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, ny) = (x as isize + dx, y as isize + dy);
                    if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                        continue;
                    }
                    let (nx, ny) = (nx as usize, ny as usize);
                    if ring.opaque(nx, ny) && label[ny * w + nx] == 0 {
                        label[ny * w + nx] = id;
                        stack.push((nx, ny));
                    }
                }
            }
            blobs.push(blob);
        }
    }
    let biggest = (0..blobs.len()).max_by_key(|&i| blobs[i].len())?;
    // the needle's tip direction at q (`dial_needle`: x - cos, y + 0.8333 sin)
    let a = q as f64 * std::f64::consts::TAU / 4096.0;
    let dir = (-a.cos(), 0.8333 * a.sin());
    let notch = blobs
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != biggest)
        .map(|(_, b)| {
            let n = b.len() as f64;
            let cx = b.iter().map(|p| p.0 as f64 + 0.5).sum::<f64>() / n - pivot.0 as f64;
            let cy = b.iter().map(|p| p.1 as f64 + 0.5).sum::<f64>() / n - pivot.1 as f64;
            let cos = (cx * dir.0 + cy * dir.1) / (cx.hypot(cy) * dir.0.hypot(dir.1)).max(1e-9);
            (cos, b)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(cos, _)| *cos > 0.99)?
        .1;
    let mut out = ring.clone();
    for &(x, y) in notch {
        // pixel x spans [x, x + 1): its mirror about the pivot line spans [2 px - x - 1, 2 px - x)
        let mx = 2 * pivot.0 - x as i32 - 1;
        if mx < 0 || mx as usize >= w {
            return None;
        }
        out.set(mx as usize, y, ring.px(x, y));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize, on: &[(usize, usize)]) -> Img {
        let mut i = Img::blank(w, h);
        for &(x, y) in on {
            i.set(x, y, [100, 100, 200, 255]);
        }
        i
    }

    #[test]
    fn runs_split_at_clear_columns() {
        let i = img(10, 2, &[(1, 0), (2, 1), (4, 0), (7, 1), (8, 1)]);
        assert_eq!(runs(&i), vec![(1, 3), (4, 5), (7, 9)]);
    }

    #[test]
    fn mirror_q_is_the_vertical_mirror() {
        assert_eq!(mirror_q(3931.0), 2213.0);
        assert_eq!(mirror_q(1024.0), 1024.0);
    }

    #[test]
    fn notch_mirrored_about_the_pivot() {
        // a ring blob (a long bar) and a notch left of the pivot (10, 5), at angle 0 (the needle points left)
        let mut on: Vec<(usize, usize)> = (0..20).map(|x| (x, 9)).collect();
        on.extend([(2, 5), (3, 5)]);
        let r = img(20, 10, &on);
        let out = ring_with_mirrored_notch(&r, (10, 5), 0.0).expect("notch");
        assert!(out.opaque(17, 5) && out.opaque(16, 5) && out.opaque(2, 5));
        assert!(!out.opaque(15, 5) && !out.opaque(18, 5));
    }

    fn install() -> Option<HashMap<String, Vec<Img>>> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        let bytes = motor_data::fs::read(&root, "Data/MENU.SPR").ok()?;
        let bank = motor_data::spr::parse(&bytes).ok()?;
        let mut out = HashMap::new();
        for s in &bank.sprites {
            let frames: Vec<Img> = (0..s.frames).filter_map(|f| bank.rgba8(s, f)).map(|(w, h, rgba)| Img { w, h, rgba }).collect();
            out.insert(s.name.to_ascii_lowercase(), frames);
        }
        Some(out)
    }

    /// "race" forged from other labels' letters matches quick race's own "race" in the sharp frames (with the install).
    #[test]
    fn forged_word_matches_the_original_letters() {
        let Some(mut menu) = install() else { return };
        // the letters then come from ghost mode and single race
        let orig = menu.remove("tquic").expect("tquic");
        let forged = word(&menu, "race").expect("race");
        // quick race's "race" = its last four runs; the forged word starts at LEFT. Frame 0 matches exactly; frame 1
        // softens a letter's outer columns toward its neighbours, so a letter from another word may differ there
        // (`SOURCES` order: e comes from "mode", after a d), never inside
        let cols = runs(&orig[0]);
        let race = &cols[cols.len() - 4..];
        let (s, e) = (race[0].0, race[3].1);
        let edge = |x: usize| race.iter().all(|&(a, b)| x <= a || x + 1 >= b);
        for f in 0..2 {
            for y in 0..orig[f].h {
                for x in s..e {
                    let (a, b) = (orig[f].px(x, y), forged[f].px(x - s + LEFT, y));
                    assert!(a == b || (f == 1 && edge(x)), "frame {f} at ({x}, {y}): {a:?} vs {b:?}");
                }
            }
        }
        assert_eq!(forged.len(), 8);
    }

    /// The fitted blur stays close to the originals (with the install).
    #[test]
    fn blur_fits_the_labels() {
        let Some(menu) = install() else { return };
        let blur = Blur::fit(menu.iter().filter(|(n, _)| n.starts_with('t')).map(|(_, f)| f.as_slice())).expect("fit");
        let q = &menu["tquic"];
        for f in 2..8 {
            let g = blur.frame(&q[1], f);
            let (mut err, mut n, mut alpha) = (0.0, 0, 0);
            for y in 0..g.h {
                for x in 0..g.w {
                    let (a, b) = (q[f].px(x, y), g.px(x, y));
                    alpha += usize::from((a[3] > 0) == (b[3] > 0));
                    if a[3] > 0 && b[3] > 0 {
                        err += (0..3).map(|c| (a[c] as f64 - b[c] as f64).abs()).sum::<f64>() / 3.0;
                        n += 1;
                    }
                }
            }
            assert!(err / n as f64 <= 25.0, "frame {f}: mean error {}", err / n as f64);
            assert!(alpha as f64 >= 0.95 * (g.w * g.h) as f64, "frame {f}: alpha {alpha} of {}", g.w * g.h);
        }
    }
}
