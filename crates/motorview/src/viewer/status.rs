//! DEBUG motorview's status bar (re-notes/15-motorview-overhaul.md, Glass #395): a 28 pt glass card along the
//! bottom. Left: what the mouse and keys do now, as key caps. Then the latest note with its dot. Right: the sim's
//! state (blinking while it runs), its speed, frame time, FPS and the render mode. The right group is whole at any
//! width; the left parts share what it leaves, the hint shortened first, then the note (#727).

use egui::{Align, FontId, Galley, Layout, RichText, Ui};
use crate::glass_ui::{self, HintPart};
use crate::icons;
use crate::theme;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct StatusBar<'a> {
    pub hint: Vec<HintPart>,
    pub note: &'a str,
    /// a tag after the note (the World Editor's "unsaved · 3 changes")
    pub tag: Option<String>,
    pub fps: f32,
    /// the sim is paused / its speed factor (`DebugState`)
    pub paused: bool,
    pub speed: f32,
    /// the sim's state and speed are shown (not in motorworld, whose race stays paused, #793)
    pub sim: bool,
    /// the render mode's name (Classic / Remaster)
    pub mode: &'static str,
    /// a background job (the Cine render): its text, progress 0..1 (None: not known) and the flag its cancel button sets
    pub job: Option<(String, Option<f32>, &'a AtomicBool)>,
    /// the dock's tuning changes an exit would lose (#434): above 0, the "N CHANGED" chip that opens the Changes card
    pub changes: usize,
    /// the Changes card is open (the chip is lit)
    pub changes_open: bool,
}

/// What the bar drew: its height in points (margins included) and the changes chip, when shown.
pub struct Shown {
    pub h: f32,
    pub chip: Option<egui::Response>,
}

/// The card's height and its margins around it (points).
const H: f32 = 28.0;
/// The spacing between the left parts.
const GAP: f32 = 6.0;
/// A separator or the note's dot with the spacing after it: `status_sep` is 1 wide, the dot 7.
const SEP_W: f32 = 1.0 + GAP;
const DOT_W: f32 = 7.0 + GAP;
/// In a narrow window: the width held back for the note before the hint takes the rest, and the least it is drawn in.
const NOTE_KEEP: f32 = 180.0;
const NOTE_MIN: f32 = 40.0;
const JOB_BAR_W: f32 = 120.0;
/// The room around the text in the unsaved tag and in the changes chip.
const TAG_PAD: f32 = 16.0;
const CHIP_PAD: f32 = 34.0;

