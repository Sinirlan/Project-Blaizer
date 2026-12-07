//! REMASTER FPS counter piece (#545 phase 2): the original's text as a piece of the HUD layout, or the Modern Glass
//! card, mockup `reference_materials/ui-overhaul/perf-overhaul/B-scope.html` (concept B, Scope). Sizes and colours are
//! that page's CSS, in design px from the card's top left corner (a design px = 2/3 canvas px, `Glass::hud`). Classic
//! never comes here: it draws the original's overlay (`front::perf_overlay`).

use crate::front::menu_modern::{glass_panel, hex, Glass, G_DIM, G_LINE, G_ORANGE, G_S1, G_TEXT};
use crate::front::{Game, RaceState};
use crate::hud_glass::{mono, mono_width, normal_line};
use crate::hud_layout::{HudSettings, PerfStyle};
use motor_sim::Input;
use motorview::frame_stats::{graph_scale_ms, percent, spike_ms, RING};
use motorview::ui::{Batch, FontStyle, WHITE};
use motorview::ui_font::HudFont;
use motorview::ui_vector::{self as vec, Ends, Mesh, V};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// The piece's stock place: its top left on the canvas (mockup `stock: { left: 36, top: 262 }`, whole canvas px).
pub const STOCK: (f32, f32) = (24.0, 175.0);

/// The card's width, its rim included. Design choice: the CSS says 318, but there the stats column outgrows its share
/// and pushes the gauge onto the rim; 20 px more keeps the picture's inner places with the gauge inside the card.
const W: f32 = 338.0;
/// The content's left and right edge and top: the rim and the padding inside it.
const LEFT: f32 = 15.0;
const RIGHT: f32 = W - 15.0;
const TOP: f32 = 11.0;
/// The numbers' row.
const TOP_H: f32 = 58.0;
/// The FPS column's width and the input gauge's.
const FPS_W: f32 = 88.0;
const INPUTS_W: f32 = 92.0;
/// The graph: its top and size; the axis captions' top under it.
const SCOPE_Y: f32 = TOP + TOP_H + 8.0;
const SCOPE_W: f32 = RIGHT - LEFT;
const SCOPE_H: f32 = 70.0;
const AXIS_Y: f32 = SCOPE_Y + SCOPE_H + 3.0;
/// The padding and rim under the last row.
const FOOT: f32 = 11.0;
/// APPROX: the captions of 10 px and under, 600 weight in the CSS, take the bold cut: the semibold's hairlines drop
/// out of the distance-field text at 720 rows.
const SMALL: HudFont = HudFont::Glass;
/// A frame rate under this reads red.
const BAD_FPS: i32 = 30;
const BAD: u32 = 0xff8a7a;
const NAME: u32 = 0xf4fbff;
const THROTTLE: (u32, u32) = (0x7cf0a8, 0x5aff96);
const BRAKE: (u32, u32) = (0xff6a5a, 0xff503c);

/// The original's two columns as a piece (canvas px): its width, its height and the second column's offset, as at
/// 640 x 480 (W / 5 - 5, one pixel lower).
const ORIGINAL: (f32, f32) = (212.0, 37.0);
const ORIGINAL_COLUMN: f32 = 123.0;

/// The card's height, design px.
fn card_h(scope: bool) -> f32 {
    if scope { AXIS_Y + normal_line(HudFont::GlassMed, 9.0) + FOOT } else { TOP + TOP_H + FOOT }
}

/// The piece's size at 100 % in this style, canvas px.
pub fn size(h: &HudSettings) -> (f32, f32) {
    match h.perf_style {
        PerfStyle::Original => ORIGINAL,
        PerfStyle::Modern => {
            let d = Glass::hud(853.0, 1.0);
            (d.d(W), d.d(card_h(h.perf_scope)))
        }
    }
}

/// A dot's outline. The card is rebuilt and uploaded every frame it shows, and it measures the frame rate: its shapes
/// take only the points they need (`menu_modern::circle` has 96).
fn dot(c: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    let mut v = vec::arc(c, r, 0.0, TAU, 16);
    v.pop();
    v
}

/// A long polyline as one anti-aliased strip per segment: a fraction of the vertices of the layered `Mesh::stroke`.
fn trace(m: &mut Mesh, pts: &[[f32; 2]], width: f32, ends: Ends, color: [f32; 4], px: f32) {
    for s in pts.windows(2) {
        m.stroke(s, false, width, ends, color, px);
    }
}

