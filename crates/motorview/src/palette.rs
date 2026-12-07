//! DEBUG World Editor chrome (re-notes/15-motorview-overhaul.md "Glass World Editor"): the tool palette (gizmo
//! modes, place tools, duplicate / delete) and the tool options strip, two floating glass cards under the
//! toolbar (concept A `#palette` and `#opts`). Both only push `Cmd`s and set `WorldEdit` state; the editor
//! logic is in world_edit.rs. They are `Area`s, not panels, so only the cards take the mouse and the dock does
//! not move when the strip opens.

use crate::fill_gizmo::Mode;
use crate::glass_ui;
use crate::icons as ic;
use crate::theme;
use crate::world_edit::{kind_icon, Cmd, Kind, WorldEdit};
use egui::{Area, FontId, Id, Margin, Order, Pos2, RichText, Ui, Vec2};

/// The palette card's width (`#palette`), points: two columns of tools and 7 either side.
const W: f32 = 2.0 * TOOL_W + COL_GAP + 2.0 * PAD;
/// A tool button's width (`glass_ui::tool_sm`).
const TOOL_W: f32 = 42.0;
/// The gap between the two tool columns.
const COL_GAP: f32 = 3.0;
/// The card's room left and right of the columns.
const PAD: f32 = 7.0;
/// The room left and right of a hairline between the tool groups.
const SEP_PAD: f32 = 13.0;
/// The gap between the cards and the window edge / each other.
const GAP: f32 = 12.0;

/// The palette at the left edge, `top` points down (under the toolbar) and `bottom` points clear of the window's
/// bottom edge (the status bar); it scrolls when the window is too short for all its tools. Returns its right edge
/// in points (the card and its gap), for the overlay labels to keep clear of it.
pub fn palette(ui: &mut Ui, w: &mut WorldEdit, top: f32, bottom: f32) -> f32 {
    let ctx = ui.ctx().clone();
    // the tools' own height last frame sizes the scroll area (the first frame shows it at the room it has)
    let room = (ctx.content_rect().height() - top - bottom - 12.0 - 12.0).max(120.0);
    let hid = Id::unique("world_palette_h");
    let vis = ctx.data(|d| d.get_temp::<f32>(hid)).unwrap_or(f32::INFINITY).min(room);
    let r = Area::new(Id::unique("world_palette")).order(Order::Middle).fixed_pos(Pos2::new(GAP, top)).constrain(false).show(&ctx, |ui| {
        let fr = glass_ui::glass_frame(&ctx).inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| {
            ui.set_width(W);
            ui.spacing_mut().item_spacing.y = 3.0;
            let out = egui::ScrollArea::vertical().max_height(vis).min_scrolled_height(vis).auto_shrink([false, false]).show(ui, |ui| ui.vertical_centered(|ui| tools(ui, w, None)).inner);
            ctx.data_mut(|d| d.insert_temp(hid, out.content_size.y));
            w.cmds.extend(out.inner);
        });
        glass_ui::finish(&ctx, &fr.response);
        fr.response.rect
    });
    r.inner.right() + GAP
}

/// The gizmo modes' tools: mode, icon, hover text.
const MODES: [(Mode, &str, &str); 4] = [(Mode::Handles, ic::MOUSE_POINTER, "Select (handles)  [Ctrl+Q]"), (Mode::Move, ic::MOVE, "Move gizmo  [Ctrl+W]"), (Mode::Rotate, ic::ROTATE, "Rotate gizmo  [Ctrl+T]"), (Mode::Scale, ic::SCALE, "Scale gizmo  [Ctrl+B]")];

