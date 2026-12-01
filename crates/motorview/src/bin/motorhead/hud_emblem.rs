//! REMASTER podium emblem callouts (#719): the four glass panels round the hologram numeral after a 1st / 2nd / 3rd
//! finish (race time, gap, best lap; finish place, track and car), linked to it by leader lines. Design choice after
//! concept 6 of `reference_materials/ui-overhaul/trophy-overhaul/` (`hologram3d` in `assets/trophy.js`; `.glass.dark`,
//! `.h-lead`, `.h-call`, `.h-brk`), in the Race line HUD's design px. They come with the HUD's centre messages
//! (`messages`, InfoDetail) in place of the FINISHED message, not in pause or a weekly run (no places there).
//! The numeral itself is `motorview::holo_emblem`; Classic never calls this module.

use crate::front::menu_modern::{circle, glass_time, hex, Glass, G_DIM, G_ORANGE};
use crate::front::{Game, RaceState};
use crate::hud_layout::HudElem;
use motor_sim::race::Gap;
use motorview::drive::CamMode;
use motorview::holo_emblem::{self, Callout, ScreenBox};
use motorview::render::{RenderMode, SceneFrost, SCENE_FROST_RECTS};
use motorview::ui::{text_width, Batch, Canvas};
use motorview::ui_font::HudFont;
use motorview::ui_vector::{self as vec, Ends, Mesh};

/// The mockup's panel: size and corner radius, design px.
const CARD: (f32, f32) = (210.0, 62.0);
const RADIUS: f32 = 8.0;
/// The panels' distance from the numeral's side at rest; the leader line starts this far off it, or just clear of the
/// numeral as it sways (the game's wider field makes the near end grow more than the mockup's).
const FROM_NUMERAL: f32 = 70.0;
const LEAD_OFF: f32 = 12.0;
const LEAD_CLEAR: f32 = 4.0;
/// The right column's tops from the numeral's centre (the mockup's 196 / 286 / 376 with the centre at 330); the left
/// panel sits on the middle row.
const ROWS: [f32; 3] = [-134.0, -44.0, 46.0];
/// The least row step when the corner pieces squeeze the column (narrow windows), and the gap kept to them and to the
/// window's edges.
const ROW_MIN: f32 = 66.0;
const CLEAR: f32 = 8.0;
const EDGE: f32 = 16.0;
/// When each panel starts, s since the finish: race time, gap, best lap, finish (the mockup's delays).
const AT: [f32; 4] = [1.7, 1.8, 1.9, 1.75];
/// The backdrop blur behind a panel (`backdrop-filter: blur(16px)`).
const BLUR: f32 = 16.0;
/// The panels' text inset, and the two sizes of the finish panel's line.
const INSET: f32 = 14.0;
const VALUE_PX: f32 = 28.0;
const SMALL_PX: f32 = 18.0;
/// The leader lines and corner brackets' blue.
const LEAD_RGB: u32 = 0x8fd0ff;

type Rect = [f32; 4];

/// What the panels say.
#[derive(Clone, Debug)]
pub struct Info {
    /// seconds since the finish
    pub secs: f32,
    pub place: usize,
    pub of: usize,
    /// race time, ms
    pub time: u32,
    /// 1st: the lead over the 2nd (counting up until it finishes); others: the gap to the 1st
    pub gap: Option<Gap>,
    /// best lap, ms, and whether it beats your best ever lap here
    pub best: Option<u32>,
    pub pb: bool,
    pub track: String,
    pub car: String,
}

/// A panel on the canvas: its box, the leader line's ends on its row (from the numeral's side to the box; none when
/// there is no room between them) and where its animation stands.
#[derive(Clone, Copy, Debug)]
struct Panel {
    rect: Rect,
    lead: Option<[f32; 2]>,
    anim: Callout,
}

/// The panels of this frame, in `AT`'s order.
pub struct Callouts {
    info: Info,
    panels: [Panel; 4],
    d: Glass,
}

