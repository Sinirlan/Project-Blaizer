//! motorworld's flat Blender-style widgets (#793 phase 3b, the mockup `reference_materials/world-blender/motorworld-blender.html`).
//! The shared `glass_ui` widgets hand over to these painters while `glass_ui::flat` is on, so the World and Tune pages'
//! field code stays one; motorview never turns it on and keeps the Glass look. Tokens: `theme::flat`; fonts: Inter
//! (`theme::inter`, `inter_semi`, set up by `theme::apply_flat`). Sizes are the mockup's, in points.

use crate::glass_ui::{self, SegOpt};
use crate::theme::{self, flat as c};
use egui::emath::Numeric;
use egui::epaint::CornerRadius;
use egui::{Align2, Color32, Context, FontId, Id, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};
use std::ops::RangeInclusive;

/// A property row's and a field's height (`.f`, `.num-f`).
pub const ROW_H: f32 = 20.0;
/// The label column's least width (`.f > .l`); it is `LABEL_SHARE` of the row when that is wider.
pub const LABEL_MIN: f32 = 76.0;
/// DEVIATION (#793 3b, the user's choice): the label column is 40 % of the row, as Blender's own, not the mockup's fixed
/// 76: the Sky, Weather and Fog pages have long labels.
pub const LABEL_SHARE: f32 = 0.4;
/// The gap between the label and its control (`.f > .l` padding-right).
const LABEL_GAP: f32 = 8.0;
/// A panel header's height (`.pnl > .ph`).
pub const HEADER_H: f32 = 22.0;

fn fill_id() -> Id {
    Id::unique("flat_ui::fill")
}

fn galley(ui: &Ui, s: impl ToString, font: FontId, color: Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_no_wrap(s.to_string(), font, color)
}

/// Dim an ink while its widget is disabled.
fn ink(ui: &Ui, col: Color32) -> Color32 {
    if ui.is_enabled() {
        col
    } else {
        col.gamma_multiply(0.4)
    }
}

/// The label column's width in a row `w` wide: `LABEL_SHARE` of it, at least `LABEL_MIN`, leaving the control 60.
pub fn label_col(w: f32) -> f32 {
    (w * LABEL_SHARE).max(LABEL_MIN).min((w - 60.0).max(0.0))
}

/// How a flat row lays out its controls, learnt from its last pass (a row of several controls cannot know their widths
/// before it draws them).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowFit {
    /// the first field fills the control column (a row of one field: the usual case)
    Fill,
    /// the controls keep their own widths (filling overflowed: the row has more than one)
    Natural,
    /// the label on its own line over the controls, which get the row's whole width (they overflowed the column)
    Wide,
}

/// The next `RowFit` after a pass that drew `used` points of controls into a column `col` wide (a `Wide` row: into the
/// whole row `w`), the column a one-line row would have.
pub fn next_fit(fit: RowFit, used: f32, col: f32) -> RowFit {
    let over = used > col + 0.5;
    match fit {
        RowFit::Fill if over => RowFit::Natural,
        RowFit::Natural if over => RowFit::Wide,
        RowFit::Wide if !over => RowFit::Natural,
        f => f,
    }
}