/// The palette's tools: the gizmo modes, the place tools, duplicate and delete, with hairlines between the groups.
/// `column` = one column of tools that size (motorworld's docked toolbar, #793), else two columns of `tool_sm` (the
/// card). The gizmo mode is lit blue (with no place tool armed), the armed place tool orange. A click on the armed tool
/// disarms it; any other click is the returned `Cmd`.
pub fn tools(ui: &mut Ui, w: &mut WorldEdit, column: Option<Vec2>) -> Option<Cmd> {
    let mut cmd = None;
    let tool = |ui: &mut Ui, icon: &str, on: bool, armed: bool| match column {
        Some(size) => glass_ui::tool_sized(ui, icon, on, armed, size),
        None => glass_ui::tool_sm(ui, icon, on, armed),
    };
    let per = if column.is_some() { 1 } else { 2 };
    let sep = |ui: &mut Ui| match column {
        Some(size) => glass_ui::palette_sep(ui, size.x - 8.0),
        None => glass_ui::palette_sep(ui, W - 2.0 * SEP_PAD),
    };
    let row = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| if column.is_some() { add(ui) } else { tool_row(ui, add) };
    for set in MODES.chunks(per) {
        row(ui, &mut |ui| {
            for &(m, icon, tip) in set {
                if tool(ui, icon, w.mode == m && w.armed().is_none(), false).on_hover_text(tip).clicked() {
                    cmd = Some(Cmd::Gizmo(m));
                }
            }
        });
    }
    sep(ui);
    for set in Kind::ALL.chunks(per) {
        row(ui, &mut |ui| {
            for &k in set {
                let on = w.armed() == Some(k);
                if tool(ui, kind_icon(k), false, on).on_hover_text(tool_tip(k)).clicked() {
                    if on {
                        w.disarm();
                    } else {
                        cmd = Some(Cmd::Start(k));
                    }
                }
            }
        });
    }
    sep(ui);
    row(ui, &mut |ui| {
        ui.add_enabled_ui(w.sel.is_some(), |ui| {
            if tool(ui, ic::COPY, false, false).on_hover_text("duplicate  [Ctrl+D]").clicked() {
                cmd = Some(Cmd::Duplicate);
            }
            if tool(ui, ic::TRASH, false, false).on_hover_text("delete  [Delete]").clicked() {
                cmd = Some(Cmd::Delete);
            }
        });
    });
    cmd
}

/// A place tool's hover text (the palette, motorworld's toolbar and Place menu).
pub fn tool_tip(k: Kind) -> String {
    match k.key() {
        Some(d) => format!("place {}  [Ctrl+{d}]", k.name()),
        // (#626 phase 2: a paint tool, not a piece)
        None if k == Kind::Glass => "paint glass (Remaster): click a window, Shift only that piece".to_string(),
        None if k == Kind::Hide => "hide original objects (Remaster, World fill): click one, a box fits round it".to_string(),
        None if k == Kind::Cover => "cover boxes (Remaster, World fill): click the road, the box overrides the rain and the sun shade inside it and can cast a shadow".to_string(),
        None => format!("place {}", k.name()),
    }
}

/// One row of the palette: up to two tools side by side, from the left column.
fn tool_row(ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = COL_GAP;
        ui.add_space(PAD);
        add(ui);
    });
}

/// A strip button (`Remove last`, `Finish`, `Cancel`): icon and Rajdhani capitals.
fn strip_button(ui: &mut Ui, icon: &str, text: &str, enabled: bool, tip: &str) -> bool {
    if glass_ui::flat(ui.ctx()) {
        // motorworld (#793): a flat button in its own case
        return ui.add_enabled(enabled, egui::Button::new(format!("{icon}  {text}")).min_size(Vec2::new(0.0, crate::flat_ui::ROW_H))).on_hover_text(tip).clicked();
    }
    ui.add_enabled(enabled, egui::Button::new(RichText::new(format!("{icon}  {}", text.to_uppercase())).font(theme::glass_font(14.0))).min_size(Vec2::new(0.0, 30.0))).on_hover_text(tip).clicked()
}

/// The tool options strip, `left` points from the window edge and `top` down, while a place tool is armed; at most
/// `max_w` wide (it wraps onto a second line beyond, #688). Nothing is drawn when no tool is armed.
pub fn options(ui: &mut Ui, w: &mut WorldEdit, textures: &[String], top: f32, left: f32, max_w: f32) {
    let Some(kind) = w.armed() else { return };
    let ctx = ui.ctx().clone();
    Area::new(Id::unique("world_options")).order(Order::Middle).fixed_pos(Pos2::new(left, top)).show(&ctx, |ui| {
        let fr = glass_ui::glass_frame(&ctx).inner_margin(Margin::symmetric(14, 6)).show(ui, |ui| {
            ui.set_max_width((max_w - 28.0).max(200.0));
            ui.horizontal_wrapped(|ui| options_body(ui, w, textures, kind));
        });
        glass_ui::finish(&ctx, &fr.response);
    });
}