/// This frame's callouts on a HUD canvas `w` wide; `None` when they do not show (Classic render or HUD, messages off,
/// a weekly run, no podium emblem). The caller leaves them out of the pause screens and the layout editor.
pub fn callouts(g: &Game, r: &RaceState, w: f32) -> Option<Callouts> {
    let s = &g.settings;
    let on = s.view.mode == RenderMode::Remaster && s.view.modern_hud() && s.info_detail >= 1 && s.hud.shown(s.info_detail).messages && r.daily_run.is_none();
    if !on {
        return None;
    }
    let emblem = r.sess.finish_emblem_state(&r.cam)?;
    let numeral = holo_emblem::screen_box(&emblem, &r.cam, w)?;
    let race = &r.sess.race;
    let slot = r.sess.podium_slot();
    let me = &race.racers[slot];
    let order = race.standings();
    let gap = match emblem.place {
        0 => order.get(1).and_then(|&second| race.live_gap(slot, second)),
        _ => order.first().and_then(|&first| race.live_gap(first, slot)),
    };
    let track = &g.tracks[r.track].name;
    let best = me.progress.best_lap_ms;
    let info = Info {
        secs: emblem.secs,
        place: emblem.place + 1,
        of: race.racers.len(),
        time: me.progress.finished_ms?,
        gap,
        best,
        pb: !r.watching() && best.is_some_and(|ms| g.stats.tracks.get(track).and_then(|t| t.best_lap).is_none_or(|(rec, _)| ms < rec)),
        track: track.to_uppercase(),
        car: me.car.p.name.to_uppercase(),
    };
    // the corner pieces the right column must stay clear of
    let boxes = crate::hud::layout_boxes(g, r, w);
    let corner = |e: HudElem| crate::hud::elem_shown(g, r, e).then(|| boxes[e as usize]);
    let blocks = corner(HudElem::Stack).map(|[x, y, bw, bh]| {
        let share = crate::hud_glass::stack_blocks_share();
        [x + bw * (1.0 - share), y, bw * share, bh]
    });
    let d = Glass::hud(w, 1.0);
    let panels = layout(d, &numeral, finish_width(d, &info), blocks, corner(HudElem::Map));
    let panels = std::array::from_fn(|k| Panel { anim: holo_emblem::callout(info.secs, AT[k]), ..panels[k] });
    Some(Callouts { info, panels, d })
}

/// The finish panel's small run: " / 8 · ADDER MK2".
fn finish_rest(i: &Info) -> String {
    format!(" / {} \u{b7} {}", i.of, i.car)
}

/// The finish panel's width, canvas px: the mockup's, or wider for a long car name.
fn finish_width(d: Glass, i: &Info) -> f32 {
    let big = text_width(HudFont::Glass, &format!("P{}", i.place), &d.font(HudFont::Glass, VALUE_PX, 1.0, [1.0; 4]));
    let small = text_width(HudFont::Glass, &finish_rest(i), &d.font(HudFont::Glass, SMALL_PX, 1.0, [1.0; 4]));
    d.d(CARD.0).max(big + small + d.d(2.0 * INSET))
}