/// A property row (`.f`): the label right-aligned in the label column (cut to fit, the whole label on hover), brighter
/// when `modified`; `unit` in brackets after it; the control in the rest, laid out right to left as the Glass row's.
/// The first field drawn into an empty control column fills it (`fill_w`); a row whose controls do not fit learns it
/// (`RowFit`) and redraws.
pub fn prow(ui: &mut Ui, label: &str, modified: bool, unit: Option<&str>, ctl: impl FnOnce(&mut Ui)) {
    let ctx = ui.ctx().clone();
    let fit_id = ui.make_persistent_id(("flat prow", label, unit));
    let fit = ctx.data(|d| d.get_temp::<RowFit>(fit_id)).unwrap_or(RowFit::Fill);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::hover());
    let lw = label_col(w);
    let text = match unit {
        Some(u) if !u.is_empty() && !label.is_empty() => format!("{label} ({u})"),
        _ => label.to_string(),
    };
    let cy = rect.center().y;
    if !text.is_empty() {
        let (font, col) = if modified { (theme::inter_semi(12.0), c::BRIGHT) } else { (theme::inter(12.0), c::LABEL) };
        let room = if fit == RowFit::Wide { w - 8.0 } else { (lw - LABEL_GAP).max(0.0) };
        let g = galley(ui, &text, font.clone(), ink(ui, col));
        let lr = Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + room, rect.bottom()));
        // a wide row's label stands at the label column's edge too, unless it is longer
        let right = if fit == RowFit::Wide { (rect.left() + lw - LABEL_GAP).max(rect.left() + g.size().x).min(lr.right()) } else { lr.right() };
        if g.size().x <= room {
            ui.painter().galley(Pos2::new(right - g.size().x, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
        } else {
            let mut job = egui::text::LayoutJob::simple_singleline(text.clone(), font, ink(ui, col));
            job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let g = ui.painter().layout_job(job);
            ui.painter().galley(Pos2::new(lr.right() - g.size().x, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
            ui.interact(lr, fit_id.with("label"), Sense::hover()).on_hover_text(&text);
        }
    }
    let room = if fit == RowFit::Wide {
        let (r2, _) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::hover());
        r2
    } else {
        Rect::from_min_max(Pos2::new(rect.left() + lw, rect.top()), rect.right_bottom())
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(egui::Layout::right_to_left(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 4.0;
    if modified {
        child.visuals_mut().override_text_color = Some(c::BRIGHT);
    }
    let last = ctx.data(|d| d.get_temp::<Option<Rect>>(fill_id())).flatten();
    ctx.data_mut(|d| d.insert_temp(fill_id(), (fit == RowFit::Fill).then_some(room)));
    ctl(&mut child);
    ctx.data_mut(|d| d.insert_temp(fill_id(), last));
    let used = child.min_rect().width();
    let next = next_fit(fit, used, if fit == RowFit::Wide { w - lw } else { room.width() });
    if next != fit {
        ctx.data_mut(|d| d.insert_temp(fit_id, next));
        ctx.request_discard("a flat row's controls changed their fit");
    }
}

/// The width a field takes when it is the first control of a flat row's empty control column: the whole column.
pub fn fill_w(ui: &Ui) -> Option<f32> {
    if !glass_ui::flat(ui.ctx()) {
        return None;
    }
    let r = ui.ctx().data(|d| d.get_temp::<Option<Rect>>(fill_id())).flatten()?;
    (ui.max_rect() == r && ui.min_rect().width() < 0.5).then_some(r.width())
}

/// A field's corners: `first` / `last` of a joined group (`.c .num-f:first-child`), drawn right to left.
fn joined(first: bool, last: bool) -> CornerRadius {
    let r = c::R;
    CornerRadius { nw: if first { r } else { 0 }, sw: if first { r } else { 0 }, ne: if last { r } else { 0 }, se: if last { r } else { 0 } }
}

/// The field ground and its fill bar under a field `rect`: `f` = the filled share (None = no bar).
fn field_ground(rect: Rect, hot: bool, f: Option<f32>, corners: CornerRadius) -> Shape {
    let mut v = vec![Shape::rect_filled(rect, corners, if hot { c::FIELD_HI } else { c::FIELD })];
    if let Some(f) = f.filter(|f| *f > 0.0) {
        let fr = Rect::from_min_max(rect.min, Pos2::new(rect.left() + rect.width() * f.clamp(0.0, 1.0), rect.bottom()));
        let k = CornerRadius { ne: if f >= 0.999 { corners.ne } else { 0 }, se: if f >= 0.999 { corners.se } else { 0 }, ..corners };
        v.push(Shape::rect_filled(fr, k, c::ACTIVE));
    }
    Shape::Vec(v)
}

/// The share of `range` that `v` fills (0..1), None for an empty range.
pub fn fill_share(v: f64, lo: f64, hi: f64) -> Option<f32> {
    (hi > lo).then(|| ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32)
}

/// A number field (`.num-f`): egui's drag value (drag, click to type, the wheel steps) on the flat ground, its value
/// centred in Inter, a blue fill bar under it when `range` is given. `w` unless it fills its row.
#[allow(clippy::too_many_arguments)]
pub fn num(ui: &mut Ui, w: f32, v: &mut f32, speed: f32, range: Option<RangeInclusive<f32>>, modified: bool, suffix: &str, corners: CornerRadius) -> Response {
    let w = fill_w(ui).unwrap_or(w);
    let bg = ui.painter().add(Shape::Noop);
    let bar = range.clone();
    let r = ui
        .scope(|ui| {
            transparent_fields(ui);
            ui.style_mut().drag_value_text_style = egui::TextStyle::Body;
            ui.spacing_mut().interact_size = Vec2::new(w, ROW_H);
            if modified {
                ui.visuals_mut().override_text_color = Some(c::BRIGHT);
            }
            crate::gui::wheel_drag(ui, v, range, |d| d.speed(speed).max_decimals(3).suffix(suffix))
        })
        .inner;
    let f = bar.and_then(|rg| fill_share(f64::from(*v), f64::from(*rg.start()), f64::from(*rg.end())));
    ui.painter().set(bg, field_ground(r.rect, r.hovered() || r.has_focus(), f, corners));
    r
}

/// A drag value's own frame off: the field ground is painted under it (`field_ground`).
fn transparent_fields(ui: &mut Ui) {
    let w = &mut ui.visuals_mut().widgets;
    for st in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        st.bg_fill = Color32::TRANSPARENT;
        st.weak_bg_fill = Color32::TRANSPARENT;
        st.bg_stroke = Stroke::NONE;
    }
}

/// A vector (`.c` of three `.num-f`): three joined fields without axis letters, filling the row. True when one changed.
pub fn vec3(ui: &mut Ui, v: &mut glam::Vec3, speed: f32, orig: Option<glam::Vec3>) -> bool {
    let total = fill_w(ui).unwrap_or(3.0 * 64.0 + 2.0);
    let each = ((total - 2.0) / 3.0).floor();
    let mut ch = false;
    let sp = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 1.0;
    // the three share the column: none of them fills it alone
    let fill = ui.ctx().data(|d| d.get_temp::<Option<Rect>>(fill_id())).flatten();
    ui.ctx().data_mut(|d| d.insert_temp(fill_id(), None::<Rect>));
    let (x, y, z) = (&mut v.x, &mut v.y, &mut v.z);
    // right to left: Z first
    for (i, comp) in [(2, z), (1, y), (0, x)] {
        let modified = orig.is_some_and(|o| [o.x, o.y, o.z][i] != *comp);
        ch |= num(ui, each, comp, speed, None, modified, "", joined(i == 0, i == 2)).changed();
    }
    ui.spacing_mut().item_spacing.x = sp;
    ui.ctx().data_mut(|d| d.insert_temp(fill_id(), fill));
    ch
}

/// The decimals a drag-number field shows for a range `w` wide: two for a 0..1 range, fewer for wider ones.
pub fn decimals(w: f64, integral: bool) -> usize {
    if integral || w <= 0.0 {
        return 0;
    }
    (2.0 - w.log10().floor()).clamp(0.0, 4.0) as usize
}

/// The value a drag of `dx` points gives on a field `field_w` wide over `lo..=hi`, from `start` (`fine` = a tenth as fast).
pub fn drag_to(start: f64, dx: f32, field_w: f32, lo: f64, hi: f64, fine: bool, integral: bool) -> f64 {
    let per = (hi - lo) / f64::from(field_w.max(1.0)) * if fine { 0.1 } else { 1.0 };
    let x = (start + f64::from(dx) * per).clamp(lo, hi);
    if integral {
        x.round()
    } else {
        x
    }
}

#[derive(Clone)]
struct Editing {
    text: String,
    /// the frame the edit began, so its own click does not end it
    fresh: bool,
}

/// The drag-number field that replaces a slider (Blender's slider field: `.num-f.fill`): the value centred over a blue
/// fill bar. Drag sideways to change it across the range over the field's width (Shift = finer); click to type a value
/// (Enter or a click elsewhere takes it, Esc keeps the old one); the wheel steps as the Glass slider's; a double-click
/// sets `default` when there is one. Fills its row's control column.
pub fn drag_number<N: Numeric>(ui: &mut Ui, v: &mut N, range: RangeInclusive<N>, default: Option<N>) -> Response {
    drag_number_w(ui, 120.0, v, range, default)
}

/// `drag_number` `w` wide when it does not fill a row (the options strip's counts).
pub fn drag_number_w<N: Numeric>(ui: &mut Ui, w: f32, v: &mut N, range: RangeInclusive<N>, default: Option<N>) -> Response {
    let (lo, hi) = (range.start().to_f64(), range.end().to_f64());
    let w = fill_w(ui).unwrap_or(w);
    let (rect, mut r) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click_and_drag());
    let id = r.id;
    let edit_id = id.with("edit");
    let start_id = id.with("start");
    let dec = decimals(hi - lo, N::INTEGRAL);
    let editing = ui.ctx().data(|d| d.get_temp::<Editing>(edit_id));
    let hot = r.hovered() || r.dragged() || editing.is_some();
    let ground = ui.painter().add(Shape::Noop);
    let mut changed = false;
    let mut set = |v: &mut N, x: f64| {
        let x = if N::INTEGRAL { x.round() } else { x };
        if x != v.to_f64() {
            *v = N::from_f64(x);
            changed = true;
        }
    };
    if let Some(mut e) = editing {
        // typing: a text field over the ground
        let te = egui::TextEdit::singleline(&mut e.text).frame(egui::Frame::NONE).align(Align2::CENTER_CENTER).font(theme::inter(12.0)).desired_width(rect.width() - 8.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(4.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let tr = child.add(te);
        if e.fresh {
            tr.request_focus();
            e.fresh = false;
        }
        // the old value selected, so typing replaces it (as egui's DragValue does for the X / Y / Z fields, #833)
        if tr.gained_focus() {
            let mut st = egui::TextEdit::load_state(ui.ctx(), tr.id).unwrap_or_default();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&e.text)));
            st.store(ui.ctx(), tr.id);
        }
        let dbl = default.is_some() && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary)) && ui.rect_contains_pointer(rect);
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if dbl {
            if let Some(d) = default {
                set(v, d.to_f64());
            }
            ui.ctx().data_mut(|d| d.remove::<Editing>(edit_id));
        } else if tr.lost_focus() {
            if !esc {
                if let Ok(x) = e.text.trim().trim_end_matches('°').trim().parse::<f64>() {
                    set(v, x.clamp(lo, hi));
                }
            }
            ui.ctx().data_mut(|d| d.remove::<Editing>(edit_id));
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(edit_id, e));
        }
    } else {
        if r.drag_started() {
            ui.ctx().data_mut(|d| d.insert_temp(start_id, v.to_f64()));
        }
        if r.dragged() {
            let start = ui.ctx().data(|d| d.get_temp::<f64>(start_id)).unwrap_or(v.to_f64());
            let dx = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map_or(0.0, |(a, b)| b.x - a.x));
            let fine = ui.input(|i| i.modifiers.shift);
            set(v, drag_to(start, dx, rect.width(), lo, hi, fine, N::INTEGRAL));
        } else if r.clicked() {
            let text = format!("{:.*}", dec, v.to_f64());
            ui.ctx().data_mut(|d| d.insert_temp(edit_id, Editing { text, fresh: true }));
        }
        if r.hovered() && !r.dragged() {
            r = r.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        }
        let text = format!("{:.*}", dec, v.to_f64());
        let col = ui.visuals().override_text_color.unwrap_or(c::TEXT);
        // the value over the fill (painted after the ground)
        let g = galley(ui, text, theme::inter(12.0), ink(ui, col));
        let at = Pos2::new(rect.center().x - g.size().x / 2.0, rect.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, Color32::PLACEHOLDER);
    }
    crate::gui::apply_wheel(ui, &mut r, v, lo, hi);
    let f = fill_share(v.to_f64(), lo, hi);
    ui.painter().set(ground, field_ground(rect, hot, f, CornerRadius::same(c::R)));
    if changed {
        r.mark_changed();
    }
    r
}