/// Where the card draws: design px from its corner `o` (canvas px).
#[derive(Clone, Copy)]
struct At {
    d: Glass,
    o: (f32, f32),
    /// the background is off: the text carries a heavier shadow
    bare: bool,
}

impl At {
    fn x(self, v: f32) -> f32 {
        self.o.0 + self.d.d(v)
    }
    fn y(self, v: f32) -> f32 {
        self.o.1 + self.d.d(v)
    }
    fn p(self, x: f32, y: f32) -> [f32; 2] {
        [self.x(x), self.y(y)]
    }
    fn d(self, v: f32) -> f32 {
        self.d.d(v)
    }
    fn rect(self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
        vec::rounded_rect(self.x(x), self.y(y), self.d(w), self.d(h), self.d(r))
    }
    fn font(self, f: HudFont, px: f32, ls: f32, color: [f32; 4]) -> FontStyle {
        self.d.font(f, px, ls, color)
    }
    /// The cap top of a CSS line box of the font's normal height whose top is `top`.
    fn top(self, f: HudFont, px: f32, top: f32) -> f32 {
        self.d.cap_top(f, px, self.y(top), None)
    }
    /// The top of a line box of the font's normal height whose bottom is `bottom`.
    fn above(self, f: HudFont, px: f32, bottom: f32) -> f32 {
        self.top(f, px, bottom - normal_line(f, px))
    }
    /// The width of a run without the tracking after its last letter.
    fn width(self, b: &Batch, f: HudFont, s: &str, st: &FontStyle) -> f32 {
        b.font_width(f, s, st) - st.tracking
    }
    /// The shadow under a run: its drop in design px and its alpha.
    fn shade(self) -> (f32, f32) {
        if self.bare { (1.5, 0.85) } else { (1.0, 0.45) }
    }
    /// Text over its shadow; (x, y) are canvas px (the cap top). Returns the advance.
    fn text(self, b: &mut Batch, f: HudFont, s: &str, x: f32, y: f32, st: &FontStyle) -> f32 {
        let (drop, a) = self.shade();
        let dark = FontStyle { color: [0.0, 0.0, 0.0, a * st.color[3]], ..*st };
        b.font_text(f, s, x, y + self.d(drop), &dark);
        if self.bare {
            b.font_text(f, s, x + self.d(1.0), y + self.d(0.5), &FontStyle { color: [0.0, 0.0, 0.0, 0.5 * st.color[3]], ..*st });
        }
        b.font_text(f, s, x, y, st)
    }
    /// An Audiowide value in the mockup's fixed cells (`mono`), `em` = its size in design px; returns the advance.
    fn value(self, b: &mut Batch, s: &str, x: f32, y: f32, st: &FontStyle, em: f32) -> f32 {
        let (drop, a) = self.shade();
        mono(b, HudFont::Clock, s, x, y + self.d(drop), &FontStyle { color: [0.0, 0.0, 0.0, a], ..*st }, self.d(em));
        mono(b, HudFont::Clock, s, x, y, st, self.d(em))
    }
}

/// What the card reads this frame.
struct Readings {
    fps: i32,
    avg: i32,
    low: i32,
    /// the mean frame time of the last half second, ms
    ms: f32,
    /// the kept frame times, ms, oldest first
    ring: Vec<f32>,
    /// the viewed car's controls while they are the player's own
    controls: Option<Input>,
}

fn readings(r: &RaceState, edit: bool) -> Readings {
    let sampled = r.perf.sampled_fps();
    let players = r.sess.race.racers.get(r.sess.focus).is_some_and(|x| x.human);
    // the layout editor shows the gauge also with nobody at the wheel, so it can be placed
    let controls = r.controls.or(edit.then(Input::default)).filter(|_| players);
    Readings {
        fps: sampled as i32,
        avg: r.perf.afps(),
        low: r.perf.sampled_low_fps() as i32,
        ms: if sampled > 0.0 { 1000.0 / sampled } else { 0.0 },
        ring: r.perf.frame_times().map(|t| t * 1000.0).collect(),
        controls,
    }
}

/// Draw the piece with its top left at `o` (canvas px), in the settings' style.
pub fn draw(b: &mut Batch, g: &Game, r: &RaceState, d: Glass, o: (f32, f32), edit: bool) {
    let h = &g.settings.hud;
    match h.perf_style {
        PerfStyle::Original => original(b, r, o),
        PerfStyle::Modern => card(b, At { d, o, bare: !h.perf_back }, h, &readings(r, edit)),
    }
}

