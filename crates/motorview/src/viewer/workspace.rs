//! motorworld's docked workspace (#793 phase 3a, the mockup `reference_materials/world-blender/motorworld-blender.html`):
//! panels along the window edges instead of motorview's floating Glass cards. The menu bar on top is the ribbon's
//! (`Ribbon::menu_bar`); this module docks the rest around the 3D view: the status bar at the bottom, the tool column on
//! the left, the right pane (the Outliner tree of the whole fill over Properties: a tab column of the view pages and the
//! fill's tabs beside the open one, under a breadcrumb), the view header with the armed tool's options over the view, and the view's own caption. The view is what is left between them: its rect frames the
//! camera (`cine::rect_cam`), so picking, gizmos and labels follow it. The window loop and the headless shot both call
//! `show`, so the two cannot drift apart. The widgets are the shared Glass ones in their flat Blender look (phase 3b,
//! `glass_ui::set_flat`, `flat_ui.rs`, colours `theme::flat`).

use super::ribbon::TRACKS;
use crate::drive::Session;
use crate::fill_gizmo::Mode;
use crate::glass_ui::{self, HintPart};
use crate::palette;
use crate::theme;
use crate::tune::{Page, Targets, Tune};
use crate::world_edit::{kind_icon, Cmd, Target, WorldEdit, WorldTab};
use crate::theme::flat as fc;
use egui::{Align, Align2, Color32, Frame, Layout, Margin, Pos2, RichText, Stroke, Ui, Vec2};

/// The status bar's height, points (the mockup's `ST`).
const STATUS_H: f32 = 22.0;
/// The tool column's width (the mockup's `TW`).
const TOOLS_W: f32 = 36.0;
/// The largest tool button of the column; it shrinks to `TOOL_MIN` when the window is short, then the column scrolls.
const TOOL_MAX: f32 = 30.0;
const TOOL_MIN: f32 = 24.0;
/// The gap between two tools of the column.
const TOOL_GAP: f32 = 2.0;
/// The Properties pane: its width (narrower under `PANE_NARROW_WIN` window points) and the range a drag gives it.
const PANE_W: f32 = 320.0;
const PANE_W_NARROW: f32 = 272.0;
const PANE_NARROW_WIN: f32 = 1152.0;
const PANE_MIN: f32 = 240.0;
const PANE_MAX: f32 = 560.0;
/// The page tab column of the Properties pane (the mockup's 34), its tabs' largest and least size and their gap.
const TABS_W: f32 = 34.0;
const TAB_MAX: f32 = 28.0;
const TAB_MIN: f32 = 20.0;
const TAB_GAP: f32 = 2.0;
/// The Outliner's share of the right pane's height (the mockup's 44 %), its least height and the grip under it.
const SPLIT: f32 = 0.44;
const SPLIT_MIN: f32 = 90.0;
const GRIP: f32 = 5.0;
/// The view header's height (the mockup's `VH`).
const HEADER_H: f32 = 26.0;
/// The grip's colour (the mockup's `--c-edge`) and while hovered or dragged.
const GRIP_BG: Color32 = fc::EDGE;
const GRIP_HOT: Color32 = fc::SUBHEAD;

/// A docked panel's frame: filled with `fill`, square, no rim (the 1 pt gap line between areas is the panel's separator,
/// `edge_lines`).
pub fn panel_frame(fill: Color32) -> Frame {
    Frame::NONE.fill(fill)
}

/// The panels' separator lines are the mockup's area gaps (`--c-edge`): set on the root `ui` before the panels.
pub fn edge_lines(ui: &mut Ui) {
    ui.visuals_mut().widgets.noninteractive.bg_stroke = Stroke::new(1.0, fc::EDGE);
}

/// What the workspace draws from and edits.
pub struct Ws<'a, 't> {
    pub world: &'a mut WorldEdit,
    pub tune: &'a mut Tune,
    pub sess: Option<&'a mut Session>,
    pub t: Targets<'t>,
    /// the world's texture names, sorted (the pickers)
    pub textures: &'a [String],
    /// the status bar: the mouse and key hint, a note, the frame rate
    pub hint: Vec<HintPart>,
    pub note: &'a str,
    pub fps: f32,
    pub track: u32,
    /// the menu bar's height (points), drawn before
    pub menu_h: f32,
    /// the view's camera (the axis gizmo turns with it)
    pub cam: crate::render::Camera,
}