/// Where the panels go (canvas px) round the numeral: the mockup's places, kept in the window, the right column
/// squeezed between the `stack`'s blocks (top right) and the `map` (bottom right) where they meet.
fn layout(d: Glass, n: &ScreenBox, left_w: f32, stack: Option<Rect>, map: Option<Rect>) -> [Panel; 4] {
    let &ScreenBox { centre, half, reach } = n;
    let lead_off = (half + d.d(LEAD_OFF)).max(reach + d.d(LEAD_CLEAR));
    let (w, h) = (d.d(CARD.0), d.d(CARD.1));
    let none = Callout { lead: 0.0, dot: 0.0, card: 0.0 };
    // the right column
    let x = (centre[0] + half + d.d(FROM_NUMERAL)).min(d.cw - d.d(EDGE) - w);
    let across = |b: &Rect| b[0] < x + w && b[0] + b[2] > x;
    let mut top = centre[1] + d.d(ROWS[0]);
    if let Some(s) = stack.filter(across) {
        top = top.max(s[1] + s[3] + d.d(CLEAR));
    }
    let floor = map.filter(across).map_or(480.0 - d.d(EDGE), |m| m[1] - d.d(CLEAR));
    let step = ((floor - h - top) * 0.5).clamp(d.d(ROW_MIN), d.d(ROWS[1] - ROWS[0]));
    let right = |k: usize| {
        let y = top + step * k as f32;
        let from = centre[0] + lead_off;
        Panel { rect: [x, y, w, h], lead: (x > from).then_some([from, x]), anim: none }
    };
    // the finish panel, left of the numeral
    let lx = (centre[0] - half - d.d(FROM_NUMERAL) - left_w).max(d.d(EDGE));
    let from = centre[0] - lead_off;
    let left = Panel { rect: [lx, centre[1] + d.d(ROWS[1]), left_w, h], lead: (lx + left_w < from).then_some([from, lx + left_w]), anim: none };
    [right(0), right(1), right(2), left]
}

impl Callouts {
    /// The scene blurred behind the panels on show (`Frame::frost`), fading with them.
    pub fn frost(&self, size: (u32, u32)) -> Option<SceneFrost> {
        let (s, ox, oy) = Canvas::hud(size).transform(size);
        let d = self.d;
        let mut fr = SceneFrost { rects: Default::default(), n: 0, radius: d.d(RADIUS) * s, blur: d.d(BLUR) * s, fade: [0.0; SCENE_FROST_RECTS] };
        for p in self.panels.iter().filter(|p| p.anim.card > 0.0) {
            let [x, y, w, h] = p.rect;
            fr.rects[fr.n] = ([ox + (x + w * 0.5) * s, oy + (y + h * 0.5) * s], [w * 0.5 * s, h * 0.5 * s]);
            fr.fade[fr.n] = p.anim.card;
            fr.n += 1;
        }
        (fr.n > 0).then_some(fr)
    }

    /// The leader lines, the panels and their text.
    pub fn draw(&self, b: &mut Batch, px: f32) {
        let d = Glass { px, ..self.d };
        let i = &self.info;
        let mut m = Mesh::default();
        for p in &self.panels {
            let Some([from, to]) = p.lead else { continue };
            let y = p.rect[1] + p.rect[3] * 0.5;
            let len = d.d(p.anim.lead).min((to - from).abs());
            if len > 0.0 {
                m.stroke(&[[from, y], [from + len.copysign(to - from), y]], false, d.w(1.5), Ends::Butt, hex(LEAD_RGB, 0.8), px);
            }
            if p.anim.dot > 0.0 {
                m.fill(&circle([from, y], d.d(3.5)), hex(0xe6f6ff, p.anim.dot), px);
            }
        }
        for p in self.panels.iter().filter(|p| p.anim.card > 0.0) {
            card(&mut m, d, p.rect, p.anim.card, holo_emblem::sheen(i.secs));
        }
        b.mesh(&m);

        let captions = ["RACE TIME", if i.place == 1 { "LEAD" } else { "TO 1ST" }, "BEST LAP"];
        let values = [glass_time(i.time), gap_text(i.gap), i.best.map_or_else(|| "--".to_string(), glass_time)];
        for (k, p) in self.panels.iter().enumerate().filter(|(_, p)| p.anim.card > 0.0) {
            let (a, [x, y, ..]) = (p.anim.card, p.rect);
            let cx = x + d.d(INSET);
            let caption = captions.get(k).map_or_else(|| format!("FINISH // {}", i.track), |c| c.to_string());
            let st = d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, a));
            b.font_text(HudFont::GlassMed, &caption, cx, d.cap_top(HudFont::GlassMed, 11.0, y + d.d(11.0), Some(11.0)), &st);
            let big = d.font(HudFont::Glass, VALUE_PX, 1.0, [1.0, 1.0, 1.0, a]);
            let top = d.cap_top(HudFont::Glass, VALUE_PX, y + d.d(25.0), Some(32.0));
            match values.get(k) {
                Some(v) => {
                    let end = cx + b.font_text(HudFont::Glass, v, cx, top, &big);
                    if k == 2 && i.pb {
                        pb_tag(b, d, end + d.d(6.0), top + big.size * 0.5 - d.d(3.0), a);
                    }
                }
                None => {
                    let end = cx + b.font_text(HudFont::Glass, &format!("P{}", i.place), cx, top, &big);
                    let small = d.font(HudFont::Glass, SMALL_PX, 1.0, hex(G_DIM, a));
                    b.font_text(HudFont::Glass, &finish_rest(i), end, d.cap_above(HudFont::Glass, SMALL_PX, top + big.size), &small);
                }
            }
        }
    }
}

