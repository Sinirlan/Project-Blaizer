//! DEBUG motorview's Glass widgets (#395, concept A of `reference_materials/ui-overhaul/motorview-overhaul/`):
//! the tool glass card every panel is drawn in, the record of where those cards are for the scene frost
//! behind them (`render::SceneFrost`, the Glass pause menu's pass), and the 19.4 selection pulse. Tokens are
//! in `theme.rs`. The game does not use it.
//!
//! Frame order [design choice]: egui runs after the scene is drawn, so a pass records its glass cards and the
//! viewer frosts them in the next frame's scene (`frost`); a panel that opens or closes is one frame late.
//! Headless shots lay egui out before they draw, so their single frame has the rects.

use crate::flat_ui;
use crate::render::{SceneFrost, SCENE_FROST_RECTS};
use crate::theme;
use egui::epaint::Shadow;
use egui::{Align2, Color32, Context, FontId, Frame, Galley, Id, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::f32::consts::TAU;
use std::sync::Arc;

/// The frost's gaussian sigma in points (`.glass` `backdrop-filter: blur(14px)`).
pub const BLUR: f32 = 14.0;
/// The 19.4 selection pulse period, seconds (the dial's 1.1 s cosine).
pub const PULSE: f64 = 1.1;

fn rects_id() -> Id {
    Id::unique("glass_ui::rects")
}

fn solid_id() -> Id {
    Id::unique("glass_ui::solid")
}

fn docked_id() -> Id {
    Id::unique("glass_ui::docked")
}

fn flat_id() -> Id {
    Id::unique("glass_ui::flat")
}

/// Start a pass: forget the last pass's cards; `solid` = Solid panels (opaque glass, no frost). Docked is off until
/// `set_docked`.
pub fn begin(ctx: &Context, solid: bool) {
    ctx.data_mut(|d| {
        d.insert_temp(rects_id(), Vec::<Rect>::new());
        d.insert_temp(solid_id(), solid);
        d.insert_temp(docked_id(), false);
        d.insert_temp(flat_id(), false);
        d.insert_temp(reset_tip_id(), None::<String>);
    });
}

/// This pass draws into docked panels of a fixed width (motorworld, #793) instead of cards that grow to fit their rows:
/// rows that would widen the card wrap instead. Set after `begin`.
pub fn set_docked(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(docked_id(), on));
}

/// Docked panels are on (`set_docked`).
pub fn docked(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(docked_id()).unwrap_or(false))
}

/// This pass draws the flat Blender-style look (motorworld, #793 phase 3b): the widgets below hand over to their
/// `flat_ui` painters. Set after `begin`; the context should have `theme::apply_flat`.
pub fn set_flat(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(flat_id(), on));
}

/// The flat look is on (`set_flat`).
pub fn flat(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(flat_id()).unwrap_or(false))
}

/// Solid panels are on (`begin`).
pub fn solid(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(solid_id()).unwrap_or(false))
}

/// The tool glass card (`.glass`): navy glass, the `line` .30 rim, radius 12, the 0 10 26 shadow. Opaque with
/// Solid panels. Callers set the inner margin; `finish` after `show` adds the top highlight and the frost.
pub fn glass_frame(ctx: &Context) -> Frame {
    if flat(ctx) {
        // motorworld (#793): Blender's flat popup panel
        return Frame::new().fill(theme::flat::PANEL).stroke(Stroke::new(1.0, theme::flat::EDGE)).corner_radius(theme::flat::R).shadow(Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(110) });
    }
    Frame::new()
        .fill(if solid(ctx) { theme::GLASS_SOLID } else { theme::GLASS })
        .stroke(Stroke::new(1.0, theme::line(0.30)))
        .corner_radius(theme::RADIUS)
        .shadow(theme::SHADOW)
}

/// A glass card was shown as `r`: its 1 pt top highlight (`inset 0 1px 0 rgba(255,255,255,.22)`) and its rect
/// for the scene frost.
pub fn finish(ctx: &Context, r: &Response) {
    if flat(ctx) {
        // no highlight, no frost
        return;
    }
    let rect = r.rect;
    let k = theme::RADIUS as f32;
    let y = rect.top() + 1.5;
    ctx.layer_painter(r.layer_id).line_segment([egui::pos2(rect.left() + k, y), egui::pos2(rect.right() - k, y)], Stroke::new(1.0, theme::white(0.22)));
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Rect>>(rects_id()).push(rect));
}

/// The scene frost behind this pass's glass cards (window px), None without any or with Solid panels.
/// The first `SCENE_FROST_RECTS` cards are frosted.
pub fn frost(ctx: &Context) -> Option<SceneFrost> {
    if solid(ctx) {
        return None;
    }
    let rects = ctx.data(|d| d.get_temp::<Vec<Rect>>(rects_id())).unwrap_or_default();
    if rects.is_empty() {
        return None;
    }
    let ppp = ctx.pixels_per_point();
    let mut fr = SceneFrost { rects: Default::default(), n: rects.len().min(SCENE_FROST_RECTS), radius: theme::RADIUS as f32 * ppp, blur: BLUR * ppp, fade: [1.0; SCENE_FROST_RECTS] };
    for (slot, r) in fr.rects.iter_mut().zip(&rects) {
        *slot = ([r.center().x * ppp, r.center().y * ppp], [r.width() * 0.5 * ppp, r.height() * 0.5 * ppp]);
    }
    Some(fr)
}

/// The 19.4 selection halo's alpha: .3 to .5 on a 1.1 s cosine. Keeps egui repainting while a pulsing item shows.
pub fn pulse(ctx: &Context) -> f32 {
    ctx.request_repaint();
    let t = ctx.input(|i| i.time);
    0.4 - 0.1 * (TAU * (t / PULSE).fract() as f32).cos()
}

// ---------------------------------------------------------------------------------------------
// Widgets (phase 2: top bar, tool shelf, flyout rows). Sizes are the mockup's, in points
// (`reference_materials/ui-overhaul/motorview-overhaul/assets/motorview.css`). egui text has no
// letter-spacing, so captions that the mockup spaces out are drawn plain [APPROX].
// ---------------------------------------------------------------------------------------------

/// A tool (`.tool`): width at least 50, height 54.
pub const TOOL_W: f32 = 50.0;
pub const TOOL_H: f32 = 54.0;
/// A settings row at tool size (`.srow`).
pub const ROW_H: f32 = 32.0;

fn galley(ui: &Ui, s: impl ToString, font: FontId, color: Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(s.to_string(), font, color)
}

/// `rgba(143,208,255,a)`: sector-1 at alpha `a` (lit fills, rims).
pub fn s1(a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(143, 208, 255, (a * 255.0 + 0.5) as u8)
}

/// Dim an ink while its widget is disabled (`.tool.off` opacity .35).
fn ink(ui: &Ui, c: Color32) -> Color32 {
    if ui.is_enabled() {
        c
    } else {
        c.gamma_multiply(0.35)
    }
}

/// A 1 pt hairline separator `h` tall (`.vsep`).
pub fn vsep(ui: &mut Ui, h: f32) {
    if flat(ui.ctx()) {
        return flat_ui::vsep(ui, h);
    }
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, h), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::line(0.14));
}

/// One top bar tab (`.tab`): icon 17, label Rajdhani Bold 16, the orange underline with its glow when open. `label`
/// None = icon only (a narrow window). `dot` = the unsaved dot. `h` is the card's height.
pub fn tab(ui: &mut Ui, icon: &str, label: Option<&str>, on: bool, dot: bool, h: f32) -> Response {
    let col = |hot: bool| if on { theme::ORANGE } else if hot { theme::TEXT } else { theme::DIM };
    let ig = galley(ui, icon, FontId::proportional(17.0), Color32::PLACEHOLDER);
    let lg = label.map(|l| galley(ui, l, theme::glass_font(16.0), Color32::PLACEHOLDER));
    let w = tab_extent(&ig, lg.as_ref(), dot);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let c = ink(ui, col(r.hovered()));
    let mut x = rect.left() + 11.0;
    ui.painter().galley(Pos2::new(x, rect.center().y - ig.size().y / 2.0), ig.clone(), c);
    x += ig.size().x;
    if let Some(g) = lg {
        x += 7.0;
        ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g.clone(), c);
        x += g.size().x;
    }
    if dot {
        ui.painter().circle_filled(Pos2::new(x + 6.0, rect.center().y), 3.0, theme::ORANGE_TEXT);
    }
    if on {
        let line = Rect::from_min_max(Pos2::new(rect.left() + 12.0, rect.bottom() - 2.0), Pos2::new(rect.right() - 12.0, rect.bottom()));
        let glow = Shadow { offset: [0, 0], blur: 14, spread: 0, color: theme::ORANGE.gamma_multiply(0.45) };
        ui.painter().add(glow.as_shape(line, 1.0));
        ui.painter().rect_filled(line, 1.0, theme::ORANGE);
    }
    r
}

/// The width `tab` takes with this `label` (None = icon only): lets a bar choose how many labels fit (#728).
pub fn tab_width(ui: &Ui, icon: &str, label: Option<&str>, dot: bool) -> f32 {
    let ig = galley(ui, icon, FontId::proportional(17.0), Color32::PLACEHOLDER);
    let lg = label.map(|l| galley(ui, l, theme::glass_font(16.0), Color32::PLACEHOLDER));
    tab_extent(&ig, lg.as_ref(), dot)
}

fn tab_extent(ig: &Arc<Galley>, lg: Option<&Arc<Galley>>, dot: bool) -> f32 {
    11.0 * 2.0 + ig.size().x + lg.map_or(0.0, |g| 7.0 + g.size().x) + if dot { 8.0 } else { 0.0 }
}

/// A tool (`.tool`): the icon over a short caption. `on` = lit (sector-1 wash and rim, blue icon), `armed` = orange.
pub fn tool(ui: &mut Ui, icon: &str, caption: &str, on: bool) -> Response {
    tool_styled(ui, icon, caption, on, false)
}

/// A tool that is set but not shown ("set, not shown": a Remaster option while Classic is drawn, #432): on = a dashed
/// outline and dim ink instead of the lit fill, off = as `tool`.
pub fn tool_muted(ui: &mut Ui, icon: &str, caption: &str, on: bool) -> Response {
    tool_look(ui, icon, caption, on, false, true)
}

/// A tool of the World palette: armed = orange (`.tool.armed`).
pub fn tool_styled(ui: &mut Ui, icon: &str, caption: &str, on: bool, armed: bool) -> Response {
    tool_look(ui, icon, caption, on, armed, false)
}

fn tool_look(ui: &mut Ui, icon: &str, caption: &str, on: bool, armed: bool, muted: bool) -> Response {
    let cap = galley(ui, caption, FontId::proportional(11.0), Color32::PLACEHOLDER);
    let w = (cap.size().x + 10.0).max(TOOL_W);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, TOOL_H), Sense::click());
    let hot = r.hovered() || r.is_pointer_button_down_on();
    let (fill, rim) = match (armed, on, hot) {
        (true, _, _) => (theme::ORANGE.gamma_multiply(0.08), theme::ORANGE),
        (_, true, _) if muted => (theme::white(if hot { 0.05 } else { 0.0 }), theme::line(0.3)),
        (_, true, _) => (s1(if hot { 0.2 } else { 0.14 }), s1(0.75)),
        (_, _, true) => (theme::white(0.05), theme::line(0.32)),
        _ => (Color32::TRANSPARENT, Color32::TRANSPARENT),
    };
    let (text, icon_ink) = match (armed, on) {
        (true, _) => (theme::ORANGE, theme::ORANGE),
        (_, true) if muted => (theme::DIM, theme::DIM.gamma_multiply(0.75)),
        (_, true) => (theme::NAME, theme::S1),
        _ => (theme::TEXT, theme::TEXT),
    };
    if muted && on && !armed {
        // dashed rim (egui has no dashed rect stroke: the four sides as dashes)
        ui.painter().rect_filled(rect, theme::RADIUS_TOOL, fill);
        let pts = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.0, rim), 4.0, 3.0));
    } else {
        ui.painter().rect(rect, theme::RADIUS_TOOL, fill, Stroke::new(1.0, rim), StrokeKind::Inside);
    }
    // icon 20 over caption 11, a 6 gap, centred: 8.5 from the top
    ui.painter().text(Pos2::new(rect.center().x, rect.top() + 18.5), Align2::CENTER_CENTER, icon, FontId::proportional(20.0), ink(ui, icon_ink));
    ui.painter().galley(Pos2::new(rect.center().x - cap.size().x / 2.0, rect.top() + 34.5), cap, ink(ui, text));
    r
}

/// The body of the Remaster tab's leading "Classic view" group (#432): two dim lines saying the settings after it are
/// not drawn in Classic, and a Switch tool (`key` in its caption). True when Switch was clicked.
pub fn classic_note(ui: &mut Ui, key: &str) -> bool {
    ui.spacing_mut().item_spacing.x = 8.0;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(8.0);
        ui.label(RichText::new("Set here, not shown").size(12.0).color(theme::ORANGE_TEXT));
        ui.label(RichText::new("in Classic").size(12.0).color(theme::DIM));
    });
    tool(ui, crate::icons::SPARKLES, &format!("Switch ({key})"), false).on_hover_text("show Remaster").clicked()
}