/// The options strip's contents for the armed place tool `kind`, left to right (a wrapping row is the caller's): its title,
/// its options, Remove last / Finish where it draws points, Cancel. The floating strip (`options`) and motorworld's view
/// header (#793) draw it.
pub fn options_body(ui: &mut Ui, w: &mut WorldEdit, textures: &[String], kind: Kind) {
    let flat = glass_ui::flat(ui.ctx());
    ui.spacing_mut().item_spacing.y = if flat { 3.0 } else { 6.0 };
    ui.spacing_mut().item_spacing.x = if flat { 8.0 } else { 10.0 };
    ui.spacing_mut().interact_size.y = if flat { crate::flat_ui::ROW_H } else { 32.0 };
    let title = match kind {
        Kind::Plant => "plant brush".to_string(),
        Kind::Object => "structure".to_string(),
        Kind::Lamp => "lamp post".to_string(),
        _ => kind.name().to_string(),
    };
    if flat {
        // motorworld (#793): the armed tool's name, its icon blue as the tool column's
        ui.label(RichText::new(kind_icon(kind)).size(13.0).color(theme::flat::ACTIVE));
        ui.label(RichText::new(glass_ui::cap_first(&title)).font(theme::inter_semi(12.0)).color(theme::flat::TEXT));
    } else {
        ui.label(RichText::new(format!("{}  {}", kind_icon(kind), title.to_uppercase())).font(theme::glass_font(15.0)).color(theme::ORANGE));
    }
    glass_ui::vsep(ui, 24.0);
    match kind {
        Kind::Plant => w.brush_ui(ui, textures),
        Kind::Lamp => w.lamp_ui(ui),
        Kind::Ground => w.ground_ui(ui),
        Kind::Object => {
            w.object_ui(ui);
            glass_ui::vsep(ui, 24.0);
            let text = if w.capture { "Click a building" } else { "New stamp" };
            if strip_button(ui, ic::SCAN, text, !w.capture, "click a building on the track: a stamp box is fitted round the whole building (on plain ground: a default box to size with the gizmos), then place copies of it (Stamps section)") {
                w.start_capture();
            }
        }
        Kind::Water => {
            ui.label(RichText::new("click the shore points; the water level is the average height of your points, a little above the ground").size(13.0).color(theme::DIM));
        }
        Kind::Hide => {
            ui.label(RichText::new("click an original object (a lamp post, a sign...): a box fits round it and hides it in Remaster with the World fill; click a hidden one to select its box").size(13.0).color(theme::DIM));
        }
        Kind::Cover => {
            ui.label(RichText::new("click the road: a box that sets the rain and sun shade in it, or casts a shadow").size(13.0).color(theme::DIM));
        }
        Kind::Glass => {
            ui.label(RichText::new("click a window: its texture becomes glass everywhere (Shift: only that piece); click glass to select it").size(13.0).color(theme::DIM));
        }
        _ => {
            glass_ui::cap_label(ui, "points");
            ui.label(RichText::new(w.points().to_string()).font(FontId::monospace(13.0)).color(theme::WHITE));
        }
    }
    if !matches!(kind, Kind::Plant | Kind::Object | Kind::Lamp | Kind::Glass | Kind::Hide | Kind::Cover) {
        glass_ui::vsep(ui, 24.0);
        if strip_button(ui, ic::UNDO, "Remove last", w.points() > 0, "Backspace") {
            w.cmds.push(Cmd::Back);
        }
        if strip_button(ui, ic::CIRCLE_DOT, "Finish", true, "Enter") {
            w.cmds.push(Cmd::Finish);
        }
    }
    if strip_button(ui, ic::CLOSE, "Cancel", true, "Esc") {
        w.disarm();
    }
}