/// A panel header (`.pnl > .ph`, 22 tall, #3d3d3d): chevron, the title in SemiBold (its own case), a count, a reset
/// button at the right. `open` flips on a click. True when reset was clicked.
pub fn section_header(ui: &mut Ui, title: &str, count: Option<&str>, open: &mut bool, reset: bool, reset_tip: String) -> bool {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEADER_H), Sense::click());
    if r.clicked() {
        *open = !*open;
    }
    let p = ui.painter();
    p.rect_filled(rect, c::R, if r.hovered() { Color32::from_rgb(0x45, 0x45, 0x45) } else { c::SUBHEAD });
    let cy = rect.center().y;
    chevron(p, Pos2::new(rect.left() + 11.0, cy), *open, c::LABEL);
    let name = galley(ui, glass_ui::cap_first(title), theme::inter_semi(12.0), c::TEXT);
    let mut x = rect.left() + 22.0;
    p.galley(Pos2::new(x, cy - name.size().y / 2.0), name.clone(), Color32::PLACEHOLDER);
    x += name.size().x + 6.0;
    if let Some(n) = count {
        let g = galley(ui, n, theme::inter(11.0), c::DIM);
        p.galley(Pos2::new(x, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    }
    let mut clicked = false;
    if reset {
        let b = Rect::from_center_size(Pos2::new(rect.right() - 12.0, cy), Vec2::splat(18.0));
        let br = ui.interact(b, r.id.with("reset"), Sense::click()).on_hover_text(reset_tip);
        if br.hovered() {
            ui.painter().rect_filled(b, c::R, c::FIELD_HI);
        }
        ui.painter().text(b.center(), Align2::CENTER_CENTER, crate::icons::RESET, FontId::proportional(12.0), if br.hovered() { Color32::WHITE } else { c::DIM });
        clicked = br.clicked();
    }
    clicked
}

/// A fold chevron at `at`: down when `open`, right when shut (`I('down' | 'right', 11)`).
pub fn chevron(p: &egui::Painter, at: Pos2, open: bool, col: Color32) {
    let pts = if open { vec![at + Vec2::new(-3.5, -1.5), at + Vec2::new(0.0, 2.0), at + Vec2::new(3.5, -1.5)] } else { vec![at + Vec2::new(-1.5, -3.5), at + Vec2::new(2.0, 0.0), at + Vec2::new(-1.5, 3.5)] };
    p.add(Shape::line(pts, Stroke::new(1.4, col)));
}

/// A segmented control (`.seg`): joined #545454 options with hairlines between them, the chosen one blue. `square` =
/// fixed option width. Returns the clicked option.
pub fn seg(ui: &mut Ui, opts: &[SegOpt], sel: usize, square: Option<f32>) -> Option<usize> {
    let font = theme::inter(12.0);
    let gs: Vec<_> = opts
        .iter()
        .map(|o| (if o.icon.is_empty() { None } else { Some(galley(ui, o.icon, FontId::proportional(12.0), Color32::PLACEHOLDER)) }, galley(ui, glass_ui::cap_first(&o.text.to_lowercase()), font.clone(), Color32::PLACEHOLDER)))
        .collect();
    let ws: Vec<f32> = gs.iter().map(|(i, t)| square.unwrap_or_else(|| 18.0 + t.size().x + i.as_ref().map_or(0.0, |i| 5.0 + i.size().x))).collect();
    let total: f32 = ws.iter().sum();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, ROW_H), Sense::hover());
    let mut clicked = None;
    let mut x = rect.left();
    let n = opts.len();
    for (i, ((ig, tg), w)) in gs.into_iter().zip(ws).enumerate() {
        let o = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, ROW_H));
        let r = ui.interact(o, ui.scope_id().with(("seg", i, opts[i].text)), Sense::click());
        let lit = i == sel;
        let fill = if lit { c::ACTIVE } else if r.hovered() && ui.is_enabled() { c::FIELD_HI } else { c::FIELD };
        ui.painter().rect_filled(o, joined(i == 0, i + 1 == n), fill);
        if i > 0 && !lit && sel != i - 1 {
            ui.painter().vline(o.left(), o.y_range(), Stroke::new(1.0, c::HAIR));
        }
        let col = ink(ui, if lit { Color32::WHITE } else { c::TEXT });
        let content = tg.size().x + ig.as_ref().map_or(0.0, |i| 5.0 + i.size().x);
        let mut cx = o.center().x - content / 2.0;
        if let Some(ig) = ig {
            let iw = ig.size().x;
            ui.painter().galley(Pos2::new(cx, o.center().y - ig.size().y / 2.0), ig, col);
            cx += iw + 5.0;
        }
        ui.painter().galley(Pos2::new(cx, o.center().y - tg.size().y / 2.0), tg, col);
        if r.clicked() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