/// A value tile (`.vtile`): the caption over its value, a chevron for a choice, a meter for a slider. `open` = its
/// flyout is open (orange rim). Click opens the flyout.
pub fn value_tile(ui: &mut Ui, caption: &str, value: &str, chevron: bool, meter: Option<f32>, open: bool) -> Response {
    let cap = galley(ui, caption.to_uppercase(), FontId::proportional(10.0), theme::DIM);
    let val = galley(ui, value, theme::glass_font(16.0), theme::WHITE);
    let chev = if chevron { 16.0 } else { 0.0 };
    let w = (20.0 + cap.size().x.max(val.size().x + chev)).max(58.0);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, TOOL_H), Sense::click_and_drag());
    let rim = if open { theme::ORANGE } else if r.hovered() { theme::line(0.4) } else { theme::line(0.14) };
    if open {
        ui.painter().add(Shadow { offset: [0, 0], blur: 14, spread: 0, color: theme::ORANGE.gamma_multiply(0.35) }.as_shape(rect, theme::RADIUS_TOOL));
    }
    ui.painter().rect(rect, theme::RADIUS_TOOL, theme::TILE, Stroke::new(1.0, rim), StrokeKind::Inside);
    // caption 10 + 6 + value 16 (+ 6 + meter 3), centred
    let h = 10.0 + 6.0 + 16.0 + if meter.is_some() { 9.0 } else { 0.0 };
    let top = rect.center().y - h / 2.0;
    let x = rect.left() + 10.0;
    ui.painter().galley(Pos2::new(x, top - 1.0), cap, ink(ui, theme::DIM));
    let vy = top + 16.0;
    ui.painter().galley(Pos2::new(x, vy - 2.0), val.clone(), ink(ui, theme::WHITE));
    if chevron {
        ui.painter().text(Pos2::new(x + val.size().x + 10.0, vy + 6.0), Align2::CENTER_CENTER, crate::icons::CHEVRON_DOWN, FontId::proportional(11.0), theme::DIM);
    }
    if let Some(f) = meter {
        let bar = Rect::from_min_size(Pos2::new(x, vy + 19.0), Vec2::new(rect.width() - 20.0, 3.0));
        ui.painter().rect_filled(bar, 2.0, theme::line(0.14));
        ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * f.clamp(0.0, 1.0), 3.0)), 2.0, theme::S1);
    }
    r
}

/// One option of a segmented control.
pub struct SegOpt<'a> {
    pub icon: &'a str,
    pub text: &'a str,
}

/// A segmented control (`.seg`): the lit option has the tool's wash and rim. `square` = fixed option width (the number
/// pickers). Returns the clicked option.
pub fn seg(ui: &mut Ui, opts: &[SegOpt], sel: usize, square: Option<f32>) -> Option<usize> {
    if flat(ui.ctx()) {
        return flat_ui::seg(ui, opts, sel, square);
    }
    let font = theme::glass_font(13.0);
    let gs: Vec<_> = opts.iter().map(|o| (if o.icon.is_empty() { None } else { Some(galley(ui, o.icon, FontId::proportional(14.0), Color32::PLACEHOLDER)) }, galley(ui, o.text, font.clone(), Color32::PLACEHOLDER))).collect();
    let ws: Vec<f32> = gs.iter().map(|(i, t)| square.unwrap_or_else(|| 22.0 + t.size().x + i.as_ref().map_or(0.0, |i| 6.0 + i.size().x))).collect();
    let total = ws.iter().sum::<f32>() + 2.0 * (opts.len().saturating_sub(1)) as f32 + 6.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, 32.0), Sense::hover());
    ui.painter().rect(rect, 10.0, Color32::from_rgba_unmultiplied(2, 8, 18, 107), Stroke::new(1.0, theme::line(0.16)), StrokeKind::Inside);
    let mut clicked = None;
    let mut x = rect.left() + 3.0;
    for (i, ((ig, tg), w)) in gs.into_iter().zip(ws).enumerate() {
        let o = Rect::from_min_size(Pos2::new(x, rect.top() + 3.0), Vec2::new(w, 26.0));
        let r = ui.interact(o, ui.scope_id().with(("seg", i, opts[i].text)), Sense::click());
        let lit = i == sel;
        if lit {
            ui.painter().rect(o, 7.0, s1(0.14), Stroke::new(1.0, s1(0.75)), StrokeKind::Inside);
        } else if r.hovered() {
            ui.painter().rect_filled(o, 7.0, theme::white(0.04));
        }
        let c = ink(ui, if lit { theme::NAME } else if r.hovered() { theme::TEXT } else { theme::DIM });
        let content = tg.size().x + ig.as_ref().map_or(0.0, |i| 6.0 + i.size().x);
        let mut cx = o.center().x - content / 2.0;
        if let Some(ig) = ig {
            let iw = ig.size().x;
            ui.painter().galley(Pos2::new(cx, o.center().y - ig.size().y / 2.0), ig, if lit { theme::S1 } else { c });
            cx += iw + 6.0;
        }
        ui.painter().galley(Pos2::new(cx, o.center().y - tg.size().y / 2.0), tg, c);
        if r.clicked() {
            clicked = Some(i);
        }
        x += w + 2.0;
    }
    clicked
}

/// A key cap (`.kc`): `quiet` = the plain outline cap of a settings row, else the lit cap of the status bar.
pub fn kcap(ui: &mut Ui, key: &str, quiet: bool) -> Response {
    let g = if flat(ui.ctx()) { galley(ui, key, theme::inter_semi(10.0), Color32::from_rgb(0xf0, 0xf0, 0xf0)) } else { galley(ui, key, theme::glass_font(11.0), if quiet { theme::DIM } else { Color32::from_rgb(4, 36, 58) }) };
    let (rect, r) = ui.allocate_exact_size(Vec2::new(kcap_width(g.size().x), 18.0), Sense::hover());
    kcap_at(ui, rect, g, quiet);
    r
}

/// A key cap's width for a label `text_w` wide.
fn kcap_width(text_w: f32) -> f32 {
    (text_w + 10.0).max(18.0)
}

/// A key cap drawn in `rect` (shared with `kcap`).
pub fn kcap_at(ui: &Ui, rect: Rect, g: Arc<Galley>, quiet: bool) {
    let p = ui.painter();
    if flat(ui.ctx()) {
        // the mockup's `kbd`: a grey cap, 16 tall
        p.rect_filled(Rect::from_center_size(rect.center(), Vec2::new(rect.width() - 2.0, 16.0)), 3.0, theme::flat::FIELD);
        p.galley(rect.center() - g.size() / 2.0, g, Color32::PLACEHOLDER);
        return;
    }
    if quiet {
        p.rect(rect, 4.0, theme::white(0.06), Stroke::new(1.0, theme::line(0.3)), StrokeKind::Inside);
    } else {
        p.rect_filled(rect.translate(Vec2::new(0.0, 2.0)), 4.0, Color32::from_black_alpha(115));
        p.rect(rect, 4.0, theme::white(0.22), Stroke::new(1.0, theme::white(0.4)), StrokeKind::Inside);
    }
    p.galley(rect.center() - g.size() / 2.0, g, Color32::PLACEHOLDER);
}

/// A small selector triangle (`.trib`), 9x11 drawn in a 20x24 hit box; `off` at the end of a list.
pub fn tri(ui: &mut Ui, left: bool, off: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(20.0, 24.0), if off { Sense::hover() } else { Sense::click() });
    tri_at(ui, rect, left, off, r.hovered(), None);
    r
}

/// The triangle drawn in `rect`'s centre; `tint` replaces the rim colour (orange on a selected row).
pub fn tri_at(ui: &Ui, rect: Rect, left: bool, off: bool, hot: bool, tint: Option<Color32>) {
    let c = rect.center();
    let pts: Vec<Pos2> = if left {
        vec![Pos2::new(c.x + 3.5, c.y - 4.5), Pos2::new(c.x - 3.0, c.y), Pos2::new(c.x + 3.5, c.y + 4.5)]
    } else {
        vec![Pos2::new(c.x - 3.5, c.y - 4.5), Pos2::new(c.x + 3.0, c.y), Pos2::new(c.x - 3.5, c.y + 4.5)]
    };
    let a = if off { 0.2 } else { 1.0 };
    let rim = tint.unwrap_or(if hot { theme::WHITE } else { Color32::from_rgb(0xd8, 0xf2, 0xff) });
    ui.painter().add(egui::Shape::convex_polygon(pts, theme::white(0.14 * a), Stroke::new(1.6, rim.gamma_multiply(a))));
}

/// A square icon button (`.ibtn.sq`, 36x36): lit while `on`.
pub fn ibtn(ui: &mut Ui, icon: &str, on: bool) -> Response {
    ibtn_shape(ui, on, |p, rect, c| {
        p.text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(17.0), c);
    })
}

/// A square icon button whose picture `paint` draws in the button's rect with the button's ink.
pub fn ibtn_shape(ui: &mut Ui, on: bool, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    if flat(ui.ctx()) {
        let (rect, r) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
        let hot = r.hovered() && ui.is_enabled();
        ui.painter().rect_filled(rect, theme::flat::R, if on { theme::flat::ACTIVE } else if hot { theme::flat::FIELD_HI } else { theme::flat::FIELD });
        paint(ui.painter(), rect, ink(ui, if on || hot { Color32::WHITE } else { theme::flat::TEXT }));
        return r;
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let (fill, rim) = if on { (s1(0.14), s1(0.75)) } else { (theme::white(0.04), if r.hovered() { theme::line(0.5) } else { theme::line(0.22) }) };
    ui.painter().rect(rect, theme::RADIUS_TOOL, fill, Stroke::new(1.0, rim), StrokeKind::Inside);
    paint(ui.painter(), rect, if on { theme::S1 } else { theme::TEXT });
    r
}

/// The dock icon (a window with its right pane marked): `ibtn_shape`'s picture for the F11 button.
pub fn dock_icon(p: &egui::Painter, rect: Rect, c: Color32) {
    let b = Rect::from_center_size(rect.center(), Vec2::new(16.0, 14.0));
    p.rect_stroke(b, 3.0, Stroke::new(1.5, c), StrokeKind::Inside);
    let x = b.right() - 5.5;
    p.line_segment([Pos2::new(x, b.top() + 1.0), Pos2::new(x, b.bottom() - 1.0)], Stroke::new(1.5, c));
}

/// A layer toggle cell of the World tab (`.layers span`, 26x24) in `rect`: lit while the layer shows.
pub fn layer_cell(ui: &mut Ui, rect: Rect, key: usize, icon: &str, on: bool) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(("layer", key)), Sense::click());
    if on {
        ui.painter().rect(rect, 6.0, s1(0.1), Stroke::new(1.0, s1(0.4)), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 6.0, theme::white(0.05));
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), if on { theme::S1 } else { theme::DIM });
    r
}

/// The Sim tab's timeline tile (`.tl`, 300x54): the clock over the run's bar, the lit part up to `now`, the orange
/// head; dragging the bar returns the second under the pointer. `(start, now, end)` in seconds.
pub fn timeline(ui: &mut Ui, span: (f64, f64, f64), left: &str, tag: &str) -> Option<f64> {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(300.0, TOOL_H), Sense::hover());
    ui.painter().rect(rect, theme::RADIUS_TOOL, theme::TILE, Stroke::new(1.0, theme::line(0.14)), StrokeKind::Inside);
    let l = galley(ui, left, FontId::monospace(12.0), theme::WHITE);
    let t = galley(ui, tag.to_uppercase(), FontId::proportional(10.0), theme::DIM);
    ui.painter().galley(Pos2::new(rect.left() + 12.0, rect.top() + 9.0), l, Color32::PLACEHOLDER);
    ui.painter().galley(Pos2::new(rect.right() - 12.0 - t.size().x, rect.top() + 10.0), t, Color32::PLACEHOLDER);
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.top() + 9.0 + 12.0 + 8.0), Vec2::new(rect.width() - 24.0, 6.0));
    scrub_bar(ui, bar, span)
}

/// The bar of a timeline: the run's span lit up to "now", an orange handle; a click or drag returns the time under
/// the pointer. Shared by the shelf tile (`timeline`) and the transport strip (`timeline_strip`).
fn scrub_bar(ui: &mut Ui, bar: Rect, span: (f64, f64, f64)) -> Option<f64> {
    let (start, now, end) = span;
    let f = if end > start { ((now - start) / (end - start)).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let p = ui.painter();
    p.rect_filled(bar, 3.0, theme::line(0.14));
    p.rect_filled(bar, 3.0, s1(0.25));
    let lit = Rect::from_min_size(bar.min, Vec2::new(bar.width() * f, 6.0));
    p.rect_filled(lit, 3.0, theme::S1);
    let hx = bar.left() + bar.width() * f;
    p.rect_filled(Rect::from_center_size(Pos2::new(hx, bar.center().y), Vec2::new(4.0, 14.0)), 2.0, theme::ORANGE);
    let hit = ui.interact(bar.expand2(Vec2::new(4.0, 8.0)), ui.scope_id().with("timeline"), Sense::click_and_drag());
    if !(hit.drag_started() || hit.dragged() || hit.clicked()) {
        return None;
    }
    let k = ((hit.interact_pointer_pos()?.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64;
    Some(start + (end - start) * k)
}

/// The timeline in one row, for the transport strip (#435): the clock `left` in mono, the bar filling the room
/// between it and the dim `tag`. Same bar and hit logic as `timeline`.
pub fn timeline_strip(ui: &mut Ui, span: (f64, f64, f64), left: &str, tag: &str) -> Option<f64> {
    let l = galley(ui, left, FontId::monospace(12.0), theme::WHITE);
    let t = galley(ui, tag.to_uppercase(), FontId::proportional(10.0), theme::DIM);
    let room = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(room.max(120.0), 22.0), Sense::hover());
    let mid = rect.center().y;
    ui.painter().galley(Pos2::new(rect.left(), mid - l.size().y / 2.0), l.clone(), Color32::PLACEHOLDER);
    ui.painter().galley(Pos2::new(rect.right() - t.size().x, mid - t.size().y / 2.0), t.clone(), Color32::PLACEHOLDER);
    let x0 = rect.left() + l.size().x + 14.0;
    let x1 = rect.right() - t.size().x - 14.0;
    if x1 - x0 < 40.0 {
        return None;
    }
    scrub_bar(ui, Rect::from_min_max(Pos2::new(x0, mid - 3.0), Pos2::new(x1, mid + 3.0)), span)
}
/// The track / car dropdown of the top bar (`.pick`): icon, the current number and name, a ▾. A click opens the
/// list of every entry under the box (`row_item` rows, the current one marked) and a row returns its index; the
/// list closes on a pick, a press outside or Esc. `digits` pads the number (`01` cars, `1` tracks), `label_w` is
/// the room for number and name, `open` forces the list open (a headless shot: `--ribbon-pick`).
pub fn dropdown(ui: &mut Ui, icon: &str, names: &[&str], sel: usize, digits: usize, label_w: f32, open: bool) -> Option<usize> {
    let sel = sel.min(names.len().saturating_sub(1));
    let h = 32.0;
    ui.spacing_mut().item_spacing.x = 0.0;
    let w = 10.0 + 15.0 + 9.0 + label_w + 8.0 + 14.0 + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let popup_id = egui::Popup::default_response_id(&resp);
    if open {
        egui::Popup::open_id(ui.ctx(), popup_id);
    }
    let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), popup_id);
    let number = format!("{:0digits$}", sel + 1);
    let n = galley(ui, &number, theme::glass_font(15.0), theme::DIM);
    let t = galley(ui, names.get(sel).copied().unwrap_or("").to_uppercase(), theme::glass_font(15.0), theme::WHITE);
    let t_w = t.size().x;
    let rim = if lit { Stroke::new(1.0, theme::ORANGE) } else { Stroke::new(1.0, theme::line(0.16)) };
    let p = ui.painter();
    p.rect(rect, theme::RADIUS_TOOL, Color32::from_rgba_unmultiplied(2, 8, 18, 89), rim, StrokeKind::Inside);
    let cy = rect.center().y;
    p.text(Pos2::new(rect.left() + 10.0 + 7.5, cy), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), theme::DIM);
    // number (dim) and name (white) from the left of the label box, clipped to it
    let x = rect.left() + 10.0 + 15.0 + 9.0;
    let clip = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(label_w, h));
    let p = ui.painter().with_clip_rect(clip);
    p.galley(Pos2::new(x, cy - n.size().y / 2.0), n.clone(), Color32::PLACEHOLDER);
    p.galley(Pos2::new(x + n.size().x + 6.0, cy - t.size().y / 2.0), t, Color32::PLACEHOLDER);
    let chev = if lit { theme::ORANGE } else { theme::DIM };
    ui.painter().text(Pos2::new(rect.right() - 10.0 - 7.0, cy), Align2::CENTER_CENTER, crate::icons::CHEVRON_DOWN, FontId::proportional(14.0), chev);

    // a name the box clips (a narrow window, #728) is the hover text; the list stays wide enough to read
    if n.size().x + 6.0 + t_w > label_w {
        resp.clone().on_hover_text(format!("{number}  {}", names.get(sel).copied().unwrap_or("")));
    }
    pick_list(ui, &resp, names, sel, ListOpts { digits: Some(digits), hold: open, width: Some(rect.width().max(180.0)), ..ListOpts::default() })
}