/// Where the panels left the view, window pixels: its rect, and the panels' sizes on each side (the overlay's margins).
pub struct Out {
    pub view: [f32; 4],
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// The docked panels and the view's caption; the view's rect and the margins in window pixels.
pub fn show(ui: &mut Ui, ws: Ws<'_, '_>) -> Out {
    let Ws { world, tune, sess, mut t, textures, hint, note, fps, track, menu_h, cam } = ws;
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    edge_lines(ui);
    let fill = format!("track {track} fill · {}", if world.unsaved() { "unsaved" } else { "saved" });
    let bottom = egui::Panel::bottom("mw_status").exact_size(STATUS_H).frame(panel_frame(fc::TOP).inner_margin(Margin::symmetric(8, 0))).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("{fps:.0} fps")).font(theme::inter(11.0)).color(fc::DIM));
                ui.add_space(8.0);
                ui.label(RichText::new(&fill).font(theme::inter(11.0)).color(fc::LABEL));
                if !note.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(note).font(theme::inter(11.0)).color(fc::TEXT));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let w = ui.available_width();
                    glass_ui::hint_row_fit(ui, &hint, w);
                });
            });
        });
    });
    let left = egui::Panel::left("mw_tools").exact_size(TOOLS_W).resizable(false).frame(panel_frame(fc::TOP).inner_margin(Margin::symmetric(0, 6))).show(ui, |ui| {
        // 4 modes, the place tools, duplicate and delete, and two hairlines (11 points each)
        let n = 4 + crate::world_edit::Kind::ALL.len() + 2;
        let fit = ((ui.available_height() - 22.0) / n as f32 - TOOL_GAP).floor();
        let size = Vec2::splat(fit.clamp(TOOL_MIN, TOOL_MAX));
        egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = TOOL_GAP;
                let cmd = palette::tools(ui, world, Some(size));
                world.cmds.extend(cmd);
            });
        });
    });
    let win_w = ctx.content_rect().width();
    if tune.page.is_none() {
        // (F11 closes motorview's dock: here the pane stays, on its last page)
        tune.toggle();
    }
    // a selection made since the last pass (a view click, a key) brings its tab up while a fill tab is open; an Outliner
    // click always does (the first pass keeps the tab it starts with)
    let now = world.selected();
    let last_id = egui::Id::unique("mw_last_selection");
    let last = ctx.data(|d| d.get_temp::<Option<Target>>(last_id));
    if last != Some(now) {
        ctx.data_mut(|d| d.insert_temp(last_id, now));
        if let (Some(_), Some(t), Some(Page::World)) = (last, now, tune.page) {
            world.tab = t.tab();
        }
    }
    let right = egui::Panel::right("mw_pane")
        .resizable(true)
        .default_size(if win_w < PANE_NARROW_WIN { PANE_W_NARROW } else { PANE_W })
        .size_range(PANE_MIN..=PANE_MAX)
        .frame(panel_frame(fc::PANEL))
        .show(ui, |ui| {
            // the Outliner over Properties, split by a grip (its place a fraction of the pane, kept in egui memory)
            let room = ui.available_rect_before_wrap();
            let split_id = egui::Id::unique("mw_split");
            let frac = ctx.data(|d| d.get_temp::<f32>(split_id)).unwrap_or(SPLIT);
            let min = SPLIT_MIN.min(room.height() / 3.0);
            let top_h = (room.height() * frac).clamp(min, (room.height() - GRIP - min).max(min)).round();
            let tree = egui::Rect::from_min_size(room.min, Vec2::new(room.width(), top_h));
            let grip = egui::Rect::from_min_size(Pos2::new(room.left(), tree.bottom()), Vec2::new(room.width(), GRIP));
            let props = egui::Rect::from_min_max(Pos2::new(room.left(), grip.bottom()), room.max);
            let g = ui.interact(grip, split_id.with("grip"), egui::Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical);
            if g.dragged() {
                let f = (top_h + g.drag_delta().y) / room.height().max(1.0);
                ctx.data_mut(|d| d.insert_temp(split_id, f.clamp(0.1, 0.9)));
            }
            ui.painter().rect_filled(grip, 0.0, if g.hovered() || g.dragged() { GRIP_HOT } else { GRIP_BG });
            let mut tab_req = None;
            fixed_in(ui, tree, Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                tab_req = world.outliner_tree(ui);
            });
            if let Some(tab) = tab_req {
                (tune.page, world.tab) = (Some(Page::World), tab);
            }
            fixed_in(ui, props, Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                // the tab column's ground and its edge (`.ptabs`)
                let col = egui::Rect::from_min_size(props.min, Vec2::new(TABS_W, props.height()));
                ui.painter().rect_filled(col, 0.0, fc::TOP);
                ui.painter().vline(col.right() - 0.5, col.y_range(), Stroke::new(1.0, fc::EDGE));
                ui.vertical(|ui| {
                    ui.set_width(TABS_W);
                    // the tabs shrink to fit the pane's height (TAB_MAX .. TAB_MIN), then the column scrolls
                    let n = tune.pages().len() - 1 + WorldTab::ALL.len();
                    let size = ((ui.available_height() - 6.0 - 2.0 * 9.0) / n as f32 - TAB_GAP).floor().clamp(TAB_MIN, TAB_MAX);
                    egui::ScrollArea::vertical().id_salt("mw_props_tabs").auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                        ui.add_space(6.0);
                        ui.spacing_mut().item_spacing.y = TAB_GAP;
                        let tab = |ui: &mut Ui, icon: &str, name: &str, on: bool| {
                            let mut hit = false;
                            ui.horizontal(|ui| {
                                ui.add_space((TABS_W - size) / 2.0);
                                hit = glass_ui::rail_item_sized(ui, icon, on, size).on_hover_text(name).clicked();
                            });
                            hit
                        };
                        for &p in tune.pages() {
                            if p != Page::World {
                                if tab(ui, p.icon(), p.name(), tune.page == Some(p)) {
                                    tune.page = Some(p);
                                }
                                continue;
                            }
                            // the fill's tabs in place of motorview's one World page
                            glass_ui::rail_sep(ui);
                            for wt in WorldTab::ALL {
                                if wt == WorldTab::File {
                                    glass_ui::rail_sep(ui);
                                }
                                if tab(ui, wt.icon(), wt.name(), tune.page == Some(Page::World) && world.tab == wt) {
                                    (tune.page, world.tab) = (Some(Page::World), wt);
                                }
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                    ui.add_space(6.0);
                    ui.set_width(ui.available_width() - 6.0);
                    let page = tune.page.unwrap_or(Page::World);
                    // the breadcrumb of a fill tab, else the page's name (the sub line is not shown: the status bar has
                    // the fill state)
                    let crumb = (page == Page::World).then(|| world.crumb(world.tab));
                    let mut head = |ui: &mut Ui, _: &str| match &crumb {
                        Some(c) => crumb_line(ui, c),
                        None => {
                            ui.label(RichText::new(format!("{}  {}", page.icon(), page.name())).font(theme::inter_semi(12.0)).color(fc::TEXT));
                        }
                    };
                    // the command search's harvest and a property search see every fill tab, so a found row shows
                    let every = tune.searching();
                    tune.page_body(ui, sess, &mut t, &mut |p, ui| {
                        if p != Page::World {
                            return;
                        }
                        if every || glass_ui::harvesting() {
                            for wt in WorldTab::ALL {
                                world.tab_body(ui, wt, textures);
                            }
                        } else {
                            world.tab_body(ui, world.tab, textures);
                        }
                    }, &mut head);
                });
            });
            ui.advance_cursor_after_rect(room);
        });
    let header = egui::Panel::top("mw_view_header").frame(panel_frame(fc::PANEL).inner_margin(Margin::symmetric(6, 3))).show(ui, |ui| {
        ui.set_min_height(HEADER_H - 6.0);
        view_header(ui, world, textures, tune, &mut t)
    });
    // the view: what the panels left; its caption is painted, not laid out, so the view keeps the mouse
    let view = ui.available_rect_before_wrap();
    let p = ui.painter();
    let shadow = Color32::from_black_alpha(160);
    // the mockup's `.vtext`: white, a 1 pt shadow, the first word SemiBold on the first line, the second line at .8
    let line = |y: f32, head: &str, rest: &str, semi: bool, a: f32| {
        let at = Pos2::new(view.left() + 10.0, view.top() + y);
        let hf = if semi { theme::inter_semi(12.0) } else { theme::inter(12.0) };
        for (d, c) in [(Vec2::new(0.0, 1.0), shadow), (Vec2::ZERO, Color32::WHITE.gamma_multiply(a))] {
            let r = p.text(at + d, Align2::LEFT_TOP, head, hf.clone(), c);
            p.text(Pos2::new(r.right() + 4.0, at.y) + d, Align2::LEFT_TOP, rest, theme::inter(12.0), c);
        }
    };
    let name = TRACKS.get(track.clamp(1, 8) as usize - 1).copied().unwrap_or("");
    line(8.0, "Perspective", "· free camera", true, 1.0);
    line(25.0, name, &format!("· fill: {}{}", crate::world_edit::pieces_text(world.file.pieces.len()), if world.unsaved() { " · unsaved" } else { "" }), false, 0.8);
    axis_gizmo(p, view, &cam);
    Out {
        view: [view.left() * ppp, view.top() * ppp, view.width() * ppp, view.height() * ppp],
        top: (menu_h + header.response.rect.height()) * ppp,
        right: right.response.rect.width() * ppp,
        bottom: bottom.response.rect.height() * ppp,
        left: left.response.rect.width() * ppp,
    }
}