/// A dropdown's box (`.dd`): the value on the left, a chevron on the right, #646464 while hovered or open.
pub fn pick_box(ui: &Ui, rect: Rect, shown: &str, lit: bool) {
    ui.painter().rect_filled(rect, c::R, if lit && ui.is_enabled() { c::FIELD_HI } else { c::FIELD });
    let cy = rect.center().y;
    let g = galley(ui, shown, theme::inter(12.0), ink(ui, c::TEXT));
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 7.0, rect.top()), Pos2::new(rect.right() - 20.0, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley(Pos2::new(clip.left(), cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    chevron(ui.painter(), Pos2::new(rect.right() - 11.0, cy), true, ink(ui, c::LABEL));
}

/// A dropdown box's size: `w` wide, or its row's control column.
pub fn dropdown_size(ui: &Ui, w: f32) -> Vec2 {
    Vec2::new(fill_w(ui).unwrap_or(w), ROW_H)
}

/// A flat button (Blender's push button): #545454, its icon and text in Inter 12, blue when `on`. `size` = at least
/// that (a requester's), else the text's width and a row's height.
pub fn button(ui: &mut Ui, icon: &str, text: &str, on: bool, size: Option<Vec2>) -> Response {
    let enabled = ui.is_enabled();
    let g = galley(ui, text, theme::inter(12.0), Color32::PLACEHOLDER);
    let iw = if icon.is_empty() { 0.0 } else { 18.0 };
    let want = Vec2::new(g.size().x + iw + 16.0, ROW_H);
    let (rect, r) = ui.allocate_exact_size(size.map_or(want, |s| s.max(want)), if enabled { Sense::click() } else { Sense::hover() });
    let hot = enabled && (r.hovered() || r.is_pointer_button_down_on());
    ui.painter().rect_filled(rect, c::R, if on { c::ACTIVE } else if hot { c::FIELD_HI } else { c::FIELD });
    let col = ink(ui, if on || hot { Color32::WHITE } else { c::TEXT });
    let x = rect.center().x - (g.size().x + iw) / 2.0;
    if !icon.is_empty() {
        ui.painter().text(Pos2::new(x + 6.5, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), col);
    }
    ui.painter().galley(Pos2::new(x + iw, rect.center().y - g.size().y / 2.0), g, col);
    r
}

/// A dropdown button that opens a panel of fields (the lamp's beam): the `.dd` box with the text in its own case, brighter
/// when `modified`.
pub fn popup_btn(ui: &mut Ui, text: &str, modified: bool, hold: bool, width: f32, body: impl FnOnce(&mut Ui)) -> Response {
    let font = if modified { theme::inter_semi(12.0) } else { theme::inter(12.0) };
    let g = galley(ui, glass_ui::cap_first(&text.to_lowercase()), font, if modified { c::BRIGHT } else { c::TEXT });
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 32.0, ROW_H), Sense::click());
    let id = egui::Popup::default_response_id(&resp);
    if hold {
        egui::Popup::open_id(ui.ctx(), id);
    }
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    ui.painter().rect_filled(rect, c::R, if open || resp.hovered() { c::FIELD_HI } else { c::FIELD });
    ui.painter().galley(Pos2::new(rect.left() + 7.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    chevron(ui.painter(), Pos2::new(rect.right() - 11.0, rect.center().y), true, c::LABEL);
    let close = if hold { egui::PopupCloseBehavior::IgnoreClicks } else { egui::PopupCloseBehavior::CloseOnClickOutside };
    egui::Popup::menu(&resp).style(egui::style::StyleModifier::default()).width(width).close_behavior(close).show(|ui| {
        ui.set_min_width(width);
        body(ui);
    });
    resp
}

/// A row of the command search: icon, name, the dim hint after it, the shortcut at the right; blue when `sel` (the
/// arrows' pick) or hovered, faded when `dim` (it does not run now).
pub fn cmd_row(ui: &mut Ui, icon: &str, name: &str, hint: &str, key: &str, sel: bool, dim: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click());
    let hot = sel || r.hovered();
    if hot {
        ui.painter().rect_filled(rect, c::R, if sel { c::ACTIVE } else { c::FIELD });
    }
    let fade = |col: Color32| if dim { col.gamma_multiply(0.5) } else { col };
    let (label, glyph, weak) = if hot { (Color32::WHITE, Color32::WHITE, Color32::from_rgb(0xdd, 0xe6, 0xf4)) } else { (c::TEXT, c::DIM, c::DIM) };
    let cy = rect.center().y;
    ui.painter().text(Pos2::new(rect.left() + 13.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), fade(glyph));
    let x = rect.left() + 28.0;
    let mut right = rect.right() - 8.0;
    if !key.is_empty() {
        let kg = galley(ui, key, theme::inter(11.0), fade(weak));
        ui.painter().galley(Pos2::new(right - kg.size().x, cy - kg.size().y / 2.0), kg.clone(), Color32::PLACEHOLDER);
        right -= kg.size().x + 10.0;
    }
    let g = galley(ui, name, theme::inter(12.0), fade(label));
    let p = ui.painter().with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(right, rect.bottom())));
    p.galley(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
    if !hint.is_empty() {
        let hg = galley(ui, hint, theme::inter(11.0), fade(weak));
        p.galley(Pos2::new(x + g.size().x + 8.0, cy - hg.size().y / 2.0), hg, Color32::PLACEHOLDER);
    }
    r
}