/// Choices with this many options or more are a dropdown, not a ◀ value ▶ stepper or a row of buttons (the motorview
/// rule, #431; `re-notes/15-motorview-overhaul.md` "UI rules"). Fewer may stay a stepper or a segmented row.
pub const DROPDOWN_MIN: usize = 5;
/// A list with more entries than this gets a filter field.
const FILTER_MIN: usize = 12;
/// The most rows a list shows before it scrolls: a list that gets no filter field fits whole.
const LIST_ROWS: f32 = FILTER_MIN as f32;

/// How `pick_list` behaves.
#[derive(Clone, Default)]
pub struct ListOpts {
    /// number the entries (`01  Name`), padded to this many digits
    pub digits: Option<usize>,
    /// the wheel over the closed box steps to the next / previous entry
    pub wheel: bool,
    /// hold the list open (a headless shot: `--ribbon-pick`)
    pub hold: bool,
    /// the list's width (default: the box's, at least 180)
    pub width: Option<f32>,
}

/// The name of the choice a headless shot holds open (`--ribbon-pick NAME`), for the boxes that look at it.
pub fn set_held(ctx: &Context, name: &str) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("glass_ui::held"), name.to_string()));
}

/// The shot holds the choice `name` (any of `names`, case-blind) open.
pub fn is_held(ctx: &Context, names: &[&str]) -> bool {
    ctx.data(|d| d.get_temp::<String>(Id::unique("glass_ui::held"))).is_some_and(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)))
}

fn list_open_id(anchor: &Response) -> Id {
    egui::Popup::default_response_id(anchor)
}

/// The option list of a dropdown box `anchor` (a click-sensing response): opened by a click on the box, `row_item` rows
/// under it with the current entry marked and scrolled to, a filter field on top for a long list (Enter picks the first
/// match), closed by a pick, a press outside or Esc. Returns the picked entry's index (picking the current one does
/// nothing), also when the wheel stepped it (`ListOpts::wheel`, wheel down = next).
pub fn pick_list(ui: &mut Ui, anchor: &Response, names: &[&str], sel: usize, o: ListOpts) -> Option<usize> {
    let sel = sel.min(names.len().saturating_sub(1));
    let ctx = ui.ctx().clone();
    let popup_id = list_open_id(anchor);
    if o.hold {
        egui::Popup::open_id(&ctx, popup_id);
    }
    let mut picked = None;
    if o.wheel && !egui::Popup::is_id_open(&ctx, popup_id) {
        let n = crate::gui::wheel_notches(ui, anchor);
        if n != 0 && !names.is_empty() {
            picked = Some((sel as i32 + n).clamp(0, names.len() as i32 - 1) as usize);
        }
    }
    let (seen_id, filter_id) = (popup_id.with("seen"), popup_id.with("filter"));
    let w = o.width.unwrap_or_else(|| anchor.rect.width().max(180.0));
    egui::Popup::menu(anchor).width(w).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.set_min_width(w);
        let first = !ctx.data(|d| d.get_temp::<bool>(seen_id)).unwrap_or(false);
        ctx.data_mut(|d| d.insert_temp(seen_id, true));
        let mut text = ctx.data(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
        if names.len() > FILTER_MIN {
            let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text("filter").desired_width(f32::INFINITY));
            if first {
                r.request_focus();
            }
        }
        let needle = text.trim().to_lowercase();
        let shown: Vec<usize> = (0..names.len()).filter(|&i| needle.is_empty() || names[i].to_lowercase().contains(&needle)).collect();
        if !needle.is_empty() && shown.is_empty() {
            ui.label(RichText::new("no match").size(13.0).color(theme::DIM));
        }
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        egui::ScrollArea::vertical().max_height((ROW_H + 2.0) * LIST_ROWS).auto_shrink([false, true]).show(ui, |ui| {
            for &i in &shown {
                let label = match o.digits {
                    Some(d) => format!("{:0d$}  {}", i + 1, names[i]),
                    None => names[i].to_string(),
                };
                let r = row_item_r(ui, "", &label, i == sel);
                if first && i == sel {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    picked = Some(i);
                }
            }
        });
        if enter && picked.is_none() {
            picked = shown.first().copied();
        }
        if picked.is_some() {
            egui::Popup::close_id(&ctx, popup_id);
        }
        ctx.data_mut(|d| d.insert_temp(filter_id, text));
    });
    if !egui::Popup::is_id_open(&ctx, popup_id) {
        ctx.data_mut(|d| {
            d.remove::<bool>(seen_id);
            d.remove::<String>(filter_id);
        });
    }
    picked.filter(|&i| i != sel)
}

/// Whether the list of the box `anchor` is open (the box draws its orange rim).
pub fn list_is_open(ctx: &Context, anchor: &Response) -> bool {
    egui::Popup::is_id_open(ctx, list_open_id(anchor))
}

/// The orange rim and glow of an open value tile, drawn over it after its list opened.
pub fn tile_open_rim(ui: &Ui, rect: Rect) {
    ui.painter().add(Shadow { offset: [0, 0], blur: 14, spread: 0, color: theme::ORANGE.gamma_multiply(0.35) }.as_shape(rect, theme::RADIUS_TOOL));
    ui.painter().rect_stroke(rect, theme::RADIUS_TOOL, Stroke::new(1.0, theme::ORANGE), StrokeKind::Inside);
}

/// The dropdown box in `resp`'s rect: the shown text on the left, a ▾ on the right, then its list (`pick_list`).
fn pick_box(ui: &mut Ui, resp: &Response, shown: &str, names: &[&str], sel: usize, o: ListOpts) -> Option<usize> {
    let rect = resp.rect;
    let lit = resp.hovered() || list_is_open(ui.ctx(), resp);
    if flat(ui.ctx()) {
        flat_ui::pick_box(ui, rect, shown, lit);
        return pick_list(ui, resp, names, sel, o);
    }
    let rim = if lit { Stroke::new(1.0, theme::ORANGE) } else { Stroke::new(1.0, theme::line(0.16)) };
    ui.painter().rect(rect, theme::RADIUS_TOOL, Color32::from_rgba_unmultiplied(2, 8, 18, 89), rim, StrokeKind::Inside);
    let cy = rect.center().y;
    let g = galley(ui, shown, theme::glass_font(15.0), ink(ui, theme::WHITE));
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 10.0, rect.top()), Pos2::new(rect.right() - 28.0, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley(Pos2::new(clip.left(), cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    ui.painter().text(Pos2::new(rect.right() - 14.0, cy), Align2::CENTER_CENTER, crate::icons::CHEVRON_DOWN, FontId::proportional(13.0), if lit { theme::ORANGE } else { theme::DIM });
    pick_list(ui, resp, names, sel, o)
}

/// A dropdown choice row of the flyout: the value in a box with a ▾ on the right (the `row_choice` of 5 or more
/// options). The picked index.
pub fn row_pick(ui: &mut Ui, icon: &str, name: &str, key: &str, names: &[&str], sel: usize, o: ListOpts) -> Option<usize> {
    let sel = sel.min(names.len().saturating_sub(1));
    let (_, ctl, r) = row_shell(ui, icon, name, key, Sense::hover(), 190.0);
    let h = if flat(ui.ctx()) { flat_ui::ROW_H } else { 28.0 };
    let resp = ui.interact(Rect::from_center_size(ctl.center(), Vec2::new(ctl.width(), h)), r.id.with("pick"), Sense::click());
    pick_box(ui, &resp, names.get(sel).copied().unwrap_or(""), names, sel, o)
}

/// A dropdown box `w` wide (30 tall) for a long list (the World editor's texture pickers): the list has a filter field
/// and the wheel steps. `held` = its name for `--ribbon-pick`. The picked index.
pub fn choice_dropdown(ui: &mut Ui, w: f32, held: &str, names: &[&str], sel: usize) -> Option<usize> {
    let sel = sel.min(names.len().saturating_sub(1));
    let size = if flat(ui.ctx()) { flat_ui::dropdown_size(ui, w) } else { Vec2::new(w, 30.0) };
    let (_, resp) = ui.allocate_exact_size(size, Sense::click());
    pick_box(ui, &resp, names.get(sel).copied().unwrap_or(""), names, sel, ListOpts { wheel: true, hold: is_held(ui.ctx(), &[held]), width: Some(w.max(220.0)), ..ListOpts::default() })
}

/// What a shelf group's caption row asked for.
#[derive(Clone, Copy)]
pub struct GroupHit {
    /// the ▾ was clicked (open / close the flyout)
    pub fly: bool,
    /// the ⧉ was clicked (open the dock page)
    pub page: bool,
    /// the group's rect (the flyout hangs under it)
    pub rect: Rect,
}

/// A shelf group: its items in a 54 pt row, the caption under them with `▾` (`fly`: Some(open)) and `⧉` (`page`),
/// a hairline before it unless it is the first.
pub fn shelf_group(ui: &mut Ui, title: &str, first: bool, fly: Option<bool>, page: bool, body: impl FnOnce(&mut Ui)) -> GroupHit {
    let mut hit = GroupHit { fly: false, page: false, rect: Rect::NOTHING };
    let cap = galley(ui, title.to_uppercase(), FontId::proportional(10.0), theme::DIM);
    let cap_w = cap.size().x + fly.map_or(0.0, |_| 16.0) + if page { 16.0 } else { 0.0 };
    let r = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        ui.add_space(3.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
            ui.add_space(7.0);
            ui.set_min_width(cap_w);
            let body_r = ui.horizontal(|ui| {
                ui.set_height(TOOL_H);
                body(ui);
            });
            let (row, _) = ui.allocate_exact_size(Vec2::new(body_r.response.rect.width().max(cap_w), 22.0), Sense::hover());
            let mut x = row.center().x - cap_w / 2.0;
            ui.painter().galley(Pos2::new(x, row.center().y - cap.size().y / 2.0 - 0.5), cap.clone(), theme::DIM);
            x += cap.size().x;
            let mut icon = |ui: &mut Ui, glyph: &str, on: bool, tip: String| {
                x += 6.0;
                let c = Rect::from_center_size(Pos2::new(x + 5.0, row.center().y), Vec2::splat(18.0));
                let r = ui.interact(c, ui.scope_id().with((glyph, "g")), Sense::click()).on_hover_text(tip);
                let col = if on || r.hovered() { theme::ORANGE } else { theme::DIM.gamma_multiply(0.8) };
                ui.painter().text(c.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(10.0), col);
                x += 10.0;
                r.clicked()
            };
            if let Some(open) = fly {
                hit.fly = icon(ui, crate::icons::CHEVRON_DOWN, open, format!("all {title} settings"));
            }
            if page {
                hit.page = icon(ui, crate::icons::LAUNCH, false, "open the page in the dock".into());
            }
        });
        ui.add_space(3.0);
    });
    hit.rect = r.response.rect;
    if !first {
        let (x, top, bottom) = (hit.rect.left(), hit.rect.top(), hit.rect.bottom());
        ui.painter().line_segment([Pos2::new(x, top + 12.0), Pos2::new(x, bottom - 12.0)], Stroke::new(1.0, theme::line(0.12)));
    }
    hit
}

// ---------------------------------------------------------------------------------------------
// Flyout and its settings rows (`.flyout`, `.srow`)
// ---------------------------------------------------------------------------------------------

/// The flyout's width.
pub const FLYOUT_W: f32 = 380.0;