/// The gap panel's figure.
fn gap_text(gap: Option<Gap>) -> String {
    match gap {
        Some(Gap::Time(ms)) => crate::hud_glass::glass_gap(i64::from(ms)),
        Some(Gap::Laps(1)) => "+1 LAP".to_string(),
        Some(Gap::Laps(n)) => format!("+{n} LAPS"),
        None => "--".to_string(),
    }
}

/// The PB tag (`.pb`): a pill on the dark tag back with an orange rim, centred on `mid`.
fn pb_tag(b: &mut Batch, d: Glass, x: f32, mid: f32, a: f32) {
    let st = d.font(HudFont::Glass, 10.0, 1.5, hex(G_ORANGE, a));
    let w = text_width(HudFont::Glass, "PB", &st) + d.d(12.0);
    let pill = vec::rounded_rect(x, mid - d.d(9.0), w, d.d(18.0), d.d(7.0));
    let mut m = Mesh::default();
    m.fill(&pill, hex(0x0a1626, a), d.px);
    m.stroke(&pill, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 0.6 * a), d.px);
    b.mesh(&m);
    b.font_text(HudFont::Glass, "PB", x + d.d(6.0), d.cap_above(HudFont::Glass, 10.0, mid + st.size * 0.5), &st);
}

/// One panel at opacity `a` (`.glass.dark` and `.h-brk`): the shadow, the dark glass, the gloss across its top left, the
/// passing sheen (`at` = `holo_emblem::sheen`), the rim and the two corner brackets. APPROX: no inner bottom shade, no
/// saturation of the blur behind.
fn card(m: &mut Mesh, d: Glass, [x, y, w, h]: Rect, a: f32, at: f32) {
    let body = vec::rounded_rect(x, y, w, h, d.d(RADIUS));
    m.shadow(&body, 0.0, d.d(14.0), d.d(34.0), [0.0, 0.0, 0.0, 0.42 * a]);
    m.fill_with(&body, &|q| {
        let t = ((q[1] - y) / h).clamp(0.0, 1.0);
        let mix = |top: f32, bottom: f32| top + (bottom - top) * t;
        [mix(14.0, 4.0) / 255.0, mix(28.0, 10.0) / 255.0, mix(48.0, 22.0) / 255.0, mix(0.55, 0.62) * a]
    }, d.px);
    // CSS gradients across a box: the direction (sin, -cos) of the angle, 0..1 over the box's corners
    let gloss = Gradient::new(140.0, [x, y, w, h]);
    gloss.band(m, &body, 0.0, 0.36, 0.20 * a, 0.04 * a);
    gloss.band(m, &body, 0.36, 0.375, 0.04 * a, 0.0);
    // the sheen: a band 18 % of the card wide, 160 % of it high, moved `at` of its own widths
    let (bw, bx) = (0.18 * w, x + at * 0.18 * w);
    if bx < x + w && bx + bw > x {
        let inside = clip(&clip(&body, [1.0, 0.0], bx + bw), [-1.0, 0.0], -bx);
        let g = Gradient::new(100.0, [bx, y - 0.3 * h, bw, 1.6 * h]);
        for [(t0, a0), (t1, a1)] in [[(0.0, 0.0), (0.45, 0.14)], [(0.45, 0.14), (0.5, 0.22)], [(0.5, 0.22), (0.55, 0.14)], [(0.55, 0.14), (1.0, 0.0)]] {
            g.band(m, &inside, t0, t1, a0 * a, a1 * a);
        }
    }
    m.stroke(&body, true, d.w(1.0), Ends::Round, hex(0xbee6ff, 0.34 * a), d.px);
    let r = d.d(RADIUS);
    m.stroke(&[[x + r, y + d.d(1.5)], [x + w - r, y + d.d(1.5)]], false, d.w(1.0), Ends::Butt, [1.0, 1.0, 1.0, 0.38 * a], d.px);
    let (o, l) = (d.d(3.75), d.d(10.0));
    for (cx, cy, s) in [(x + o, y + o, 1.0), (x + w - o, y + h - o, -1.0)] {
        m.stroke(&[[cx, cy + s * l], [cx, cy], [cx + s * l, cy]], false, d.w(1.5), Ends::Butt, hex(LEAD_RGB, 0.85 * a), d.px);
    }
}