/// A check box (`.box`): 13 square, blue with a white tick when on.
pub fn check_box(p: &egui::Painter, b: Rect, on: bool, hot: bool) {
    if on {
        p.rect_filled(b, 3.0, c::ACTIVE);
        let m = b.center();
        p.add(Shape::line(vec![m + Vec2::new(-3.5, 0.2), m + Vec2::new(-1.0, 2.8), m + Vec2::new(3.5, -2.6)], Stroke::new(1.8, Color32::WHITE)));
    } else {
        p.rect_filled(b, 3.0, if hot { c::FIELD_HI } else { c::FIELD });
    }
}

/// A menu or list row (Blender's menu item, 22 tall): icon, name, the key hint dim at the right end of `ctl_w`; blue
/// while hovered. The row, the control's rect and the response.
pub fn row_shell(ui: &mut Ui, icon: &str, name: &str, key: &str, sense: Sense, ctl_w: f32) -> (Rect, Rect, Response) {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), sense);
    let hot = r.hovered() && ui.is_enabled() && sense.senses_click();
    if hot {
        ui.painter().rect_filled(rect, c::R, c::ACTIVE);
    }
    let cy = rect.center().y;
    let (label, glyph) = if hot { (Color32::WHITE, Color32::WHITE) } else { (c::TEXT, c::DIM) };
    let mut x = rect.left() + 6.0;
    if !icon.is_empty() {
        ui.painter().text(Pos2::new(x + 7.0, cy), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), ink(ui, glyph));
    }
    x += 20.0;
    let g = galley(ui, name, theme::inter(12.0), ink(ui, label));
    ui.painter().galley(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), Color32::PLACEHOLDER);
    if !key.is_empty() {
        let kg = galley(ui, key, theme::inter(11.0), if hot { Color32::from_rgb(0xdd, 0xe6, 0xf4) } else { c::DIM });
        ui.painter().galley(Pos2::new((x + g.size().x + 10.0).max(rect.right() - 8.0 - kg.size().x - ctl_w.min(40.0)), cy - kg.size().y / 2.0), kg, Color32::PLACEHOLDER);
    }
    let ctl = Rect::from_min_max(Pos2::new(rect.right() - 6.0 - ctl_w, rect.top()), Pos2::new(rect.right() - 6.0, rect.bottom()));
    (rect, ctl, r)
}