/// The shelf group's flyout: a glass card under the group with a nub over it, the group's rows inside. `group` = the
/// group's rect, `top` = where the card starts (under the shelf). Returns (card rect, ✕ clicked, ⧉ clicked).
pub fn flyout(ctx: &Context, group: Rect, top: f32, title: &str, icon: &str, page: bool, body: impl FnOnce(&mut Ui)) -> (Rect, bool, bool) {
    let screen = ctx.content_rect();
    let x = group.left().min(screen.right() - FLYOUT_W - 12.0).max(12.0);
    let (mut close, mut open_page) = (false, false);
    let r = egui::Area::new(Id::unique("glass_ui::flyout")).order(egui::Order::Foreground).fixed_pos(Pos2::new(x, top)).show(ctx, |ui| {
        let fr = glass_frame(ctx).inner_margin(egui::Margin { left: 10, right: 10, top: 12, bottom: 10 }).show(ui, |ui| {
            ui.set_width(FLYOUT_W - 20.0);
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(icon).size(16.0).color(theme::DIM));
                ui.label(RichText::new(title.to_uppercase()).font(theme::glass_font(16.0)).color(theme::WHITE));
                ui.label(RichText::new("ALL SETTINGS").size(10.0).color(theme::DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.add(egui::Button::new(RichText::new(crate::icons::CLOSE).size(14.0).color(theme::DIM)).frame(false)).on_hover_text("close  [Esc]").clicked();
                    if page {
                        open_page = ui.add(egui::Button::new(RichText::new(format!("{}  PAGE", crate::icons::LAUNCH)).size(10.0).color(theme::DIM)).small()).on_hover_text("open the page in the dock").clicked();
                    }
                });
            });
            ui.add_space(8.0);
            body(ui);
        });
        let rect = fr.response.rect;
        // the nub: a 12 pt square turned 45 degrees, half of it over the card's top edge
        let nx = (group.center().x).clamp(rect.left() + 20.0, rect.right() - 20.0);
        let tip = Pos2::new(nx, rect.top() - 7.0);
        let nub = vec![tip, Pos2::new(nx + 8.0, rect.top() + 1.0), Pos2::new(nx - 8.0, rect.top() + 1.0)];
        let p = ui.painter();
        p.add(egui::Shape::convex_polygon(nub, Color32::from_rgba_unmultiplied(30, 44, 62, 242), Stroke::NONE));
        p.line_segment([tip, Pos2::new(nx + 8.0, rect.top() + 1.0)], Stroke::new(1.0, theme::line(0.3)));
        p.line_segment([tip, Pos2::new(nx - 8.0, rect.top() + 1.0)], Stroke::new(1.0, theme::line(0.3)));
        finish(ctx, &fr.response);
        rect
    });
    (r.inner, close, open_page)
}

/// A settings row's frame: the label (icon, name, key cap) on the left, the control's rect on the right.
fn row_shell(ui: &mut Ui, icon: &str, name: &str, key: &str, sense: Sense, ctl_w: f32) -> (Rect, Rect, Response) {
    harvest_row(name, key);
    if flat(ui.ctx()) {
        return flat_ui::row_shell(ui, icon, name, key, sense, ctl_w);
    }
    let (rect, r)= ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), sense);
    let hot = r.hovered() && ui.is_enabled();
    if hot {
        ui.painter().rect(rect, theme::RADIUS_TOOL, theme::ORANGE.gamma_multiply(0.05), Stroke::new(1.0, theme::ORANGE), StrokeKind::Inside);
    }
    let cy = rect.center().y;
    let (label, glyph) = if hot { (theme::ORANGE, theme::ORANGE) } else { (theme::TEXT, theme::DIM) };
    let mut x = rect.left() + 12.0;
    if !icon.is_empty() {
        ui.painter().text(Pos2::new(x + 8.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), ink(ui, glyph));
        x += 16.0 + 9.0;
    }
    let g = galley(ui, name, theme::glass_font(15.0), ink(ui, label));
    ui.painter().galley(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
    if !key.is_empty() {
        let kg = galley(ui, key, theme::glass_font(11.0), theme::DIM);
        let kr = Rect::from_min_size(Pos2::new(x + g.size().x + 8.0, cy - 9.0), Vec2::new((kg.size().x + 10.0).max(18.0), 18.0));
        kcap_at(ui, kr, kg, true);
    }
    let ctl = Rect::from_min_max(Pos2::new(rect.right() - 10.0 - ctl_w, rect.top()), Pos2::new(rect.right() - 10.0, rect.bottom()));
    (rect, ctl, r)
}

/// A toggle row: the check box on the right (`.check`). True when clicked.
pub fn row_check(ui: &mut Ui, icon: &str, name: &str, key: &str, on: bool) -> bool {
    let (_, ctl, r) = row_shell(ui, icon, name, key, Sense::click(), 22.0);
    if flat(ui.ctx()) {
        flat_ui::check_box(ui.painter(), Rect::from_center_size(Pos2::new(ctl.right() - 7.0, ctl.center().y), Vec2::splat(13.0)), on, r.hovered());
        return r.clicked();
    }
    let b = Rect::from_center_size(Pos2::new(ctl.right() - 10.0, ctl.center().y), Vec2::splat(20.0));
    if on {
        ui.painter().rect(b, 5.0, Color32::from_rgb(0x4d, 0xc1, 0xe9), Stroke::NONE, StrokeKind::Inside);
        let c = b.center();
        ui.painter().add(egui::Shape::line(vec![c + Vec2::new(-4.5, 0.5), c + Vec2::new(-1.0, 4.0), c + Vec2::new(4.5, -4.0)], Stroke::new(2.2, Color32::from_rgb(4, 36, 58))));
    } else {
        ui.painter().rect(b, 5.0, theme::white(0.08), Stroke::new(1.0, theme::line(0.5)), StrokeKind::Inside);
    }
    r.clicked()
}

/// An action row: its key cap and a play mark on the right. True when clicked.
pub fn row_action(ui: &mut Ui, icon: &str, name: &str, key: &str) -> bool {
    // the key cap is drawn on the right, not by `row_shell`: a harvest takes the first record of a row
    harvest_row(name, key);
    let (rect, ctl, r) = row_shell(ui, icon, name, "", Sense::click(), 120.0);
    let cy = rect.center().y;
    if flat(ui.ctx()) {
        // Blender's menu item: the shortcut dim at the right edge
        if !key.is_empty() {
            let c = if r.hovered() && ui.is_enabled() { Color32::from_rgb(0xdd, 0xe6, 0xf4) } else { theme::flat::DIM };
            ui.painter().text(Pos2::new(ctl.right(), cy), Align2::RIGHT_CENTER, key, theme::inter(11.0), ink(ui, c));
        }
        return r.clicked();
    }
    ui.painter().text(Pos2::new(ctl.right() - 6.0, cy), Align2::CENTER_CENTER, crate::icons::FORWARD, FontId::proportional(11.0), ink(ui, theme::DIM));
    if !key.is_empty() {
        let kg = galley(ui, key, theme::glass_font(11.0), theme::DIM);
        let w = (kg.size().x + 10.0).max(18.0);
        kcap_at(ui, Rect::from_min_size(Pos2::new(ctl.right() - 20.0 - w, cy - 9.0), Vec2::new(w, 18.0)), kg, true);
    }
    r.clicked()
}

/// A choice row: ◀ value ▶ on the right. -1 / 1 when a triangle was clicked.
pub fn row_choice(ui: &mut Ui, icon: &str, name: &str, key: &str, shown: &str, can_prev: bool, can_next: bool) -> i8 {
    let (_, ctl, r) = row_shell(ui, icon, name, key, Sense::hover(), 168.0);
    let mut out = 0;
    let cy = ctl.center().y;
    let (l, rr) = (Rect::from_center_size(Pos2::new(ctl.left() + 10.0, cy), Vec2::new(20.0, 24.0)), Rect::from_center_size(Pos2::new(ctl.right() - 10.0, cy), Vec2::new(20.0, 24.0)));
    let hot = r.hovered();
    let tint = hot.then_some(theme::ORANGE);
    for (rc, left, on, d) in [(l, true, can_prev, -1), (rr, false, can_next, 1)] {
        let tr = ui.interact(rc, r.id.with(("tri", left)), if on { Sense::click() } else { Sense::hover() });
        tri_at(ui, rc, left, !on, tr.hovered(), tint);
        if tr.clicked() {
            out = d;
        }
    }
    let g = galley(ui, shown, theme::glass_font(15.0), ink(ui, theme::WHITE));
    ui.painter().galley(Pos2::new(ctl.center().x - g.size().x / 2.0, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    out
}

/// A slider row: the slider and its value text on the right. `edit` draws the slider in the control's rect.
pub fn row_ctl(ui: &mut Ui, icon: &str, name: &str, key: &str, ctl_w: f32, edit: impl FnOnce(&mut Ui)) {
    let (_, ctl, _) = row_shell(ui, icon, name, key, Sense::hover(), ctl_w);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(ctl).layout(egui::Layout::right_to_left(egui::Align::Center)));
    edit(&mut c);
}

/// A list entry row (`lit` = the current one, blue). True when clicked.
pub fn row_item(ui: &mut Ui, icon: &str, name: &str, lit: bool) -> bool {
    row_item_r(ui, icon, name, lit).clicked()
}

/// A row of motorview's command search (#436): icon, name, the dim `hint` after it, the key cap on the right. `sel` =
/// the row the arrows picked (the orange rim, as hovered), `dim` = it does not run now.
pub fn cmd_row(ui: &mut Ui, icon: &str, name: &str, hint: &str, key: &str, sel: bool, dim: bool) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::cmd_row(ui, icon, name, hint, key, sel, dim);
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let p = ui.painter();
    let hot = sel || r.hovered();
    if hot {
        p.rect(rect, theme::RADIUS_TOOL, theme::ORANGE.gamma_multiply(0.05), Stroke::new(1.0, if sel { theme::ORANGE } else { theme::line(0.3) }), StrokeKind::Inside);
    }
    let fade = |c: Color32| if dim { c.gamma_multiply(0.5) } else { c };
    let (label, glyph) = if sel { (theme::ORANGE, theme::ORANGE) } else { (theme::TEXT, theme::DIM) };
    let cy = rect.center().y;
    p.text(Pos2::new(rect.left() + 20.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), fade(glyph));
    let x = rect.left() + 37.0;
    let mut right = rect.right() - 10.0;
    if !key.is_empty() {
        let kg = galley(ui, key, theme::glass_font(11.0), theme::DIM);
        let w = (kg.size().x + 10.0).max(18.0);
        kcap_at(ui, Rect::from_min_size(Pos2::new(right - w, cy - 9.0), Vec2::new(w, 18.0)), kg, true);
        right -= w + 10.0;
    }
    let g = galley(ui, name, theme::glass_font(15.0), fade(label));
    let p = ui.painter().with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(right, rect.bottom())));
    p.galley(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
    if !hint.is_empty() {
        let hg = galley(ui, hint, FontId::proportional(12.0), fade(theme::DIM));
        p.galley(Pos2::new(x + g.size().x + 10.0, cy - hg.size().y / 2.0), hg, Color32::PLACEHOLDER);
    }
    r
}

/// `row_item`, returning the row's response.
pub fn row_item_r(ui: &mut Ui, icon: &str, name: &str, lit: bool) -> Response {
    let (rect, ctl, r) = row_shell(ui, icon, name, "", Sense::click(), 20.0);
    if lit {
        ui.painter().circle_filled(Pos2::new(ctl.right() - 6.0, rect.center().y), 4.0, theme::S1);
    }
    r
}

// ---------------------------------------------------------------------------------------------
// Dock (phase 3): page rail, header, property search, sections, property rows and fields
// (`.rail`, `.insp-head`, `.search`, `.sect-h`, `.prow`, `.num`, `.vec`, `.swatch`, `.readout`)
// ---------------------------------------------------------------------------------------------

fn filter_id() -> Id {
    Id::unique("glass_ui::filter")
}

fn sect_hit_id() -> Id {
    Id::unique("glass_ui::section_hit")
}

fn reset_all_id() -> Id {
    Id::unique("glass_ui::reset_all")
}

/// The dock's property search text (kept lower case, trimmed); empty = every row shows.
pub fn set_filter(ctx: &Context, text: &str) {
    ctx.data_mut(|d| d.insert_temp(filter_id(), text.trim().to_lowercase()));
}

/// The search text set by `set_filter`.
pub fn filter(ctx: &Context) -> String {
    ctx.data(|d| d.get_temp::<String>(filter_id())).unwrap_or_default()
}

/// The page header's reset was clicked this pass: every section that has a reset button resets.
pub fn set_reset_all(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(reset_all_id(), on));
}

fn reset_tip_id() -> Id {
    Id::unique("glass_ui::reset_tip")
}

/// The hover text of the section reset buttons from here on (`None` = the default "reset this section").
pub fn set_reset_tip(ctx: &Context, tip: Option<&str>) {
    ctx.data_mut(|d| d.insert_temp(reset_tip_id(), tip.map(str::to_owned)));
}

fn reset_tip(ctx: &Context) -> String {
    ctx.data(|d| d.get_temp::<Option<String>>(reset_tip_id())).flatten().unwrap_or_else(|| "reset this section".into())
}

pub fn reset_all(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(reset_all_id()).unwrap_or(false))
}

/// A section starts: with a search text, its rows all show when the section's own name matches.
pub fn section_enter(ctx: &Context, title: &str) {
    let f = filter(ctx);
    ctx.data_mut(|d| d.insert_temp(sect_hit_id(), !f.is_empty() && title.to_lowercase().contains(&f)));
}

/// The section that started last (`section_enter`) matched the search by its own name.
pub fn section_matched(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(sect_hit_id()).unwrap_or(false))
}

/// A row or section seen by a harvest pass (motorview's command search, #436): `section` = the title of the section
/// it is drawn in ("" = none), `label` = the row's label ("" = the section itself), `key` = its key cap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Harvested {
    pub section: String,
    pub label: String,
    pub key: String,
}