/// A CSS `linear-gradient` angle over a box: a point's position 0..1 along it.
struct Gradient {
    n: [f32; 2],
    /// `dot(n, p)` at position 0, and the length to position 1
    from: f32,
    len: f32,
}

impl Gradient {
    fn new(degrees: f32, [x, y, w, h]: Rect) -> Gradient {
        let a = degrees.to_radians();
        let n = [a.sin(), -a.cos()];
        let len = (w * n[0]).abs() + (h * n[1]).abs();
        let mid = n[0] * (x + w * 0.5) + n[1] * (y + h * 0.5);
        Gradient { n, from: mid - 0.5 * len, len }
    }

    /// The part of the convex `shape` between positions `t0` and `t1`, white fading from `a0` to `a1`.
    fn band(&self, m: &mut Mesh, shape: &[[f32; 2]], t0: f32, t1: f32, a0: f32, a1: f32) {
        let n = self.n;
        let part = clip(&clip(shape, n, self.from + t1 * self.len), [-n[0], -n[1]], -(self.from + t0 * self.len));
        m.fill_with(&part, &|q| {
            let t = (n[0] * q[0] + n[1] * q[1] - self.from) / self.len;
            [1.0, 1.0, 1.0, a0 + (a1 - a0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)]
        }, 0.0);
    }
}