/// The original's text (`front::perf_overlay`, CLASSIC 0x45cb06) as one block: myfont, black at +1,+1, then white.
fn original(b: &mut Batch, r: &RaceState, (x, y): (f32, f32)) {
    let mut line = |s: String, dx: f32, dy: f32| {
        b.text(&s, x + dx + 1.0, y + dy + 1.0, 1.0, [0.0, 0.0, 0.0, 1.0]);
        b.text(&s, x + dx, y + dy, 1.0, WHITE);
    };
    line(format!("FPS: {}", r.perf.fps()), 0.0, 0.0);
    line(format!("AFPS: {}", r.perf.afps()), 0.0, 12.0);
    let players = r.sess.race.racers.get(r.sess.focus).is_some_and(|x| x.human);
    if let Some(c) = r.controls.filter(|_| players) {
        line(format!("Wheel: {}%", percent(c.steer)), ORIGINAL_COLUMN, 1.0);
        line(format!("Throttle: {}%", percent(c.throttle)), ORIGINAL_COLUMN, 13.0);
        line(format!("Brake: {}%", percent(c.brake)), ORIGINAL_COLUMN, 25.0);
    }
}

/// `.card.panel.pbx`
fn card(b: &mut Batch, a: At, h: &HudSettings, v: &Readings) {
    let controls = v.controls.filter(|_| h.perf_controls);
    let stats_right = if controls.is_some() { RIGHT - INPUTS_W - 12.0 } else { RIGHT };
    let stats_left = LEFT + FPS_W + 12.0;
    let mut m = Mesh::default();
    if !a.bare {
        glass_panel(&mut m, Glass { px: a.d.px, ..a.d }, (a.o.0, a.o.1, a.d(W), a.d(card_h(h.perf_scope))));
    }
    // the hairlines left of the stats and of the gauge
    for x in [Some(stats_left), controls.map(|_| RIGHT - INPUTS_W)].into_iter().flatten() {
        m.fill(&a.rect(x, TOP, 1.0, TOP_H, 0.0), hex(G_LINE, 0.2), 0.0);
    }
    b.mesh(&m);
    big_fps(b, a, v.fps);
    stats(b, a, v, (stats_left + 10.0, stats_right));
    if let Some(c) = controls {
        inputs(b, a, &c);
    }
    if h.perf_scope {
        scope(b, a, &v.ring);
    }
}

/// `.fps`: the numeral in chroma fringes and a glow (the speedometer's voice), "FPS" at the column's foot.
fn big_fps(b: &mut Batch, a: At, fps: i32) {
    let s = fps.to_string();
    let bad = fps < BAD_FPS;
    let mut px = 42.0;
    let mut st = a.font(HudFont::Clock, px, -1.0, hex(if bad { BAD } else { NAME }, 1.0));
    // a four digit rate shrinks into the column
    let wide = a.width(b, HudFont::Clock, &s, &st);
    if wide > a.d(FPS_W + 4.0) {
        px *= a.d(FPS_W + 4.0) / wide;
        st = a.font(HudFont::Clock, px, -1.0, st.color);
    }
    let x = a.x(LEFT - 2.0);
    let top = a.d.cap_top(HudFont::Clock, px, a.y(TOP + 2.0), Some(42.0));
    let w = a.width(b, HudFont::Clock, &s, &st);
    let (glow, left, right) = if bad {
        (hex(BRAKE.1, 0.3), [1.0, 70.0 / 255.0, 70.0 / 255.0, 0.55], [1.0, 200.0 / 255.0, 180.0 / 255.0, 0.45])
    } else {
        ([120.0 / 255.0, 200.0 / 255.0, 1.0, 0.26], [1.0, 70.0 / 255.0, 70.0 / 255.0, 0.55], [70.0 / 255.0, 200.0 / 255.0, 1.0, 0.55])
    };
    // APPROX: the 18 px text glow as a soft pad behind the run, the 0 2px 3px shadow as a dark copy (as `hud_glass::cluster`)
    let mut m = Mesh::default();
    m.soft_pad(&vec::rounded_rect(x + a.d(4.0), top + a.d(3.0), (w - a.d(8.0)).max(a.d(4.0)), st.size - a.d(6.0), a.d(8.0)), a.d(18.0), glow);
    b.mesh(&m);
    b.font_text(HudFont::Clock, &s, x, top + a.d(2.0), &FontStyle { color: [0.0, 0.0, 0.0, if a.bare { 0.9 } else { 0.6 }], ..st });
    b.font_text(HudFont::Clock, &s, x - a.d(1.0), top, &FontStyle { color: left, ..st });
    b.font_text(HudFont::Clock, &s, x + a.d(1.0), top, &FontStyle { color: right, ..st });
    b.font_text(HudFont::Clock, &s, x, top, &st);
    let cap = a.font(HudFont::GlassMed, 11.0, 1.5, hex(G_TEXT, 1.0));
    a.text(b, HudFont::GlassMed, "FPS", a.x(LEFT), a.above(HudFont::GlassMed, 11.0, TOP + TOP_H), &cap);
}