thread_local! {
    /// the harvest running (`harvest_begin`): the section being drawn and what was seen
    static HARVEST: std::cell::RefCell<Option<(String, Vec<Harvested>)>> = const { std::cell::RefCell::new(None) };
}

/// Start recording the sections and rows drawn from now (`harvest_take` ends it). While it runs, a property row
/// (`prow`) is recorded and not drawn, a settings row (`row_shell`) is recorded and drawn, and a dock section
/// (`tune::section_counted`) records its title and runs its body unseen.
pub fn harvest_begin() {
    HARVEST.with(|h| *h.borrow_mut() = Some((String::new(), Vec::new())));
}

/// End the harvest: what it saw, in drawing order.
pub fn harvest_take() -> Vec<Harvested> {
    HARVEST.with(|h| h.borrow_mut().take()).map(|(_, v)| v).unwrap_or_default()
}

pub fn harvesting() -> bool {
    HARVEST.with(|h| h.borrow().is_some())
}

/// The harvest enters the section `title` ("" = leaves it): records it.
pub fn harvest_section(title: &str) {
    HARVEST.with(|h| {
        if let Some((cur, v)) = h.borrow_mut().as_mut() {
            title.clone_into(cur);
            if !title.is_empty() {
                v.push(Harvested { section: title.to_string(), label: String::new(), key: String::new() });
            }
        }
    });
}

/// Record a row while a harvest runs; true when one runs.
fn harvest_row(label: &str, key: &str) -> bool {
    HARVEST.with(|h| match h.borrow_mut().as_mut() {
        Some((cur, v)) => {
            if !label.is_empty() {
                v.push(Harvested { section: cur.clone(), label: label.to_string(), key: key.to_string() });
            }
            true
        }
        None => false,
    })
}

/// A row labelled `label` passes the property search (no search, its section matched, or the label matches). While a
/// harvest runs the row is recorded and not shown.
pub fn row_shown(ctx: &Context, label: &str) -> bool {
    if harvest_row(label, "") {
        return false;
    }
    let f = filter(ctx);
    f.is_empty() || ctx.data(|d| d.get_temp(sect_hit_id()).unwrap_or(false)) || label.to_lowercase().contains(&f)
}

/// The dock's icon rail item (`.rail .ri`, 36x36): the open page is orange with a bar on the card's edge.
pub fn rail_item(ui: &mut Ui, icon: &str, on: bool) -> Response {
    rail_item_sized(ui, icon, on, 36.0)
}

/// `rail_item` at `size` points square (motorworld's Properties tabs shrink to fit the pane, #793); the icon scales with it.
pub fn rail_item_sized(ui: &mut Ui, icon: &str, on: bool, size: f32) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::rail_item(ui, icon, on, size);
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, theme::RADIUS_TOOL as f32, theme::ORANGE.gamma_multiply(0.08));
        let x = rect.left() - 6.0;
        p.rect_filled(Rect::from_min_max(Pos2::new(x - 4.0, rect.top() + 8.0), Pos2::new(x + 2.0, rect.bottom() - 8.0)), 1.0, theme::ORANGE.gamma_multiply(0.18));
        p.rect_filled(Rect::from_min_max(Pos2::new(x, rect.top() + 8.0), Pos2::new(x + 2.0, rect.bottom() - 8.0)), 1.0, theme::ORANGE);
    } else if r.hovered() {
        p.rect_filled(rect, theme::RADIUS_TOOL as f32, theme::white(0.05));
    }
    let c = if on { theme::ORANGE } else if r.hovered() { theme::TEXT } else { theme::DIM };
    p.text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(size / 2.0), c);
    r
}

/// A hairline between two groups of rail items (`.rail .rs`).
pub fn rail_sep(ui: &mut Ui) {
    if flat(ui.ctx()) {
        return flat_ui::hsep(ui, 22.0, 3.0);
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(24.0, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::line(0.14));
    ui.add_space(4.0);
}

/// A small square header tool (`.insp-head .tools .lc`, 28x28); `on` = blue.
fn head_tool(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let hot = r.hovered();
    if hot {
        ui.painter().rect_filled(rect, 7.0, theme::white(0.06));
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), if hot { theme::TEXT } else { theme::DIM });
    r.on_hover_text(tip)
}

/// The dock header (`.insp-head`): the page icon (24), its name (Rajdhani Bold 22), a caption under it, and the
/// reset / close tools. `warn` tints the caption orange (a page whose settings are not drawn now, #432). Returns (reset
/// page, close).
pub fn dock_header(ui: &mut Ui, icon: &str, name: &str, sub: &str, warn: bool) -> (bool, bool) {
    let (mut reset, mut close) = (false, false);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);
        ui.add_space(6.0);
        ui.label(RichText::new(icon).size(24.0).color(theme::DIM));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(name.to_uppercase()).font(theme::glass_font(22.0)).color(theme::WHITE));
            if !sub.is_empty() {
                ui.label(RichText::new(sub.to_uppercase()).size(11.0).color(if warn { theme::ORANGE_TEXT } else { theme::DIM }));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            close = head_tool(ui, crate::icons::CLOSE, "close  [F11]").clicked();
            reset = head_tool(ui, crate::icons::RESET, "reset every section of this page").clicked();
        });
    });
    (reset, close)
}

/// The property search field (`.search`): the magnifier, the text, an ✕ to clear it; orange rim while it has the keys.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    search_with(ui, text, hint, crate::icons::SEARCH)
}

/// `search` with another icon (the outliner's filter funnel).
pub fn search_with(ui: &mut Ui, text: &mut String, hint: &str, icon: &str) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::search_with(ui, text, hint, icon);
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
    let bg = ui.painter().add(egui::Shape::Noop);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(10.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 8.0;
    child.label(RichText::new(icon).size(14.0).color(theme::DIM));
    let w = (child.available_width() - 24.0).max(20.0);
    let edit = egui::TextEdit::singleline(text).frame(egui::Frame::NONE).hint_text(RichText::new(hint).color(theme::TEXT.gamma_multiply(0.45))).desired_width(w).font(FontId::proportional(14.0));
    let r = child.add(edit);
    if !text.is_empty() && child.add(egui::Button::new(RichText::new(crate::icons::CLOSE).size(12.0).color(theme::DIM)).frame(false)).on_hover_text("clear").clicked() {
        text.clear();
    }
    let (fill, rim) = if r.has_focus() { (theme::FIELD, theme::ORANGE) } else { (theme::FIELD, theme::line(0.18)) };
    let mut shapes = vec![egui::Shape::rect_filled(rect, 8.0, fill), egui::Shape::rect_stroke(rect, 8.0, Stroke::new(1.0, rim), StrokeKind::Inside)];
    if r.has_focus() {
        shapes.push(egui::Shape::rect_stroke(rect.expand(2.0), 10.0, Stroke::new(2.0, theme::ORANGE.gamma_multiply(0.25)), StrokeKind::Outside));
    }
    ui.painter().set(bg, egui::Shape::Vec(shapes));
    r
}

/// A section header (`.sect-h`, 32 tall): chevron, icon, name (Rajdhani Bold 15), an optional count, the dashed
/// rule and a reset button. `open` is the section's state (a click on the header flips it). True when reset was clicked.
pub fn section_header(ui: &mut Ui, icon: &str, title: &str, count: Option<&str>, open: &mut bool, reset: bool) -> bool {
    if flat(ui.ctx()) {
        let tip = reset_tip(ui.ctx());
        return flat_ui::section_header(ui, title, count, open, reset, tip);
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect, 7.0, theme::white(0.04));
    }
    if r.clicked() {
        *open = !*open;
    }
    let cy = rect.center().y;
    let c = Pos2::new(rect.left() + 12.0, cy);
    let pts = if *open { vec![c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.0), c + Vec2::new(4.0, -2.0)] } else { vec![c + Vec2::new(-2.0, -4.0), c + Vec2::new(2.0, 0.0), c + Vec2::new(-2.0, 4.0)] };
    p.add(egui::Shape::line(pts, Stroke::new(1.6, theme::DIM)));
    p.text(Pos2::new(rect.left() + 34.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), theme::DIM);
    let name = galley(ui, title.to_uppercase(), theme::glass_font(15.0), theme::TEXT);
    let mut x = rect.left() + 50.0;
    p.galley(Pos2::new(x, cy - name.size().y / 2.0), name.clone(), Color32::PLACEHOLDER);
    x += name.size().x + 8.0;
    if let Some(n) = count {
        let g = galley(ui, n, FontId::proportional(11.0), theme::DIM);
        p.galley(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
        x += g.size().x + 8.0;
    }
    let end = rect.right() - if reset { 30.0 } else { 6.0 };
    if end > x + 8.0 {
        p.add(egui::Shape::dashed_line(&[Pos2::new(x + 4.0, cy), Pos2::new(end, cy)], Stroke::new(1.0, theme::line(0.28)), 6.0, 4.0));
    }
    let mut clicked = false;
    if reset {
        let b = Rect::from_center_size(Pos2::new(rect.right() - 16.0, cy), Vec2::splat(24.0));
        let br = ui.interact(b, r.id.with("reset"), Sense::click()).on_hover_text(reset_tip(ui.ctx()));
        let hot = br.hovered();
        if hot {
            ui.painter().rect_filled(b, 6.0, theme::ORANGE.gamma_multiply(0.08));
        }
        ui.painter().text(b.center(), Align2::CENTER_CENTER, crate::icons::RESET, FontId::proportional(13.0), if hot { theme::ORANGE } else { theme::DIM });
        clicked = br.clicked();
    }
    clicked
}

/// A small caption over a group of rows (the sub-headings of a page without sections), dim, capitals.
pub fn caption(ui: &mut Ui, text: &str) {
    if !filter(ui.ctx()).is_empty() {
        return;
    }
    if flat(ui.ctx()) {
        return flat_ui::caption(ui, text);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(text.to_uppercase()).size(11.0).color(theme::DIM));
    });
    ui.add_space(2.0);
}

/// A property row's height (`.prow`).
pub const PROW_H: f32 = 28.0;
/// The number field's size (`.num`).
pub const NUM_W: f32 = 92.0;
pub const NUM_H: f32 = 22.0;

fn rows_id() -> Id {
    Id::unique("glass_ui::rows")
}

/// Count the property rows drawn from now (`rows_drawn` reads it): a section tells whether the search left it any.
pub fn rows_begin(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(rows_id(), 0usize));
}

pub fn rows_drawn(ctx: &Context) -> usize {
    ctx.data(|d| d.get_temp(rows_id()).unwrap_or(0))
}

fn last_row_id() -> Id {
    Id::unique("glass_ui::last_row")
}

/// The line under a property row whose label took its own line (a long label over its fields): no label, drawn
/// only when that row was.
pub fn prow_cont(ui: &mut Ui, unit: Option<&str>, ctl: impl FnOnce(&mut Ui)) {
    if ui.ctx().data(|d| d.get_temp(last_row_id()).unwrap_or(true)) {
        prow(ui, "", false, unit, ctl);
        ui.ctx().data_mut(|d| d.insert_temp(last_row_id(), true));
    }
}

/// The room a property row leaves for its label before `ctl_w` points of controls (the unit column included).
pub fn label_room(ui: &Ui, ctl_w: f32) -> f32 {
    if flat(ui.ctx()) {
        // the flat label column cuts a long label instead of giving it its own line
        return f32::INFINITY;
    }
    ui.available_width() - 28.0 - 6.0 - ctl_w - 8.0
}

/// A row labelled `label` is about to be drawn: true when the search lets it show. A shown row is counted for its
/// section (`rows_drawn`) and remembered for `prow_cont`.
pub fn row_counted(ctx: &Context, label: &str) -> bool {
    let shown = row_shown(ctx, label);
    ctx.data_mut(|d| {
        d.insert_temp(last_row_id(), shown);
        if shown {
            *d.get_temp_mut_or_insert_with(rows_id(), || 0usize) += 1;
        }
    });
    shown
}

/// A row of an egui `Grid` (the Cine page's rows): the label, `ctl`, then `end_row`, drawn only when the search lets
/// the row show, so the grid stays aligned.
pub fn grid_row(ui: &mut Ui, label: &str, ctl: impl FnOnce(&mut Ui)) {
    if row_counted(ui.ctx(), label) {
        ui.label(label);
        ctl(ui);
        ui.end_row();
    }
}

/// Content that is not a row (notes, lists, buttons) shows when there is no search or its section's own name matched.
/// While a harvest runs it is hidden, like a row.
pub fn unfiltered(ctx: &Context) -> bool {
    !harvesting() && (filter(ctx).is_empty() || section_matched(ctx))
}

/// A property row (`.prow`, 28 tall): the label on the left with the orange "changed from the file" dot before it,
/// the control right-aligned, then the `unit` column (None = no unit column, as the swatch rows). A row the search
/// text does not match is not drawn.
pub fn prow(ui: &mut Ui, label: &str, modified: bool, unit: Option<&str>, ctl: impl FnOnce(&mut Ui)) {
    prow_at(ui, label, modified, unit, false, ctl);
}

/// A property row whose value is a line of text (`.prow` with a dim, truncated value): the text gets only the room
/// right of the label, the full text is the hover.
pub fn text_prow(ui: &mut Ui, label: &str, text: &str) {
    prow_at(ui, label, false, None, true, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(text).color(theme::DIM)).truncate()).on_hover_text(text);
    });
}