/// The convex polygon `p` cut to the half plane `dot(n, q) <= c`.
fn clip(p: &[[f32; 2]], n: [f32; 2], c: f32) -> Vec<[f32; 2]> {
    let side = |q: [f32; 2]| n[0] * q[0] + n[1] * q[1] - c;
    let mut out = Vec::with_capacity(p.len() + 2);
    for (i, &a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        let (da, db) = (side(a), side(b));
        if da <= 0.0 {
            out.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// DEBUG (#719, `--shot race --emblem P[@S]`): pretend the player finished in place `place` (1..3) `secs` seconds ago and
/// cut to the goal camera: the places ahead finished before them, the next one 1.84 s after (once that time has passed),
/// and a best lap is made up if there is none yet. Only for shots.
pub fn pretend_finish(r: &mut RaceState, place: usize, secs: f32) {
    const APART_MS: u32 = 1_840;
    let slot = r.sess.podium_slot();
    let mine = (r.sess.race.clock_ms - f64::from(secs) * 1000.0).max(0.0) as u32;
    let others: Vec<usize> = r.sess.race.standings().into_iter().filter(|&i| i != slot).collect();
    for (k, &i) in others.iter().enumerate() {
        let at = if k + 1 < place { Some(mine.saturating_sub(APART_MS * (place - 1 - k) as u32)) } else { (k + 1 == place && secs * 1000.0 >= APART_MS as f32).then_some(mine + APART_MS) };
        r.sess.race.racers[i].progress.finished_ms = at;
    }
    let p = &mut r.sess.race.racers[slot].progress;
    p.finished_ms = Some(mine);
    p.best_lap_ms = p.best_lap_ms.or(Some(82_910));
    r.sess.cam = CamMode::Goal;
    r.cam = r.sess.camera();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clear(p: &Rect, b: &Rect) -> bool {
        p[0] >= b[0] + b[2] || p[0] + p[2] <= b[0] || p[1] >= b[1] + b[3] || p[1] + p[3] <= b[1]
    }

    /// 16:9: the mockup's places. 4:3: the panels stay on the canvas, the right column clear of the clocks and the map.
    #[test]
    fn panels_keep_clear() {
        let d = Glass::hud(853.333, 1.0);
        let numeral = |centre: [f32; 2]| ScreenBox { centre, half: d.d(224.0), reach: d.d(251.0) };
        let p = layout(d, &numeral([426.667, 240.0]), d.d(210.0), None, None);
        let design = |r: &Rect| [(r[0] - d.x(0.0)) / d.s, r[1] / d.s];
        for (k, want) in [(0, [934.0, 226.0]), (1, [934.0, 316.0]), (2, [934.0, 406.0]), (3, [136.0, 316.0])] {
            let at = design(&p[k].rect);
            assert!((at[0] - want[0]).abs() < 0.1 && (at[1] - want[1]).abs() < 0.1, "panel {k}: {at:?}");
            assert!(p[k].lead.is_some());
        }
        assert!((design(&[p[0].lead.unwrap()[0], 0.0, 0.0, 0.0])[0] - (640.0 + 255.0)).abs() < 0.1, "the dot is clear of the swaying numeral");
        // 4:3, with the stack's blocks and the map where the stock HUD puts them (design px)
        let d = Glass::hud(640.0, 1.0);
        let at = |x: f32, y: f32, w: f32, h: f32| [d.x(640.0) - d.d(480.0) + d.d(x), d.d(y), d.d(w), d.d(h)];
        let (stack, map) = (at(838.0, 12.0, 104.0, 255.0), at(745.0, 485.0, 190.0, 190.0));
        let p = layout(d, &numeral([320.0, 240.0]), d.d(230.0), Some(stack), Some(map));
        for (k, q) in p.iter().enumerate() {
            assert!(q.rect[0] >= 0.0 && q.rect[0] + q.rect[2] <= 640.0, "panel {k} off the canvas");
            assert!(clear(&q.rect, &stack) && clear(&q.rect, &map), "panel {k} on a corner piece: {:?}", q.rect);
        }
        assert!(p[1].rect[1] >= p[0].rect[1] + p[0].rect[3] && p[2].rect[1] >= p[1].rect[1] + p[1].rect[3], "the rows overlap");
    }

    #[test]
    fn gaps_and_clip() {
        assert_eq!(gap_text(Some(Gap::Time(1_840))), "+1.840");
        assert_eq!((gap_text(Some(Gap::Laps(1))), gap_text(Some(Gap::Laps(2))), gap_text(None)), ("+1 LAP".into(), "+2 LAPS".into(), "--".into()));
        let square = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        assert_eq!(clip(&square, [1.0, 0.0], 1.0), vec![[0.0, 0.0], [1.0, 0.0], [1.0, 2.0], [0.0, 2.0]]);
        assert!(clip(&square, [1.0, 0.0], -1.0).is_empty());
    }
}