/// The search field (`.search`): #545454, a magnifier, the dim hint, an ✕ to clear it.
pub fn search_with(ui: &mut Ui, text: &mut String, hint: &str, icon: &str) -> Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::hover());
    let bg = ui.painter().add(Shape::Noop);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(6.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 5.0;
    child.label(egui::RichText::new(icon).size(12.0).color(c::DIM));
    let w = (child.available_width() - 18.0).max(20.0);
    let edit = egui::TextEdit::singleline(text).frame(egui::Frame::NONE).hint_text(egui::RichText::new(hint).color(c::DIM)).desired_width(w).font(theme::inter(12.0)).text_color(c::TEXT);
    let r = child.add(edit);
    if !text.is_empty() && child.add(egui::Button::new(egui::RichText::new(crate::icons::CLOSE).size(11.0).color(c::DIM)).frame(false)).on_hover_text("clear").clicked() {
        text.clear();
    }
    let hot = r.hovered() || r.has_focus();
    ui.painter().set(bg, Shape::rect_filled(rect, c::R, if hot { c::FIELD_HI } else { c::FIELD }));
    if r.has_focus() {
        ui.painter().rect_stroke(rect, c::R, Stroke::new(1.0, c::ACTIVE), StrokeKind::Inside);
    }
    r
}