/// `.st`: AVG, 1 % LOW and the frame time, three rows between `left` and `right`.
fn stats(b: &mut Batch, a: At, v: &Readings, (left, right): (f32, f32)) {
    let cap = a.font(SMALL, 10.0, 1.5, hex(G_DIM, 1.0));
    let unit = a.font(HudFont::Glass, 10.0, 1.0, hex(G_DIM, 1.0));
    let ascent = motorview::ui_font::face(HudFont::Clock).ascender / motorview::ui_font::SRC * 13.0;
    let rows = [("AVG", v.avg.to_string(), v.avg < BAD_FPS, ""), ("1% LOW", v.low.to_string(), v.low < BAD_FPS, ""), ("FRAME", format!("{:.1}", v.ms), false, "MS")];
    for (k, (label, value, bad, u)) in rows.into_iter().enumerate() {
        // three 18 px rows with 1 px between them, centred; each row's two runs share a baseline
        let base = a.y(TOP + 1.0 + k as f32 * 19.0 + ascent);
        a.text(b, SMALL, label, a.x(left), a.d.cap_above(SMALL, 10.0, base), &cap);
        let mut end = a.x(right);
        if !u.is_empty() {
            end -= b.font_width(HudFont::Glass, u, &unit);
            a.text(b, HudFont::Glass, u, end, a.d.cap_above(HudFont::Glass, 10.0, base), &unit);
            end -= a.d(3.0);
        }
        let st = a.font(HudFont::Clock, 13.0, 0.0, hex(if bad { BAD } else { 0xffffff }, 1.0));
        let w = mono_width(&value, a.d(13.0));
        a.value(b, &value, end - w, a.d.cap_above(HudFont::Clock, 13.0, base), &st, 13.0);
    }
}