/// Draw `add` in `room`, clipped to it: an egui panel grows to fit its content, and a docked panel must keep the width it
/// was given (the World page's rows are wider than the pane's default).
fn fixed_in(ui: &mut Ui, room: egui::Rect, layout: Layout, add: impl FnOnce(&mut Ui)) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(layout));
    child.set_clip_rect(room.intersect(ui.clip_rect()));
    add(&mut child);
}

/// The Properties breadcrumb (the mockup's `.pcrumb`): Fill › group › the selected item, the last bright.
fn crumb_line(ui: &mut Ui, parts: &[String]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(crate::icons::MOUNTAIN).size(12.0).color(fc::DIM));
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                ui.label(RichText::new(crate::icons::CHEVRON_RIGHT).size(10.0).color(fc::DIM));
            }
            let last = i + 1 == parts.len();
            let font = if last { theme::inter_semi(12.0) } else { theme::inter(12.0) };
            ui.label(RichText::new(part).font(font).color(if last { Color32::from_rgb(0xe8, 0xe8, 0xe8) } else { fc::DIM }));
        }
    });
}

/// The view header (the mockup's `.viewhdr`): the armed tool's options (its title, fields, Remove last / Finish /
/// Cancel), or the select tool and gizmo mode when none is armed; the race's weather and the Holes switch on the right.
fn view_header(ui: &mut Ui, world: &mut WorldEdit, textures: &[String], tune: &mut Tune, t: &mut Targets<'_>) {
    use motor_sim::Weather;
    /// the Weather page's three, in its order (as the motorworld ribbon's Sky & weather group)
    const ALL: [Weather; 3] = [Weather::Dry, Weather::LightRain, Weather::Rain];
    // the right group (weather, Holes) at the right edge, its width from the last pass; the tool's options wrap in the
    // room left of it
    let rid = egui::Id::unique("mw_view_header_right");
    let right_w = ui.ctx().data(|d| d.get_temp::<f32>(rid)).unwrap_or(240.0);
    let total = ui.available_width();
    ui.horizontal_top(|ui| {
        let room = (total - right_w - 16.0).max(80.0);
        ui.allocate_ui_with_layout(Vec2::new(room, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(room);
            ui.horizontal_wrapped(|ui| match world.armed() {
                Some(kind) => palette::options_body(ui, world, textures, kind),
                None => {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mode = match world.mode {
                        Mode::Handles => "handles",
                        Mode::Move => "move gizmo",
                        Mode::Rotate => "rotate gizmo",
                        Mode::Scale => "scale gizmo",
                    };
                    ui.label(RichText::new(crate::icons::MOUSE_POINTER).size(13.0).color(fc::ACTIVE));
                    ui.label(RichText::new("Select").font(theme::inter_semi(12.0)).color(fc::TEXT));
                    glass_ui::vsep(ui, 16.0);
                    ui.label(RichText::new(mode).font(theme::inter(12.0)).color(fc::DIM));
                    if let Some(k) = world.sel.and_then(|i| world.file.pieces.get(i)).map(crate::world_edit::kind_of) {
                        glass_ui::vsep(ui, 16.0);
                        ui.label(RichText::new(kind_icon(k)).size(12.0).color(fc::DIM));
                        ui.label(RichText::new(format!("{} #{}", k.name().to_lowercase(), world.sel.unwrap_or(0))).font(theme::inter(12.0)).color(fc::TEXT));
                    }
                }
            });
        });
        let r = ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let start = ui.cursor().max.x;
            let holes = [glass_ui::SegOpt { icon: "", text: "Holes" }];
            if ui.scope(|ui| glass_ui::seg(ui, &holes, if world.holes { 0 } else { 1 }, None)).inner.is_some() {
                world.cmds.push(Cmd::Holes);
            }
            let now = t.track_weather.as_ref().map_or(Weather::Dry, |w| w.1);
            let i = ALL.iter().position(|&w| w == now).unwrap_or(0);
            let opts = [glass_ui::SegOpt { icon: "", text: "DRY" }, glass_ui::SegOpt { icon: "", text: "LIGHT" }, glass_ui::SegOpt { icon: "", text: "HEAVY" }];
            if let Some(n) = glass_ui::seg(ui, &opts, i, None).filter(|&n| n != i) {
                tune.weather_set = Some(ALL[n]);
                t.view.remaster.weather_tune = None;
            }
            start - ui.min_rect().left()
        });
        ui.ctx().data_mut(|d| d.insert_temp(rid, r.inner));
    });
}