impl StatusBar<'_> {
    /// The bar along the bottom edge (add it before the side panels).
    pub fn show(&self, ui: &mut Ui) -> Shown {
        let ctx = ui.ctx().clone();
        let mut chip = None;
        let r = egui::Panel::bottom("status")
            .exact_size(H + 20.0)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 12, right: 12, top: 10, bottom: 10 }))
            .show(ui, |ui| {
                let card = glass_ui::glass_frame(&ctx).corner_radius(9).inner_margin(egui::Margin::symmetric(14, 0)).show(ui, |ui| {
                    ui.set_height(H - 2.0);
                    ui.set_width(ui.available_width());
                    ui.horizontal_centered(|ui| {
                        // the right group first: the left parts get what it leaves, so the two never meet
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            ui.label(RichText::new(self.mode.to_uppercase()).font(theme::glass_font(13.0)).color(theme::S1));
                            glass_ui::status_sep(ui);
                            let (fps, ms) = if self.fps > 0.5 { (format!("{:.0}", self.fps), format!("{:.1} ms", 1000.0 / self.fps)) } else { ("-".into(), "-".into()) };
                            metric(ui, "FPS", &fps);
                            metric(ui, "FRAME", &ms);
                            if self.sim {
                                glass_ui::status_sep(ui);
                                metric(ui, "SPEED", &format!("x{}", self.speed));
                                // blinks while the sim runs (`hudBlink` 1.6 s)
                                let (text, icon, glow) = if self.paused { ("SIM PAUSED", icons::PAUSE, 1.0) } else { ("SIM RUNNING", icons::PLAY, 0.65 + 0.35 * (std::f64::consts::TAU * ui.input(|i| i.time) / 1.6).cos() as f32) };
                                if !self.paused {
                                    ui.ctx().request_repaint();
                                }
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    ui.label(RichText::new(text).font(theme::glass_font(11.0)).color(theme::ORANGE));
                                    ui.label(RichText::new(icon).size(13.0).color(theme::ORANGE.gamma_multiply(glow)));
                                });
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = GAP;
                                // nothing of the left parts is drawn past their room (the sides only: key caps cast a shadow below)
                                let mut clip = ui.clip_rect();
                                clip.max.x = clip.max.x.min(ui.max_rect().right());
                                ui.set_clip_rect(clip);
                                chip = self.left(ui);
                            });
                        });
                    });
                });
                glass_ui::finish(&ctx, &card.response);
            })
            .response;
        Shown { h: r.rect.height(), chip }
    }

    /// The left parts in the room the right group leaves: hint, job, note, tag, changes chip (returned). The job, tag
    /// and chip keep their width and the note up to `NOTE_KEEP`; the hint is cut to the rest, then the note.
    fn left(&self, ui: &mut Ui) -> Option<egui::Response> {
        // widths with the spacing after each part
        let tail = self.tag.as_ref().map_or(0.0, |t| GAP + tag_galley(ui, t).size().x + TAG_PAD + GAP)
            + if self.changes > 0 { SEP_W + chip_galley(ui, self.changes).size().x + CHIP_PAD + GAP } else { 0.0 };
        let job = self.job.as_ref().map_or(0.0, |(text, part, _)| {
            let bar = if part.is_some() { JOB_BAR_W + GAP } else { 0.0 };
            SEP_W + text_width(ui, text) + GAP + bar + text_width(ui, "cancel") + 2.0 * ui.spacing().button_padding.x + GAP
        });
        let note_w = if self.note.is_empty() { 0.0 } else { text_width(ui, self.note) };
        let note_keep = if self.note.is_empty() { 0.0 } else { SEP_W + DOT_W + note_w.min(NOTE_KEEP) + GAP };
        glass_ui::hint_row_fit(ui, &self.hint, ui.available_width() - job - tail - note_keep);
        if let Some((text, part, cancel)) = &self.job {
            glass_ui::status_sep(ui);
            ui.label(RichText::new(text).size(13.0).color(theme::TEXT));
            if let Some(p) = part {
                ui.add(egui::ProgressBar::new(*p).desired_width(JOB_BAR_W).desired_height(8.0));
            }
            if ui.small_button("cancel").clicked() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        let room = ui.available_width() - tail - SEP_W - DOT_W - GAP;
        if !self.note.is_empty() && room >= note_w.min(NOTE_MIN) {
            glass_ui::status_sep(ui);
            let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.5, egui::Color32::from_rgb(0x7c, 0xf0, 0xa8).gamma_multiply(0.25));
            ui.painter().circle_filled(dot.center(), 3.5, egui::Color32::from_rgb(0x7c, 0xf0, 0xa8));
            ui.scope(|ui| {
                ui.set_max_width(room);
                // cut with "…", the whole text on hover
                ui.add(egui::Label::new(RichText::new(self.note).size(13.0).color(theme::TEXT)).truncate());
            });
        }
        if let Some(t) = &self.tag {
            ui.add_space(GAP);
            tag(ui, t);
        }
        if self.changes == 0 {
            return None;
        }
        glass_ui::status_sep(ui);
        let r = changes_chip(ui, self.changes, self.changes_open);
        Some(r.on_hover_text("tuning changes in the dock: click for the list (Copy as Markdown, reset per row)"))
    }
}

/// The width of a 13 pt label of the bar.
fn text_width(ui: &Ui, text: &str) -> f32 {
    let font = FontId::new(13.0, egui::TextStyle::Body.resolve(ui.style()).family);
    ui.painter().layout_no_wrap(text.to_string(), font, theme::TEXT).size().x
}