/// `.inp`: the steering arc with its value, then the brake and throttle columns.
fn inputs(b: &mut Batch, a: At, c: &Input) {
    let ix = RIGHT - INPUTS_W + 1.0;
    // the arc (`wheelArc`): a half ring, lit from the top towards the side the wheel turns
    let (cx, cy, r) = (ix + 4.0 + 26.0, TOP + 4.0 + 28.0, 24.0);
    let centre = a.p(cx, cy);
    let angle = c.steer.clamp(-1.0, 1.0) * FRAC_PI_2 - FRAC_PI_2;
    let px = a.d.px;
    let mut m = Mesh::default();
    m.stroke(&vec::arc(centre, a.d(r), PI, TAU, 24), false, a.d(4.0), Ends::Round, hex(G_LINE, 0.18), px);
    m.fill(&a.rect(cx - 0.5, cy - r - 4.0, 1.0, 8.0, 0.0), hex(0xe6f6ff, 0.7), px);
    if c.steer.abs() >= 0.005 {
        let lit = vec::arc(centre, a.d(r), -FRAC_PI_2, angle, 12);
        m.stroke(&lit, false, a.d(8.0), Ends::Round, hex(0x4aa8ff, 0.25), px);
        m.stroke(&lit, false, a.d(4.0), Ends::Round, hex(G_S1, 1.0), px);
    }
    let knob = [centre[0] + a.d(r) * angle.cos(), centre[1] + a.d(r) * angle.sin()];
    m.halo(&dot(knob, a.d(3.2)), a.d(5.0), hex(0x6fcbff, 0.6));
    m.fill(&dot(knob, a.d(3.2)), hex(NAME, 1.0), px);
    // the columns, brake left of throttle, with their letters under them
    for (x, value, (fill, glow)) in [(66.0, c.brake, BRAKE), (80.0, c.throttle, THROTTLE)] {
        m.fill(&a.rect(ix + x, TOP + 4.0, 7.0, 40.0, 3.0), if a.bare { [0.0, 0.0, 0.0, 0.45] } else { hex(G_LINE, 0.16) }, px);
        let hh = 40.0 * value.clamp(0.0, 1.0);
        if hh > 0.5 {
            let bar = a.rect(ix + x, TOP + 44.0 - hh, 7.0, hh, 3.0f32.min(hh * 0.5));
            m.halo(&a.rect(ix + x, TOP + 44.0 - hh, 7.0, hh, 0.0), a.d(5.0), hex(glow, 0.4));
            m.fill(&bar, hex(fill, 1.0), px);
        }
    }
    b.mesh(&m);
    let value = percent(c.steer).to_string();
    let st = a.font(HudFont::Clock, 11.0, 0.0, WHITE);
    let w = mono_width(&value, a.d(11.0));
    let mid = ix + 4.0 + 26.0;
    a.value(b, &value, a.x(mid) - w * 0.5, a.top(HudFont::Clock, 11.0, TOP + 34.0), &st, 11.0);
    let bottom = TOP + TOP_H + 2.0;
    let cap = a.font(SMALL, 9.0, 1.2, hex(G_DIM, 1.0));
    let w = a.width(b, SMALL, "WHEEL", &cap);
    a.text(b, SMALL, "WHEEL", a.x(mid) - w * 0.5, a.above(SMALL, 9.0, bottom), &cap);
    let letter = a.font(SMALL, 9.0, 0.0, hex(G_DIM, 1.0));
    for (s, x) in [("B", 69.5), ("T", 83.5)] {
        let w = b.font_width(SMALL, s, &letter);
        a.text(b, SMALL, s, a.x(ix + x) - w * 0.5, a.above(SMALL, 9.0, bottom), &letter);
    }
}