/// The axis gizmo's size (the mockup's `.gizmo`: 66 square, 12 from the view's right, 10 from its top), its arm and dot.
const GIZMO: f32 = 66.0;
const GIZMO_ARM: f32 = 25.0;
const GIZMO_DOT: f32 = 6.0;
/// X, Y, Z (the mockup's red, green, blue).
const GIZMO_COLS: [Color32; 3] = [Color32::from_rgb(0xe8, 0x48, 0x3c), Color32::from_rgb(0x78, 0xb8, 0x4a), Color32::from_rgb(0x4a, 0x86, 0xd8)];

/// The game's X, Y and Z axes seen through a camera of view-space basis `right`, `up`, `forward` (the game's z is the
/// view space's -z): each tip's offset from the gizmo's centre in points (y down) and its depth (positive = away from
/// the eye), drawn far to near.
pub fn gizmo_points(right: glam::Vec3, up: glam::Vec3, forward: glam::Vec3) -> [(Vec2, f32); 3] {
    [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::NEG_Z].map(|a| (Vec2::new(a.dot(right), -a.dot(up)) * GIZMO_ARM, a.dot(forward)))
}

/// Blender's navigation gizmo, painted (it does not take clicks): the game's axes as coloured arms with lettered dots
/// at the view's top right, turning with the camera.
fn axis_gizmo(p: &egui::Painter, view: egui::Rect, cam: &crate::render::Camera) {
    let c = Pos2::new(view.right() - 12.0 - GIZMO / 2.0, view.top() + 10.0 + GIZMO / 2.0);
    p.circle_filled(c, GIZMO / 2.0 - 3.0, Color32::from_white_alpha(18));
    let pts = gizmo_points(cam.right(), cam.up(), cam.forward());
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| pts[b].1.total_cmp(&pts[a].1));
    for i in order {
        let (d, _) = pts[i];
        let tip = c + d;
        p.line_segment([c, tip], Stroke::new(2.0, GIZMO_COLS[i]));
        p.circle_filled(tip, GIZMO_DOT, GIZMO_COLS[i]);
        p.text(tip + Vec2::new(0.0, 0.5), Align2::CENTER_CENTER, ["X", "Y", "Z"][i], theme::inter_semi(9.0), Color32::from_rgb(0x11, 0x11, 0x11));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Camera;

    fn near(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    #[test]
    fn the_gizmo_turns_with_the_camera() {
        // looking along the game's +z (view -z), level: X right, Y up, Z away from the eye
        let c = Camera::new(glam::Vec3::ZERO, 0.0, 0.0);
        let p = gizmo_points(c.right(), c.up(), c.forward());
        assert!(near(p[0].0, Vec2::new(GIZMO_ARM, 0.0)));
        assert!(near(p[1].0, Vec2::new(0.0, -GIZMO_ARM)));
        assert!(near(p[2].0, Vec2::ZERO) && p[2].1 > 0.99);
        // a quarter turn: X now points away or towards, Z sideways
        let c = Camera::new(glam::Vec3::ZERO, std::f32::consts::FRAC_PI_2, 0.0);
        let p = gizmo_points(c.right(), c.up(), c.forward());
        assert!(p[0].0.x.abs() < 1e-3 && p[0].1.abs() > 0.99);
        assert!((p[2].0.x.abs() - GIZMO_ARM).abs() < 1e-3);
        // looking down: Y points at the eye (drawn last, at the centre), Z goes up the gizmo
        let c = Camera::new(glam::Vec3::ZERO, 0.0, -std::f32::consts::FRAC_PI_2 + 1e-4);
        let p = gizmo_points(c.right(), c.up(), c.forward());
        assert!(p[1].1 < -0.99 && p[1].0.length() < 0.01);
        assert!(p[2].0.y < -GIZMO_ARM * 0.99);
    }
}