/// `prow`; with `after_label` the controls get the room right of the label only (for controls that fill what they
/// are given, such as a truncating label), else the whole row (a wide control then draws over the label).
fn prow_at(ui: &mut Ui, label: &str, modified: bool, unit: Option<&str>, after_label: bool, ctl: impl FnOnce(&mut Ui)) {
    if !row_counted(ui.ctx(), label) {
        return;
    }
    if flat(ui.ctx()) {
        // the control column is right of the label already
        return flat_ui::prow(ui, label, modified, unit, ctl);
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PROW_H), Sense::hover());
    let p = ui.painter();
    if ui.rect_contains_pointer(rect) {
        p.rect_filled(rect, 7.0, theme::white(0.035));
    }
    let cy = rect.center().y;
    if modified {
        p.circle_filled(Pos2::new(rect.left() + 17.0, cy), 3.0, theme::ORANGE_TEXT);
        p.circle_filled(Pos2::new(rect.left() + 17.0, cy), 5.0, theme::ORANGE.gamma_multiply(0.22));
    }
    let g = galley(ui, label, FontId::proportional(14.0), theme::TEXT);
    let label_w = g.size().x;
    p.galley(Pos2::new(rect.left() + 28.0, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    let mut room = rect.shrink2(Vec2::new(6.0, 0.0));
    if after_label {
        room.min.x = (rect.left() + 28.0 + label_w + 8.0).min(room.max.x);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(egui::Layout::right_to_left(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 4.0;
    if let Some(u) = unit {
        let (ur, _) = child.allocate_exact_size(Vec2::new(30.0, PROW_H), Sense::hover());
        child.painter().text(Pos2::new(ur.left() + 6.0, cy), Align2::LEFT_CENTER, u, FontId::proportional(11.0), theme::DIM);
    }
    ctl(&mut child);
}

/// A number field (`.num`, 92x22): mono value, a 2 pt range bar along the bottom when `range` is given, an orange
/// rim when `modified`. Drags and steps with the wheel like `gui::wheel_drag`.
pub fn num_field(ui: &mut Ui, v: &mut f32, speed: f32, range: Option<std::ops::RangeInclusive<f32>>, modified: bool) -> Response {
    num_at(ui, NUM_W, v, speed, range, modified, None)
}

fn num_at(ui: &mut Ui, w: f32, v: &mut f32, speed: f32, range: Option<std::ops::RangeInclusive<f32>>, modified: bool, axis: Option<(&str, Color32)>) -> Response {
    num_sfx(ui, w, v, speed, range, modified, axis, "")
}

/// `ui.scope` for one widget of about `size`, that still wraps in a `horizontal_wrapped` strip (#688): a scope skips the
/// line wrap there and overshoots the strip's width, so under a wrapping layout the widget is allocated at its size
/// first. Elsewhere it is exactly `ui.scope` (the dock rows stay as they were).
fn scope_wrap(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    if ui.layout().main_wrap {
        let layout = *ui.layout();
        ui.allocate_ui_with_layout(size, layout, add).inner
    } else {
        ui.scope(add).inner
    }
}
/// `num_at` with a suffix after the value (`4.0 m`).
#[allow(clippy::too_many_arguments)]
fn num_sfx(ui: &mut Ui, w: f32, v: &mut f32, speed: f32, range: Option<std::ops::RangeInclusive<f32>>, modified: bool, axis: Option<(&str, Color32)>, suffix: &str) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::num(ui, w, v, speed, range, modified, suffix, egui::epaint::CornerRadius::same(theme::flat::R));
    }
    let bar = range.clone();
    let r = scope_wrap(ui, Vec2::new(w, NUM_H), |ui| {
            ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
            ui.spacing_mut().interact_size = Vec2::new(w, NUM_H);
            crate::gui::wheel_drag(ui, v, range, |d| d.speed(speed).max_decimals(3).suffix(suffix))
        });
    let rect = r.rect;
    let p = ui.painter();
    if let Some(rg) = bar {
        let (lo, hi) = (*rg.start(), *rg.end());
        if hi > lo {
            let f = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
            p.rect_filled(Rect::from_min_max(Pos2::new(rect.left() + 3.0, rect.bottom() - 3.0), Pos2::new(rect.left() + 3.0 + (rect.width() - 6.0) * f, rect.bottom() - 1.0)), 1.0, s1(0.55));
        }
    }
    if modified {
        p.rect_stroke(rect, theme::RADIUS_FIELD as f32, Stroke::new(1.0, theme::ORANGE_TEXT.gamma_multiply(0.45)), StrokeKind::Inside);
    }
    if let Some((letter, c)) = axis {
        p.text(Pos2::new(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, letter, theme::glass_font(11.0), c);
    }
    r
}

/// An X / Y / Z field row body (`.vec`): three 76 wide fields with the axis letters tinted. `orig` marks the
/// components that differ from the file. True when one changed. Add inside `prow` (right to left).
pub fn vec3_field(ui: &mut Ui, v: &mut glam::Vec3, speed: f32, orig: Option<glam::Vec3>) -> bool {
    if flat(ui.ctx()) {
        return flat_ui::vec3(ui, v, speed, orig);
    }
    let mut ch = false;
    let (x, y, z) = (&mut v.x, &mut v.y, &mut v.z);
    // right to left: Z first
    for (i, c, letter) in [(2, z, "Z"), (1, y, "Y"), (0, x, "X")] {
        let modified = orig.is_some_and(|o| [o.x, o.y, o.z][i] != *c);
        ch |= num_at(ui, 76.0, c, speed, None, modified, Some((letter, theme::AXIS[i]))).changed();
    }
    ch
}

/// A colour swatch row body (`.swatch` 44x20 and its hex value). True when the colour changed.
pub fn swatch_field(ui: &mut Ui, rgb: &mut [u8; 3]) -> bool {
    let ch = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size = Vec2::new(44.0, 20.0);
            egui::color_picker::color_edit_button_srgb(ui, rgb).changed()
        })
        .inner;
    ui.label(RichText::new(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])).font(FontId::monospace(12.0)).color(theme::DIM));
    ch
}

/// `swatch_field` without the hex text (the hex is the swatch's hover text): for a strip short of room (#688). True when changed.
pub fn swatch_only(ui: &mut Ui, rgb: &mut [u8; 3]) -> bool {
    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    let r = scope_wrap(ui, Vec2::new(44.0, 20.0), |ui| {
        ui.spacing_mut().interact_size = Vec2::new(44.0, 20.0);
        egui::color_picker::color_edit_button_srgb(ui, rgb)
    });
    r.on_hover_text(hex).changed()
}

/// A slider row: the label and its slider with the value field (`.prow` + the sector-1 rail). A label's "(…)" part
/// is the hover text. True when changed.
pub fn slider_row<N: egui::emath::Numeric>(ui: &mut Ui, label: &str, v: &mut N, range: std::ops::RangeInclusive<N>) -> bool {
    slider_row_at(ui, label, v, range, false, None)
}

/// `slider_row` with the orange "changed" dot while the value differs from `default`.
pub fn slider_row_d<N: egui::emath::Numeric>(ui: &mut Ui, label: &str, v: &mut N, range: std::ops::RangeInclusive<N>, default: N) -> bool {
    let modified = *v != default;
    slider_row_at(ui, label, v, range, modified, Some(default))
}

/// A slider row; `default` = what a double-click puts back in the flat look (`flat_ui::drag_number`).
fn slider_row_at<N: egui::emath::Numeric>(ui: &mut Ui, label: &str, v: &mut N, range: std::ops::RangeInclusive<N>, modified: bool, default: Option<N>) -> bool {
    let (name, tip) = match label.split_once(" (") {
        Some((n, t)) => (n, Some(t.trim_end_matches(')'))),
        None => (label, None),
    };
    let mut ch = false;
    if flat(ui.ctx()) {
        prow(ui, &cap_first(name), modified, None, |ui| {
            let r = flat_ui::drag_number(ui, v, range, default);
            ch = r.changed();
            if let Some(t) = tip {
                r.on_hover_text(t);
            }
        });
        return ch;
    }
    prow(ui, &cap_first(name), modified, None, |ui| {
        ui.spacing_mut().slider_width = 96.0;
        let r = crate::gui::wheel_slider(ui, v, range, |s| s);
        ch = r.changed();
        if let Some(t) = tip {
            r.on_hover_text(t);
        }
    });
    ch
}

/// `abc` -> `Abc`.
pub fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// A live readout chip (`.readout .r`): the value in mono over nothing, its caption after it.
pub fn chip(ui: &mut Ui, value: &str, caption: &str) -> Response {
    let v = galley(ui, value, FontId::monospace(13.0), theme::WHITE);
    let c = galley(ui, caption.to_uppercase(), FontId::proportional(10.0), theme::DIM);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(v.size().x + c.size().x + 5.0 + 18.0, 24.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, 7.0, theme::TILE, Stroke::new(1.0, theme::line(0.12)), StrokeKind::Inside);
    p.galley(Pos2::new(rect.left() + 9.0, rect.center().y - v.size().y / 2.0), v.clone(), Color32::PLACEHOLDER);
    p.galley(Pos2::new(rect.left() + 9.0 + v.size().x + 5.0, rect.center().y - c.size().y / 2.0 + 0.5), c, Color32::PLACEHOLDER);
    r
}