/// The changes chip's text.
fn chip_galley(ui: &Ui, n: usize) -> Arc<Galley> {
    ui.painter().layout_no_wrap(format!("{n} CHANGED"), theme::glass_font(10.0), theme::ORANGE_TEXT)
}

/// The tuning changes chip (#434): the unsaved tag's orange pill with an icon and "N CHANGED", clickable; filled
/// while the card is open.
fn changes_chip(ui: &mut Ui, n: usize, open: bool) -> egui::Response {
    let g = chip_galley(ui, n);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(g.size().x + CHIP_PAD, 18.0), egui::Sense::click());
    let fill = theme::ORANGE.gamma_multiply(if open { 0.22 } else if r.hovered() { 0.14 } else { 0.08 });
    ui.painter().rect(rect, 7.0, fill, egui::Stroke::new(1.0, theme::ORANGE.gamma_multiply(if open || r.hovered() { 0.9 } else { 0.6 })), egui::StrokeKind::Inside);
    ui.painter().text(egui::pos2(rect.left() + 13.0, rect.center().y), egui::Align2::CENTER_CENTER, icons::SLIDERS, egui::FontId::proportional(12.0), theme::ORANGE_TEXT);
    ui.painter().galley(egui::pos2(rect.left() + 24.0, rect.center().y - g.size().y / 2.0), g, egui::Color32::PLACEHOLDER);
    r
}

/// `FPS 144`: the caption in dim, the value in white mono, right to left.
fn metric(ui: &mut Ui, caption: &str, value: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(value).font(egui::FontId::monospace(12.0)).color(theme::WHITE));
        ui.label(RichText::new(caption).size(13.0).color(theme::DIM));
    });
}

/// The unsaved tag's text.
fn tag_galley(ui: &Ui, text: &str) -> Arc<Galley> {
    ui.painter().layout_no_wrap(text.to_uppercase(), theme::glass_font(10.0), theme::ORANGE_TEXT)
}

/// The unsaved tag (`.tagv`): an orange outlined pill.
fn tag(ui: &mut Ui, text: &str) {
    let g = tag_galley(ui, text);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(g.size().x + TAG_PAD, 18.0), egui::Sense::hover());
    ui.painter().rect(rect, 7.0, theme::ORANGE.gamma_multiply(0.08), egui::Stroke::new(1.0, theme::ORANGE.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, egui::Color32::PLACEHOLDER);
}

/// How long the sim-state toast lives (seconds): fade in, hold, fade out.
pub const TOAST_SECS: f32 = 1.4;

/// The sim-state toast: a glass pill with the play / pause icon and "SIM RUNNING" / "SIM PAUSED", centred in
/// `x_range` (the viewport between the docks) at `top` (points). `age` is seconds since the change. True while it is
/// still showing.
pub fn sim_toast(ctx: &egui::Context, paused: bool, age: f32, x_range: (f32, f32), top: f32) -> bool {
    if age >= TOAST_SECS {
        return false;
    }
    // .12 s in, .35 s out
    let alpha = (age / 0.12).min(1.0).min((TOAST_SECS - age) / 0.35).clamp(0.0, 1.0);
    let (text, icon) = if paused { ("SIM PAUSED", icons::PAUSE) } else { ("SIM RUNNING", icons::PLAY) };
    let r = egui::Area::new(egui::Id::unique("motorview-sim-toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2((x_range.0 + x_range.1) * 0.5, top))
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let card = glass_ui::glass_frame(ctx).corner_radius(10).inner_margin(egui::Margin::symmetric(18, 9)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.label(RichText::new(icon).size(18.0).color(theme::ORANGE));
                    ui.label(RichText::new(text).font(theme::glass_font(16.0)).color(theme::ORANGE));
                });
            });
            card.response
        });
    glass_ui::finish(ctx, &r.inner);
    ctx.request_repaint();
    true
}