/// A tool of the tool column (`.tool`): the icon alone, blue when `on` or `armed`.
pub fn tool(ui: &mut Ui, icon: &str, on: bool, armed: bool, size: Vec2) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let hot = (r.hovered() || r.is_pointer_button_down_on()) && ui.is_enabled();
    let lit = on || armed;
    if lit {
        ui.painter().rect_filled(rect, c::R, c::ACTIVE);
    } else if hot {
        ui.painter().rect_filled(rect, c::R, c::SUBHEAD);
    }
    let col = if lit || hot { Color32::WHITE } else { Color32::from_rgb(0xd0, 0xd0, 0xd0) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional((size.y * 0.53).min(16.0)), ink(ui, col));
    r
}

/// A Properties tab (`.ptab`): the open one #545454 with a blue bar inside its left edge.
pub fn rail_item(ui: &mut Ui, icon: &str, on: bool, size: f32) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, c::R, c::FIELD);
        p.rect_filled(Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())), CornerRadius { nw: c::R, sw: c::R, ne: 0, se: 0 }, c::ACTIVE);
    } else if r.hovered() {
        p.rect_filled(rect, c::R, c::SUBHEAD);
    }
    let col = if on || r.hovered() { Color32::WHITE } else { c::TAB };
    p.text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional((size * 0.54).min(15.0)), col);
    r
}

/// A hairline `w` wide with `pad` points above and below (`.tsep`).
pub fn hsep(ui: &mut Ui, w: f32, pad: f32) {
    ui.add_space(pad);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, c::HAIR);
    ui.add_space(pad);
}

/// A 1 pt upright hairline `h` tall (`.vsep`).
pub fn vsep(ui: &mut Ui, h: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, h.min(16.0)), Sense::hover());
    ui.painter().rect_filled(r, 0.0, c::HAIR_HI);
}

/// A dim caption (the options strip's, a group of rows'): its own case.
pub fn cap_label(ui: &mut Ui, text: &str) -> Response {
    ui.label(egui::RichText::new(glass_ui::cap_first(text)).font(theme::inter(11.0)).color(c::DIM))
}