/// A clickable chip (motortex #517: a texture of the object on the stage): the text in mono on a tile, orange text and
/// rim when `on` (where you are).
pub fn chip_btn(ui: &mut Ui, text: &str, on: bool) -> Response {
    let g = galley(ui, text, FontId::monospace(12.0), if on { theme::ORANGE_TEXT } else { theme::TEXT });
    let (rect, r) = ui.allocate_exact_size(Vec2::new(g.size().x + 18.0, 24.0), Sense::click());
    let p = ui.painter();
    let rim = if on { theme::ORANGE } else if r.hovered() { theme::line(0.32) } else { theme::line(0.14) };
    p.rect(rect, 7.0, if r.hovered() { theme::GLASS } else { theme::TILE }, Stroke::new(1.0, rim), StrokeKind::Inside);
    p.galley(Pos2::new(rect.left() + 9.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    r
}

/// A box that opens a glass popup under it (#687: the lamp strip's LIGHT): its text in caps, a ▾, the orange changed dot
/// when `modified`, the orange rim while open. `body` draws the popup (property rows, `prow`) at `width`; it closes on a
/// press outside or Esc. `hold` keeps it open (a headless shot). Returns the box's response.
pub fn popup_btn(ui: &mut Ui, text: &str, modified: bool, hold: bool, width: f32, body: impl FnOnce(&mut Ui)) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::popup_btn(ui, text, modified, hold, width, body);
    }
    let g = galley(ui, text.to_uppercase(), FontId::proportional(11.0), theme::TEXT);
    let dot = if modified { 12.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(10.0 + dot + g.size().x + 8.0 + 14.0 + 8.0, 28.0), Sense::click());
    let id = egui::Popup::default_response_id(&resp);
    if hold {
        egui::Popup::open_id(ui.ctx(), id);
    }
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let p = ui.painter();
    let rim = if open { theme::ORANGE } else if resp.hovered() { theme::line(0.32) } else { theme::line(0.16) };
    p.rect(rect, theme::RADIUS_TOOL, Color32::from_rgba_unmultiplied(2, 8, 18, 89), Stroke::new(1.0, rim), StrokeKind::Inside);
    let cy = rect.center().y;
    if modified {
        p.circle_filled(Pos2::new(rect.left() + 13.0, cy), 3.0, theme::ORANGE_TEXT);
        p.circle_filled(Pos2::new(rect.left() + 13.0, cy), 5.0, theme::ORANGE.gamma_multiply(0.22));
    }
    p.galley(Pos2::new(rect.left() + 10.0 + dot, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    let chev = if open || resp.hovered() { theme::ORANGE } else { theme::DIM };
    p.text(Pos2::new(rect.right() - 8.0 - 7.0, cy), Align2::CENTER_CENTER, crate::icons::CHEVRON_DOWN, FontId::proportional(14.0), chev);
    let close = if hold { egui::PopupCloseBehavior::IgnoreClicks } else { egui::PopupCloseBehavior::CloseOnClickOutside };
    // the menu's own style flattens the number fields: the glass style stays
    egui::Popup::menu(&resp).style(egui::style::StyleModifier::default()).width(width).close_behavior(close).show(|ui| {
        ui.set_min_width(width);
        body(ui);
    });
    resp
}

/// A small text button for a dock card (motortex #517 phase 4: Apply, Save as, Copy look): icon and text on a tile, 26
/// tall; `accent` = orange text and rim (the main action of its row). Dimmed and silent while the `ui` is disabled.
pub fn text_btn(ui: &mut Ui, icon: &str, text: &str, accent: bool) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::button(ui, icon, text, accent, None);
    }
    let on = ui.is_enabled();
    let g = galley(ui, text, theme::glass_font(14.0), Color32::PLACEHOLDER);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(g.size().x + 44.0, 26.0), if on { Sense::click() } else { Sense::hover() });
    let hot = on && (r.hovered() || r.is_pointer_button_down_on());
    let (col, rim) = if !on {
        (theme::DIM.gamma_multiply(0.5), theme::line(0.10))
    } else if accent {
        (theme::ORANGE_TEXT, theme::ORANGE)
    } else {
        (if hot { theme::WHITE } else { theme::TEXT }, theme::line(if hot { 0.40 } else { 0.18 }))
    };
    let p = ui.painter();
    p.rect(rect, 8.0, if hot { theme::white(0.12) } else { theme::white(0.06) }, Stroke::new(1.0, rim), StrokeKind::Inside);
    p.text(Pos2::new(rect.left() + 15.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(14.0), col);
    let g = galley(ui, text, theme::glass_font(14.0), col);
    ui.painter().galley(Pos2::new(rect.left() + 29.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    r
}

/// An active filter as a chip (motortex #517: the object the texture list is cut down to): icon, the text in mono,
/// a close cross at the end. True when the cross (or the chip) is clicked.
pub fn filter_chip(ui: &mut Ui, icon: &str, text: &str) -> Response {
    let g = galley(ui, text, FontId::monospace(12.0), theme::ORANGE_TEXT);
    let w = (g.size().x + 64.0).min(ui.available_width().max(60.0));
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    let p = ui.painter();
    p.rect(rect, 7.0, theme::ORANGE.gamma_multiply(0.08), Stroke::new(1.0, theme::ORANGE), StrokeKind::Inside);
    p.text(Pos2::new(rect.left() + 14.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), theme::ORANGE_TEXT);
    let cross = Pos2::new(rect.right() - 13.0, rect.center().y);
    p.text(cross, Align2::CENTER_CENTER, crate::icons::CLOSE, FontId::proportional(13.0), if r.hovered() { theme::WHITE } else { theme::DIM });
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 26.0, rect.top()), Pos2::new(rect.right() - 26.0, rect.bottom()));
    p.with_clip_rect(clip).galley(Pos2::new(clip.left(), rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    r
}

/// A miniature in a grid (motortex #517 objects, rimshop's browser tiles): the picture (a tile while it is missing) at
/// `side` points, the label under it, truncated; orange rim and label when `on` (where you are), a faint rim on hover.
/// `dot` = a sector-1 blue dot at the picture's corner (done).
pub fn thumb_tile(ui: &mut Ui, side: f32, image: Option<egui::TextureId>, label: &str, on: bool, dot: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(side, side + 18.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let img = Rect::from_min_size(rect.min, Vec2::splat(side));
    let p = ui.painter();
    match image {
        Some(id) => {
            p.image(id, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.rect_filled(img, 6.0, theme::TILE);
        }
    }
    let rim = if on { Stroke::new(2.0, theme::ORANGE) } else if r.hovered() { Stroke::new(1.0, theme::line(0.5)) } else { Stroke::new(1.0, theme::line(0.14)) };
    p.rect_stroke(img, 6.0, rim, StrokeKind::Inside);
    if dot {
        let c = img.right_top() + Vec2::new(-9.0, 9.0);
        p.circle_filled(c, 4.5, Color32::from_black_alpha(190));
        p.circle_filled(c, 3.0, s1(1.0));
    }
    let colour = if on { theme::ORANGE_TEXT } else { theme::TEXT };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::proportional(12.5), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(side);
    let g = p.layout_job(job);
    p.galley(Pos2::new(img.left(), img.bottom() + 2.0), g, colour);
    r
}

// ---------------------------------------------------------------------------------------------
// Status bar parts (`.status`)
// ---------------------------------------------------------------------------------------------

/// One part of the status bar's hint: a key cap, plain text, or the bold mode name.
#[derive(Clone, Debug, PartialEq)]
pub enum HintPart {
    Key(String),
    Text(String),
    Head(String),
}

/// A hint written as `*MODE* [LMB] place [Shift] snap`: `[…]` is a key cap, `*…*` the bold mode name, the rest text.
pub fn hint(s: &str) -> Vec<HintPart> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let next = rest.find(['[', '*']).unwrap_or(rest.len());
        if next > 0 {
            let t = rest[..next].trim();
            if !t.is_empty() {
                out.push(HintPart::Text(t.to_string()));
            }
            rest = &rest[next..];
            continue;
        }
        let close = if rest.starts_with('[') { ']' } else { '*' };
        match rest[1..].find(close) {
            Some(e) => {
                let inner = rest[1..1 + e].to_string();
                out.push(if close == ']' { HintPart::Key(inner) } else { HintPart::Head(inner) });
                rest = &rest[e + 2..];
            }
            None => {
                out.push(HintPart::Text(rest.to_string()));
                break;
            }
        }
    }
    out
}

/// The hint's parts as plain text (tests, logs).
pub fn hint_text(parts: &[HintPart]) -> String {
    parts.iter().map(|p| match p {
        HintPart::Key(k) => format!("[{k}]"),
        HintPart::Text(t) | HintPart::Head(t) => t.clone(),
    }).collect::<Vec<_>>().join(" ")
}

/// `hint_row` in at most `max_w` points: a wider hint shows its leading whole groups and a "…" whose hover text is the
/// whole hint (#727). A group is a run of key caps with the text after it, or the mode name alone.
pub fn hint_row_fit(ui: &mut Ui, parts: &[HintPart], max_w: f32) {
    let gap = ui.spacing().item_spacing.x;
    let mut prev_text = false;
    // what each part takes of the row, the spacing after it included
    let hf = hint_fonts(ui.ctx());
    let advances: Vec<f32> = parts
        .iter()
        .map(|part| {
            let width = |t: &str, font: FontId| galley(ui, t, font, theme::TEXT).size().x;
            let w = match part {
                HintPart::Key(k) => kcap_width(width(k, hf.key.clone())) + if prev_text { 10.0 } else { 0.0 },
                HintPart::Text(t) => width(t, hf.text.clone()),
                HintPart::Head(t) => width(&(hf.head_case)(t), hf.head.clone()),
            };
            prev_text = matches!(part, HintPart::Text(_));
            w + gap
        })
        .collect();
    if advances.iter().sum::<f32>() <= max_w {
        hint_row(ui, parts);
        return;
    }
    let more = galley(ui, "…", hf.text.clone(), theme::DIM).size().x + gap;
    if more > max_w {
        return;
    }
    hint_row(ui, &parts[..hint_cut(parts, &advances, max_w - more)]);
    ui.label(RichText::new("…").font(hf.text).color(hf.text_col)).on_hover_text(hint_text(parts));
}

/// The status hint's fonts and colours: Glass, or the flat look's (#793: Inter, the head in its own case).
struct HintFonts {
    key: FontId,
    text: FontId,
    text_col: Color32,
    head: FontId,
    head_col: Color32,
    head_case: fn(&str) -> String,
}

fn hint_fonts(ctx: &Context) -> HintFonts {
    if flat(ctx) {
        HintFonts { key: theme::inter_semi(10.0), text: theme::inter(11.0), text_col: theme::flat::LABEL, head: theme::inter_semi(11.0), head_col: theme::flat::TEXT, head_case: |t| cap_first(&t.to_lowercase()) }
    } else {
        HintFonts { key: theme::glass_font(11.0), text: FontId::proportional(13.0), text_col: theme::DIM, head: theme::glass_font(13.0), head_col: theme::TEXT, head_case: |t| t.to_uppercase() }
    }
}

/// How many leading parts fit in `max_w` by their `advances`, cut only between groups (never after a key cap).
fn hint_cut(parts: &[HintPart], advances: &[f32], max_w: f32) -> usize {
    let (mut used, mut cut) = (0.0, 0);
    for (i, (part, w)) in parts.iter().zip(advances).enumerate() {
        used += w;
        if used > max_w {
            break;
        }
        if !matches!(part, HintPart::Key(_)) {
            cut = i + 1;
        }
    }
    cut
}

/// Draw a hint left to right: key caps, text, the bold mode name.
pub fn hint_row(ui: &mut Ui, parts: &[HintPart]) {
    let mut prev_text = false;
    for part in parts {
        match part {
            HintPart::Key(k) => {
                if prev_text {
                    ui.add_space(10.0);
                }
                kcap(ui, k, false);
                prev_text = false;
            }
            HintPart::Text(t) => {
                let hf = hint_fonts(ui.ctx());
                ui.label(RichText::new(t).font(hf.text).color(hf.text_col));
                prev_text = true;
            }
            HintPart::Head(t) => {
                let hf = hint_fonts(ui.ctx());
                ui.label(RichText::new((hf.head_case)(t)).font(hf.head).color(hf.head_col));
                prev_text = false;
            }
        }
    }
}

/// A 1 x 14 pt separator of the status bar (`.status .sep`).
pub fn status_sep(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 14.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, if flat(ui.ctx()) { theme::flat::HAIR_HI } else { theme::line(0.18) });
}

// ---------------------------------------------------------------------------------------------
// World Editor and requester (phase 4): palette tools, the options strip's pieces, outliner rows, requester buttons
// ---------------------------------------------------------------------------------------------

/// A tool of the World palette (`#palette .tool.sm`, 42x40): the icon alone. `on` = lit blue (the gizmo mode), `armed`
/// = orange with a glow (the place tool in use).
pub fn tool_sm(ui: &mut Ui, icon: &str, on: bool, armed: bool) -> Response {
    tool_sized(ui, icon, on, armed, Vec2::new(42.0, 40.0))
}

/// `tool_sm` at any `size` (motorworld's docked toolbar column, #793).
pub fn tool_sized(ui: &mut Ui, icon: &str, on: bool, armed: bool, size: Vec2) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::tool(ui, icon, on, armed, size);
    }
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let hot = (r.hovered() || r.is_pointer_button_down_on()) && ui.is_enabled();
    let (fill, rim) = match (armed, on, hot) {
        (true, _, _) => (theme::ORANGE.gamma_multiply(0.08), theme::ORANGE),
        (_, true, _) => (s1(if hot { 0.2 } else { 0.14 }), s1(0.75)),
        (_, _, true) => (theme::white(0.05), theme::line(0.32)),
        _ => (Color32::TRANSPARENT, Color32::TRANSPARENT),
    };
    let c = if armed { theme::ORANGE } else if on { theme::S1 } else { theme::TEXT };
    ui.painter().rect(rect, theme::RADIUS_TOOL, fill, Stroke::new(1.0, rim), StrokeKind::Inside);
    if armed {
        // `text-shadow: 0 0 8px` of the armed icon
        ui.painter().circle_filled(rect.center(), 9.0, theme::ORANGE.gamma_multiply(0.12));
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional((size.y * 0.45).min(18.0)), ink(ui, c));
    r
}

/// The hairline between the palette's groups (`width` x 1 with 5 pt above and below).
pub fn palette_sep(ui: &mut Ui, width: f32) {
    if flat(ui.ctx()) {
        return flat_ui::hsep(ui, width.min(22.0), 4.0);
    }
    ui.add_space(5.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::line(0.14));
    ui.add_space(5.0);
}

/// A dim caption of the options strip (`.cap`: 11 pt, capitals).
pub fn cap_label(ui: &mut Ui, text: &str) -> Response {
    if flat(ui.ctx()) {
        return flat_ui::cap_label(ui, text);
    }
    ui.label(RichText::new(text.to_uppercase()).font(FontId::proportional(11.0)).color(theme::DIM))
}

/// A number field of any width with its unit inside the strip (`.num` 60-76 wide): a range gives the bar.
pub fn num_w(ui: &mut Ui, w: f32, v: &mut f32, speed: f32, range: Option<std::ops::RangeInclusive<f32>>, suffix: &str) -> Response {
    num_sfx(ui, w, v, speed, range, false, None, suffix)
}

/// `num_w` for a count: whole numbers with the range bar.
pub fn num_count(ui: &mut Ui, w: f32, v: &mut usize, range: std::ops::RangeInclusive<usize>) -> Response {
    if flat(ui.ctx()) {
        // the drag-number field fills its row or keeps the strip's width
        return flat_ui::drag_number_w(ui, w, v, range, None);
    }
    let (lo, hi) = (*range.start(), *range.end());
    let r = ui
        .scope(|ui| {
            ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
            ui.spacing_mut().interact_size = Vec2::new(w, NUM_H);
            crate::gui::wheel_drag(ui, v, Some(range), |d| d)
        })
        .inner;
    if hi > lo {
        let f = ((*v - lo) as f32 / (hi - lo) as f32).clamp(0.0, 1.0);
        let rect = r.rect;
        ui.painter().rect_filled(Rect::from_min_max(Pos2::new(rect.left() + 3.0, rect.bottom() - 3.0), Pos2::new(rect.left() + 3.0 + (rect.width() - 6.0) * f, rect.bottom() - 1.0)), 1.0, s1(0.55));
    }
    r
}