/// `.gb` and `.ax`: the frame times, oldest left, with the 60 and 30 FPS guides, the slow frames in orange and the
/// slowest of them tagged.
fn scope(b: &mut Batch, a: At, ring: &[f32]) {
    let px = a.d.px;
    let scale = graph_scale_ms(ring);
    // design px from the card's corner
    let y_of = |ms: f32| SCOPE_Y + SCOPE_H - (ms / scale).min(1.0) * (SCOPE_H - 1.0);
    let x_of = |i: usize| LEFT + (RING - ring.len() + i) as f32 / (RING - 1) as f32 * SCOPE_W;
    let pts: Vec<[f32; 2]> = ring.iter().enumerate().map(|(i, &ms)| a.p(x_of(i), y_of(ms))).collect();
    let limit = spike_ms(ring);
    let guides: Vec<(f32, &str)> = [(16.7, "60 FPS"), (33.3, "30 FPS")].into_iter().filter(|g| g.0 < scale).collect();
    let mut m = Mesh::default();
    let well = a.rect(LEFT, SCOPE_Y, SCOPE_W, SCOPE_H, 7.0);
    if !a.bare {
        m.fill(&well, [3.0 / 255.0, 8.0 / 255.0, 16.0 / 255.0, 0.4], px);
        m.stroke(&a.rect(LEFT + 0.5, SCOPE_Y + 0.5, SCOPE_W - 1.0, SCOPE_H - 1.0, 6.5), true, a.d.w(1.0), Ends::Round, hex(G_LINE, 0.14), px);
    }
    for &(ms, _) in &guides {
        let y = a.y(y_of(ms));
        m.dashed([a.x(LEFT), y], [a.x(RIGHT), y], a.d(4.0), a.d(3.0), a.d.w(1.0), hex(G_LINE, 0.26), px);
    }
    if pts.len() > 1 {
        // the area under the line, fading from its highest point to the foot
        let foot = a.y(SCOPE_Y + SCOPE_H);
        let high = pts.iter().map(|p| p[1]).fold(foot, f32::min);
        let tint = |y: f32| {
            let t = ((y - high) / (foot - high).max(1.0)).clamp(0.0, 1.0);
            hex(G_S1, 0.5 + (0.04 - 0.5) * t)
        };
        for s in pts.windows(2) {
            let base = m.verts.len() as u32;
            for p in [s[0], s[1], [s[1][0], foot], [s[0][0], foot]] {
                m.verts.push(V { pos: p, color: tint(p[1]) });
            }
            m.idx.extend([0, 1, 2, 0, 2, 3].map(|k| base + k));
        }
        if a.bare {
            trace(&mut m, &pts, a.d(3.5), Ends::Butt, [0.0, 0.0, 0.0, 0.45], px);
        }
        trace(&mut m, &pts, a.d(4.5), Ends::Butt, hex(0x6fcbff, 0.22), px);
        trace(&mut m, &pts, a.d(1.5), Ends::Round, hex(0xe6f6ff, 1.0), px);
        for i in (0..ring.len()).filter(|&i| ring[i] > limit) {
            let spike = [pts[i.saturating_sub(1)], pts[i], pts[(i + 1).min(pts.len() - 1)]];
            m.stroke(&spike, false, a.d(3.6), Ends::Round, hex(G_ORANGE, 0.18), px);
            m.stroke(&spike, false, a.d(1.2), Ends::Round, hex(G_ORANGE, 1.0), px);
            m.fill(&dot(pts[i], a.d(2.2)), hex(G_ORANGE, 1.0), px);
        }
    }
    b.mesh(&m);
    // `.gl`: each guide's name above it at the right
    let name = a.font(HudFont::Glass, 9.0, 1.2, hex(G_TEXT, 1.0));
    for &(ms, text) in &guides {
        let w = b.font_width(HudFont::Glass, text, &name);
        a.text(b, HudFont::Glass, text, a.x(RIGHT - 6.0) - w, a.above(HudFont::Glass, 9.0, y_of(ms) - 1.0), &name);
    }
    // `.sc`
    let dim = FontStyle { color: hex(G_DIM, 1.0), ..name };
    let top = a.top(HudFont::Glass, 9.0, SCOPE_Y + 3.0);
    let mut x = a.x(LEFT + 6.0);
    x += a.text(b, HudFont::Glass, "SCALE ", x, top, &dim);
    let shown = if scale < 34.0 { format!("{scale:.1}") } else { format!("{scale:.0}") };
    x += a.text(b, HudFont::Glass, &shown, x, top, &name);
    a.text(b, HudFont::Glass, " MS", x, top, &dim);
    // `.tagms`: the slowest of the slow frames, above its peak
    let worst = (0..ring.len()).filter(|&i| ring[i] > limit).max_by(|&i, &j| ring[i].total_cmp(&ring[j]));
    if let Some(i) = worst {
        let text = format!("{:.1} MS", ring[i]);
        let st = a.font(HudFont::Glass, 9.0, 1.0, hex(G_ORANGE, 1.0));
        let w = b.font_width(HudFont::Glass, &text, &st) + a.d(12.0);
        let cx = x_of(i).clamp(LEFT + 26.0, RIGHT - 26.0);
        let bottom = y_of(ring[i]).max(SCOPE_Y + 17.0) - 4.0;
        let (tx, ty) = (a.x(cx) - w * 0.5, a.y(bottom - 16.0));
        let pill = vec::rounded_rect(tx, ty, w, a.d(16.0), a.d(4.0));
        let mut m = Mesh::default();
        m.fill(&pill, hex(0x0a1626, 1.0), px);
        m.stroke(&pill, true, a.d.w(1.0), Ends::Round, hex(G_ORANGE, 0.6), px);
        b.mesh(&m);
        b.font_text(HudFont::Glass, &text, tx + a.d(6.0), a.d.cap_top(HudFont::Glass, 9.0, ty + a.d(1.0), Some(14.0)), &st);
    }
    // `.ax`: the span at the left, NOW and its arrow at the right
    let ax = a.font(SMALL, 9.0, 1.5, hex(G_DIM, 1.0));
    let top = a.top(SMALL, 9.0, AXIS_Y);
    a.text(b, SMALL, "240 FRAMES", a.x(LEFT), top, &ax);
    let tip = a.x(RIGHT);
    let mid = top + ax.size * 0.5;
    let mut m = Mesh::default();
    m.fill(&[[tip - a.d(5.0), mid - a.d(3.0)], [tip, mid], [tip - a.d(5.0), mid + a.d(3.0)]], hex(G_DIM, 1.0), px);
    b.mesh(&m);
    let w = a.width(b, SMALL, "NOW", &ax);
    a.text(b, SMALL, "NOW", tip - a.d(11.0) - w, top, &ax);
}