/// A group caption inside a panel (`.sub`): dim, its own case, cut to the row (its whole text on hover).
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(glass_ui::cap_first(text)).font(theme::inter_semi(11.0)).color(c::DIM));
    });
    ui.add_space(1.0);
}

/// Flat is on for this pass (`glass_ui::flat`).
pub fn on(ctx: &Context) -> bool {
    glass_ui::flat(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_column_is_forty_percent_at_least_76() {
        assert_eq!(label_col(150.0), 76.0);
        assert_eq!(label_col(270.0), 108.0);
        assert_eq!(label_col(400.0), 160.0);
        // a narrow row keeps 60 for its control
        assert_eq!(label_col(120.0), 60.0);
    }

    #[test]
    fn drag_maps_the_field_width_to_the_range() {
        // the whole width = the whole range
        assert!((drag_to(0.0, 200.0, 200.0, 0.0, 1.0, false, false) - 1.0).abs() < 1e-9);
        assert!((drag_to(0.5, 50.0, 200.0, 0.0, 1.0, false, false) - 0.75).abs() < 1e-9);
        // Shift: a tenth as fast
        assert!((drag_to(0.5, 50.0, 200.0, 0.0, 1.0, true, false) - 0.525).abs() < 1e-9);
        // clamped, integers rounded
        assert_eq!(drag_to(0.9, 500.0, 200.0, 0.0, 1.0, false, false), 1.0);
        assert_eq!(drag_to(3.0, 13.0, 100.0, 0.0, 10.0, false, true), 4.0);
    }

    #[test]
    fn a_row_learns_its_fit() {
        // one field fills and fits: stays
        assert_eq!(next_fit(RowFit::Fill, 180.0, 180.0), RowFit::Fill);
        // several controls: filling overflows, then their own widths fit or the label takes its own line
        assert_eq!(next_fit(RowFit::Fill, 260.0, 180.0), RowFit::Natural);
        assert_eq!(next_fit(RowFit::Natural, 150.0, 180.0), RowFit::Natural);
        assert_eq!(next_fit(RowFit::Natural, 240.0, 180.0), RowFit::Wide);
        // a wider pane brings a wide row back to one line
        assert_eq!(next_fit(RowFit::Wide, 240.0, 300.0), RowFit::Natural);
        assert_eq!(next_fit(RowFit::Wide, 240.0, 180.0), RowFit::Wide);
    }

    #[test]
    fn decimals_follow_the_range() {
        assert_eq!(decimals(1.0, false), 2);
        assert_eq!(decimals(4.0, false), 2);
        assert_eq!(decimals(10.0, false), 1);
        assert_eq!(decimals(360.0, false), 0);
        assert_eq!(decimals(0.1, false), 3);
        assert_eq!(decimals(50.0, true), 0);
    }

    #[test]
    fn fill_share_clamps() {
        assert_eq!(fill_share(0.5, 0.0, 2.0), Some(0.25));
        assert_eq!(fill_share(-1.0, 0.0, 2.0), Some(0.0));
        assert_eq!(fill_share(1.0, 1.0, 1.0), None);
    }

    /// One headless pass of a lone 0..1 drag-number field; its rect.
    fn field_pass(ctx: &Context, t: &mut f64, events: Vec<egui::Event>, v: &mut f32) -> Rect {
        *t += 0.1;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))), time: Some(*t), events, ..Default::default() };
        let mut rect = Rect::NOTHING;
        let _ = ctx.run_ui(input, |ui| rect = drag_number(ui, v, 0.0..=1.0, None).rect);
        rect
    }

    #[test]
    fn click_to_type_replaces_the_old_value() {
        // #833: the click selects the old value, so "0.6" replaces "0.35" instead of making "0.350.6"
        let ctx = Context::default();
        theme::apply_flat(&ctx);
        let (mut t, mut v) = (0.0, 0.35_f32);
        field_pass(&ctx, &mut t, vec![], &mut v);
        let p = field_pass(&ctx, &mut t, vec![], &mut v).center();
        let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        for events in [vec![egui::Event::PointerMoved(p)], vec![button(true)], vec![button(false)], vec![], vec![], vec![egui::Event::Text("0.6".into())], vec![enter], vec![]] {
            field_pass(&ctx, &mut t, events, &mut v);
        }
        assert!((v - 0.6).abs() < 1e-6, "typed 0.6, got {v}");
    }

    #[test]
    fn flat_is_off_after_begin() {
        let ctx = Context::default();
        glass_ui::begin(&ctx, true);
        assert!(!glass_ui::flat(&ctx));
        glass_ui::set_flat(&ctx, true);
        assert!(glass_ui::flat(&ctx));
        glass_ui::begin(&ctx, true);
        assert!(!glass_ui::flat(&ctx));
    }
}