/// An outliner kind header (`.ol-kind`, 28 tall): chevron, icon, name in capitals, the count. Returns its response
/// (a click flips the group); `open` draws the chevron down.
pub fn kind_header(ui: &mut Ui, open: bool, icon: &str, name: &str, count: usize) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect, 7.0, theme::white(0.04));
    }
    let cy = rect.center().y;
    let c = Pos2::new(rect.left() + 14.0, cy);
    let pts = if open { vec![c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.0), c + Vec2::new(4.0, -2.0)] } else { vec![c + Vec2::new(-2.0, -4.0), c + Vec2::new(2.0, 0.0), c + Vec2::new(-2.0, 4.0)] };
    ui.painter().add(egui::Shape::line(pts, Stroke::new(1.6, theme::DIM)));
    ui.painter().text(Pos2::new(rect.left() + 34.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(14.0), theme::DIM);
    let g = galley(ui, name.to_uppercase(), theme::glass_font(13.0), theme::TEXT);
    ui.painter().galley(Pos2::new(rect.left() + 50.0, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
    let n = galley(ui, count.to_string(), FontId::proportional(12.0), theme::DIM);
    ui.painter().galley(Pos2::new(rect.left() + 50.0 + g.size().x + 8.0, cy - n.size().y / 2.0), n, Color32::PLACEHOLDER);
    r
}

/// An outliner piece row (`.ol-row`, 26 tall): the eye, the name, the size in mono on the right. `sel` = the orange rim,
/// `hidden` = dimmed. Returns (the row, the eye was clicked).
pub fn piece_row(ui: &mut Ui, hidden: bool, sel: bool, name: &str, meta: &str) -> (Response, bool) {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
    let fade = if hidden { 0.45 } else { 1.0 };
    if sel {
        ui.painter().rect(rect, 7.0, theme::ORANGE.gamma_multiply(0.06), Stroke::new(1.0, theme::ORANGE), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 7.0, theme::white(0.04));
    }
    let cy = rect.center().y;
    let eye_r = Rect::from_center_size(Pos2::new(rect.left() + 43.0, cy), Vec2::new(22.0, 24.0));
    let eye = ui.interact(eye_r, r.id.with("eye"), Sense::click()).on_hover_text("hide while editing (not saved)");
    ui.painter().text(eye_r.center(), Align2::CENTER_CENTER, if hidden { crate::icons::EYE_OFF } else { crate::icons::EYE }, FontId::proportional(13.0), if eye.hovered() { theme::TEXT } else { theme::DIM }.gamma_multiply(fade));
    let c = if sel { theme::ORANGE } else { theme::TEXT }.gamma_multiply(fade);
    let g = galley(ui, name, theme::glass_font(14.0), c);
    ui.painter().galley(Pos2::new(rect.left() + 60.0, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    if !meta.is_empty() {
        let m = galley(ui, meta, FontId::monospace(11.5), theme::DIM.gamma_multiply(fade));
        ui.painter().galley(Pos2::new(rect.right() - 8.0 - m.size().x, cy - m.size().y / 2.0), m, Color32::PLACEHOLDER);
    }
    (r, eye.clicked())
}

/// motorworld's Outliner ground (#793, the mockup's `--c-list`) and its odd rows (`--c-list-alt`).
pub const TREE_BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
const TREE_ALT: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
/// The selected row (the mockup's `.orow.sel.active`) and its dimmed parts.
const TREE_SEL: Color32 = Color32::from_rgb(0x3f, 0x5f, 0x9f);
const TREE_SEL_DIM: Color32 = Color32::from_rgb(0xcf, 0xd9, 0xee);
/// A tree row's height and the indent of one depth step (the mockup's `.orow`).
pub const TREE_ROW_H: f32 = 20.0;
const TREE_INDENT: f32 = 14.0;

/// One row of motorworld's Outliner tree (`tree_row`).
pub struct TreeRow<'a> {
    pub depth: u8,
    /// a group: Some(open) draws the fold triangle; an item: None
    pub open: Option<bool>,
    pub icon: &'a str,
    pub name: &'a str,
    /// a group's count, beside the name
    pub count: Option<usize>,
    /// right-hand text (dim)
    pub meta: &'a str,
    /// the eye at the right edge: Some(hidden); None: no eye
    pub hidden: Option<bool>,
    pub sel: bool,
    /// the odd row's lighter ground
    pub zebra: bool,
}

/// What a `tree_row` click hit: the row, its fold triangle, its eye.
pub struct TreeHit {
    pub row: Response,
    pub tri: bool,
    pub eye: bool,
}

/// A row of motorworld's Outliner (#793, the mockup's `.orow`, 20 tall, zebra): fold triangle, icon, name, count, meta
/// on the right, then the eye. Flat colours of the mockup (no Glass look: motorview has no tree). The name and count keep
/// their width; the meta takes what is left and is cut at its end with an ellipsis (#832, hover shows it whole).
pub fn tree_row(ui: &mut Ui, r: &TreeRow<'_>) -> TreeHit {
    let (rect, row) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TREE_ROW_H), Sense::click());
    let p = ui.painter().clone();
    let bg = if r.sel { TREE_SEL } else if row.hovered() { Color32::from_rgb(0x2a, 0x2a, 0x2a) } else if r.zebra { TREE_ALT } else { TREE_BG };
    p.rect_filled(rect, 0.0, bg);
    let fade = if r.hidden == Some(true) { 0.45 } else { 1.0 };
    let (text, dim) = if r.sel { (Color32::WHITE, TREE_SEL_DIM) } else { (Color32::from_rgb(0xdc, 0xdc, 0xdc), Color32::from_rgb(0x9a, 0x9a, 0x9a)) };
    let (text, dim) = (text.gamma_multiply(fade), dim.gamma_multiply(fade));
    let cy = rect.center().y;
    let mut x = rect.left() + 6.0 + f32::from(r.depth) * TREE_INDENT;
    let mut tri = false;
    if let Some(open) = r.open {
        let tr = Rect::from_center_size(Pos2::new(x + 5.0, cy), Vec2::new(14.0, TREE_ROW_H));
        let t = ui.interact(tr, row.id.with("tri"), Sense::click());
        tri = t.clicked();
        let c = tr.center();
        let pts = if open { vec![c + Vec2::new(-3.5, -1.5), c + Vec2::new(0.0, 2.0), c + Vec2::new(3.5, -1.5)] } else { vec![c + Vec2::new(-1.5, -3.5), c + Vec2::new(2.0, 0.0), c + Vec2::new(-1.5, 3.5)] };
        p.add(egui::Shape::line(pts, Stroke::new(1.4, if t.hovered() { text } else { dim })));
    }
    x += 15.0;
    p.text(Pos2::new(x + 6.5, cy), Align2::CENTER_CENTER, r.icon, FontId::proportional(13.0), dim);
    x += 18.0;
    let (name_font, small_font) = if flat(ui.ctx()) { (theme::inter(12.0), theme::inter(11.0)) } else { (FontId::proportional(13.0), FontId::proportional(11.0)) };
    // the eye from the right; then the name and its count (always whole when they fit the row); the meta gets what is left
    // and is cut at its END with an ellipsis (#832, full text on hover)
    let mut right = rect.right() - 6.0;
    let mut eye = false;
    if let Some(hidden) = r.hidden {
        let er = Rect::from_center_size(Pos2::new(right - 8.0, cy), Vec2::new(18.0, TREE_ROW_H));
        let e = ui.interact(er, row.id.with("eye"), Sense::click()).on_hover_text("hide while editing (not saved)");
        eye = e.clicked();
        p.text(er.center(), Align2::CENTER_CENTER, if hidden { crate::icons::EYE_OFF } else { crate::icons::EYE }, FontId::proportional(13.0), if e.hovered() { Color32::WHITE } else { Color32::from_rgb(0xbd, 0xbd, 0xbd).gamma_multiply(fade) });
        right = er.left() - 4.0;
    }
    let g = galley(ui, r.name, name_font, text);
    let gw = g.size().x;
    let count = r.count.map(|n| galley(ui, n.to_string(), small_font.clone(), dim));
    let head_w = gw + count.as_ref().map_or(0.0, |c| 5.0 + c.size().x);
    let mut name_right = right;
    if !r.meta.is_empty() {
        let room = meta_room(right - x, head_w);
        let full = galley(ui, r.meta, small_font.clone(), dim);
        let shown = if full.size().x <= room {
            Some(full)
        } else if room >= TREE_META_MIN {
            let cut = fit_end(r.meta, room, |s| ui.painter().layout_no_wrap(s.to_string(), small_font.clone(), dim).size().x);
            Some(galley(ui, cut, small_font.clone(), dim))
        } else {
            None
        };
        if let Some(m) = shown {
            let w = m.size().x;
            if m.text() != r.meta {
                row.clone().on_hover_text(r.meta);
            }
            p.galley(Pos2::new(right - w, cy - m.size().y / 2.0), m, Color32::PLACEHOLDER);
            name_right = right - w - TREE_META_GAP;
        }
    }
    // a name that does not fit even alone is clipped
    let clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(name_right.max(x), rect.bottom()));
    p.with_clip_rect(clip).galley(Pos2::new(x, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    if let Some(c) = count {
        p.with_clip_rect(clip).galley(Pos2::new(x + gw + 5.0, cy - c.size().y / 2.0), c, Color32::PLACEHOLDER);
    }
    TreeHit { row, tri, eye }
}

/// The narrowest meta worth drawing (a tree row below this shows the name only) and the gap kept between name and meta.
const TREE_META_MIN: f32 = 24.0;
const TREE_META_GAP: f32 = 8.0;

/// The width a tree row's meta may take: what is left of `avail` (name start to the eye) after the name and count
/// (`head_w`) and the gap. The name side has priority (#832).
fn meta_room(avail: f32, head_w: f32) -> f32 {
    (avail - head_w - TREE_META_GAP).max(0.0)
}

/// `text` cut at its end with an ellipsis so that `measure` (its width in points) is at most `max_w`; whole when it fits.
/// The longest such prefix; an empty string when not even "…" fits.
fn fit_end(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_w {
        return text.to_string();
    }
    let mut ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    ends.push(text.len());
    // binary search the number of kept chars (the width grows with it)
    let (mut lo, mut hi) = (0usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}…", text[..ends[mid]].trim_end());
        if measure(&cand) <= max_w { lo = mid } else { hi = mid - 1 }
    }
    if lo == 0 && measure("…") > max_w {
        return String::new();
    }
    format!("{}…", text[..ends[lo]].trim_end())
}

/// One row of the Sim page's race table (#433, 26 tall): place, car, lap, gap, speed. `head` = the column captions
/// (small capitals, no hover); otherwise `sel` = the followed car (orange rim like `piece_row`) and a click follows it.
/// The car column takes what the three right-aligned ones leave and is clipped to it.
pub fn race_row(ui: &mut Ui, head: bool, sel: bool, cells: [&str; 5]) -> Response {
    const RIGHT: [f32; 3] = [56.0, 70.0, 48.0];
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), if head { 20.0 } else { 26.0 }), Sense::click());
    let p = ui.painter();
    if !head {
        if sel {
            p.rect(rect, 7.0, theme::ORANGE.gamma_multiply(0.06), Stroke::new(1.0, theme::ORANGE), StrokeKind::Inside);
        } else if r.hovered() {
            p.rect_filled(rect, 7.0, theme::white(0.04));
        }
    }
    let cy = rect.center().y;
    let (font, col) = if head { (FontId::proportional(10.0), theme::DIM) } else { (FontId::monospace(12.0), if sel { theme::ORANGE } else { theme::TEXT }) };
    let cell = |ui: &Ui, text: &str, font: &FontId| galley(ui, if head { text.to_uppercase() } else { text.to_string() }, font.clone(), col);
    let mut right = rect.right() - 8.0;
    for (i, w) in RIGHT.iter().enumerate().rev() {
        let g = cell(ui, cells[2 + i], &font);
        ui.painter().galley(Pos2::new(right - g.size().x, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
        right -= w;
    }
    let pos = cell(ui, cells[0], &font);
    ui.painter().galley(Pos2::new(rect.left() + 10.0, cy - pos.size().y / 2.0), pos, Color32::PLACEHOLDER);
    let name = galley(ui, cells[1], if head { font.clone() } else { theme::glass_font(14.0) }, col);
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 44.0, rect.top()), Pos2::new(right - 4.0, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley(Pos2::new(clip.left(), cy - name.size().y / 2.0), name, Color32::PLACEHOLDER);
    if head { r.on_hover_cursor(egui::CursorIcon::Default) } else { r.on_hover_cursor(egui::CursorIcon::PointingHand) }
}

/// A button of a docked pane (the World tabs' actions: Mark water, Remove body...): the flat look's compact button
/// (#793), else the requester's (`req_button`).
pub fn pane_button(ui: &mut Ui, icon: &str, text: &str) -> Response {
    if flat(ui.ctx()) {
        // Blender's buttons are in their own case: "MARK WATER" -> "Mark water"
        let text = if text.chars().any(char::is_lowercase) { text.to_string() } else { cap_first(&text.to_lowercase()) };
        return flat_ui::button(ui, icon, &text, false, None);
    }
    req_button(ui, icon, text, false)
}

/// A requester button (`.btn`, 184 x 44): icon 20 and Rajdhani Bold 22 capitals. `sel` = the default / keyboard choice:
/// orange text and rim with the 19.4 pulse halo.
pub fn req_button(ui: &mut Ui, icon: &str, text: &str, sel: bool) -> Response {
    if flat(ui.ctx()) {
        // a requester's button: 26 tall, at least 110 wide
        return flat_ui::button(ui, icon, text, sel, Some(Vec2::new(110.0, 26.0)));
    }
    let (rect, r) = ui.allocate_exact_size(Vec2::new(184.0, 44.0), Sense::click());
    let hot = r.hovered() || r.is_pointer_button_down_on();
    let k = 12.0;
    if sel {
        let a = pulse(ui.ctx());
        ui.painter().add(Shadow { offset: [0, 0], blur: 14, spread: 1, color: theme::ORANGE.gamma_multiply(a) }.as_shape(rect, k));
    }
    // `linear-gradient(rgba(255,255,255,.14), rgba(255,255,255,.04))` approximated by its middle
    ui.painter().rect(rect, k, theme::white(if hot { 0.14 } else { 0.09 }), Stroke::new(1.0, if sel { theme::ORANGE } else { theme::line(if hot { 0.6 } else { 0.38 }) }), StrokeKind::Inside);
    ui.painter().line_segment([Pos2::new(rect.left() + k, rect.top() + 1.5), Pos2::new(rect.right() - k, rect.top() + 1.5)], Stroke::new(1.0, theme::white(0.38)));
    let c = if sel { theme::ORANGE } else { theme::TEXT };
    let g = galley(ui, text, theme::glass_font(22.0), c);
    let total = 20.0 + 10.0 + g.size().x;
    let x = rect.center().x - total / 2.0;
    ui.painter().text(Pos2::new(x + 10.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(20.0), c);
    ui.painter().galley(Pos2::new(x + 30.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_is_cut_at_its_end() {
        // 1 pt per char
        let m = |s: &str| s.chars().count() as f32;
        assert_eq!(fit_end("44.0 x 7.0 x 18.0 m", 30.0, m), "44.0 x 7.0 x 18.0 m");
        assert_eq!(fit_end("44.0 x 7.0 x 18.0 m, rain covered", 12.0, m), "44.0 x 7.0…");
        assert_eq!(fit_end("abcdef", 1.0, m), "…");
        assert_eq!(fit_end("abcdef", 0.5, m), "");
        // the name and count keep their width; the meta gets the rest
        assert_eq!(meta_room(200.0, 60.0), 132.0);
        assert_eq!(meta_room(50.0, 60.0), 0.0);
    }

    #[test]
    fn hints_parse() {
        let h = hint("*PLANT* [LMB] place [Shift] snap [Esc] cancel");
        assert_eq!(h[0], HintPart::Head("PLANT".into()));
        assert_eq!(h[1], HintPart::Key("LMB".into()));
        assert_eq!(h[2], HintPart::Text("place".into()));
        assert_eq!(h.len(), 7);
        assert_eq!(hint_text(&h), "PLANT [LMB] place [Shift] snap [Esc] cancel");
        assert_eq!(hint("WASD move"), vec![HintPart::Text("WASD move".into())]);
        assert!(hint("").is_empty());
    }

    #[test]
    fn hints_cut_between_groups() {
        let h = hint("*SELECT* [LMB] pick [Q][E] up");
        let advances = [50.0, 30.0, 40.0, 20.0, 20.0, 30.0];
        assert_eq!(hint_cut(&h, &advances, 190.0), 6);
        // "up" does not fit, so its two key caps go with it
        assert_eq!(hint_cut(&h, &advances, 189.0), 3);
        // a lone key cap is never kept
        assert_eq!(hint_cut(&h, &advances, 100.0), 1);
        assert_eq!(hint_cut(&h, &advances, 10.0), 0);
    }
}
