//! DEBUG motorview's Properties pane (` or F11; re-notes/00-debuger.md item 6): the long grids
//! the ribbon (`ribbon.rs`) has no room for. Live editing of the followed car's physics
//! parameters, the camera offsets and easing, the fog, sky and lamp tuning. Car, gravity and paint edits last until
//! the track or car is reloaded, the camera values until exit (Constants > Save tune.cfg keeps them); the status
//! bar's "N CHANGED" chip and its Changes card (`tune_changes`, #434) list them.

use crate::drive::{CamMode, CamTune, Session};
use crate::render::{CarLightTune, FogColour, FogStyle, FogTune, LampTune, LocalLightTune, RenderMode, SkySource, SkyTune, View};
use crate::sky_dyn::Recipe;
use crate::icons as ic;
use crate::glass_ui;
use crate::tune_changes::{self as tc, Change, Row, Sect, Snap, Val, F};
use egui::{ComboBox, Frame, Ui};
use glam::Vec3;
use motor_sim::race::fmt_ms;
use motor_sim::CarParams;

/// Sim time multipliers (- / =, the toolbar's Speed and the Sim page's Time scale).
pub const TIME_SCALES: [f32; 7] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0];

/// What the pane may edit besides the session.
pub struct Targets<'a> {
    pub view: &'a mut View,
    /// the mode drawn now (a previewed cine shot's `Mode` wins over `view.mode`): the Remaster-only pages say so in Classic (#432)
    pub shown: RenderMode,
    /// the key that flips Classic / Remaster (its binding, for the caption)
    pub mode_key: &'static str,
    /// REMASTER: the loaded track and its own fog values (`Look::fog`), for the fog page
    pub track_fog: Option<(u32, FogTune)>,
    /// REMASTER: the loaded track and its HDRI dome (sky.cfg values in `Dome`), for the sky page
    pub track_sky: Option<(u32, crate::sky::Dome)>,
    /// REMASTER: the loaded track and its own Dynamic sky recipe (`Look::sky`, #439), for the sky page
    pub track_atmos: Option<(u32, Recipe)>,
    /// REMASTER: the loaded track's own sun direction (`Look::sun_dir`, the MYW header's), shown while the recipe leaves it (#635)
    pub track_sun: Option<[f32; 3]>,
    /// the track's `Look::darkness` (#444 phase 7 stage C: a night track's day is anchored at its twilight)
    pub track_darkness: Option<f32>,
    /// REMASTER rain (#201): the loaded track, the race's weather and its rain look (`Look::weather`; None in a dry race), for the weather page
    pub track_weather: Option<(u32, motor_sim::Weather, Option<crate::weather::WeatherLook>)>,
    /// the followed car's paint as drawn and its own (the car file's Colour1..3), for the car page
    pub paint: Option<(Paint, Paint)>,
    /// REMASTER (#478): what loading the followed car's model file found (None: it has none), for the car page
    pub model: Option<&'a crate::scene::ModelCheck>,
    /// REMASTER local light: where the probe volume is (`Gpu::local_status`) and the probe
    /// gizmo layer (`debug::Layers::probes`; None: not offered)
    pub local_status: &'static str,
    pub probe_gizmos: Option<&'a mut bool>,
    /// the World Editor page's caption (the fill file and whether it is saved)
    pub world_sub: String,
    /// the sim's time scale: index into `TIME_SCALES` (the Sim page's dropdown and the toolbar's Speed share it)
    pub time_scale: &'a mut usize,
}

/// the rail card's width with its margins, the dock's default width with its left margin, and the rail slot of the
/// hairline before the World Editor page (`A-paddock` `i === 8`)
const RAIL_W: f32 = 76.0;
const DOCK_W: f32 = 404.0;
const WORLD_AT: usize = 9;

/// CarColour1..3 (CustomCarColours)
pub type Paint = [[u8; 3]; 3];

/// The pane's pages: what a ribbon group's launcher (`↘`) opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Sim,
    Car,
    Camera,
    Fog,
    Sky,
    Weather,
    Lamps,
    CarLights,
    LocalLight,
    World,
    Ghost,
    Cine,
    Constants,
}

impl Page {
    pub const ALL: [Page; 13] = [Page::Sim, Page::Car, Page::Camera, Page::Fog, Page::Sky, Page::Weather, Page::Lamps, Page::CarLights, Page::LocalLight, Page::World, Page::Ghost, Page::Cine, Page::Constants];

    pub fn name(self) -> &'static str {
        match self {
            Page::Sim => "sim",
            Page::Car => "car",
            Page::Camera => "camera",
            Page::Fog => "fog",
            Page::Sky => "sky",
            Page::Weather => "weather",
            Page::Lamps => "lamps",
            Page::CarLights => "car lights",
            Page::LocalLight => "local light",
            Page::World => "world editor",
            Page::Ghost => "ghost",
            Page::Cine => "cine",
            Page::Constants => "constants",
        }
    }

    /// The page edits only Remaster settings (nothing of it is drawn in Classic, #432).
    pub fn remaster_only(self) -> bool {
        matches!(self, Page::Fog | Page::Sky | Page::Weather | Page::Lamps | Page::CarLights | Page::LocalLight)
    }

    /// The icon of the page's tab in the strip.
    pub fn icon(self) -> &'static str {
        match self {
            Page::Sim => ic::CLOCK,
            Page::Car => ic::CAR,
            Page::Camera => ic::CAMERA,
            Page::Fog => ic::FOG,
            Page::Sky => ic::SUN,
            Page::Weather => ic::CLOUD,
            Page::Lamps => ic::BULB,
            Page::CarLights => ic::ZAP,
            Page::LocalLight => ic::SHADOW,
            Page::World => ic::MOUNTAIN,
            Page::Ghost => ic::GHOST,
            Page::Cine => ic::FILM,
            Page::Constants => ic::SLIDERS,
        }
    }

    pub fn parse(s: &str) -> Option<Page> {
        let s = if matches!(s, "fill" | "filleditor" | "world") { "world editor" } else { s };
        Page::ALL.into_iter().find(|p| p.name().replace(' ', "") == s || p.name() == s)
    }
}

#[derive(Default)]
pub struct Tune {
    /// the open page; None = the pane is closed
    pub page: Option<Page>,
    /// the page to come back to (F11)
    last: Option<Page>,
    /// per racer: the parameters as loaded, and the track's gravity (Reset buttons)
    orig: Vec<CarParams>,
    gravity: f32,
    /// set when 'save for track' was pressed: the caller writes `remaster/fog/trackNN.fog` (`fog::save`)
    pub fog_saved: Option<(u32, FogTune)>,
    /// set when the sky page's 'save for track' was pressed: track, yaw, exposure, sun follows; the
    /// caller writes `remaster/sky/sky.cfg` (`sky::save`) and resets `View::remaster.sky_tune`
    pub sky_saved: Option<(u32, f32, f32, bool)>,
    /// set when the sky page's Dynamic 'save for track' was pressed: the caller writes `remaster/sky/trackNN.sky`
    /// (`sky_dyn::save`)
    pub atmos_saved: Option<(u32, Recipe)>,
    /// set when the weather page's 'save for track' was pressed: the caller writes `remaster/weather/trackNN.weather`
    /// (`weather::save`)
    pub weather_saved: Option<(u32, crate::weather::WeatherLook)>,
    /// set when the weather page's Rain switch was flipped: the new state (true = wet); the caller wets or dries the race
    /// (motorview `apply_weather`)
    pub weather_set: Option<motor_sim::Weather>,
    /// set when the car page's paint was edited: car slot, CarColour1..3; the caller reloads the
    /// scene with it (CustomCarColours, `scene::load`) once no mouse button is down
    pub paint_req: Option<(usize, Paint)>,
    /// the dock's property search text
    search: String,
    /// the Constants page (`consts.rs`); its `reload_req` asks the viewer to reload the scene
    pub consts: crate::consts::ConstsPage,
    /// the camera values tune.cfg holds (at start, and after the Constants page's Save tune.cfg): a camera change
    /// equal to them is kept on exit (#434)
    pub cam_saved: CamTune,
    /// Ctrl+Z / Ctrl+Y for the dock's edits (#434); a car or track switch starts it afresh
    pub undo: tc::Undo,
    /// the command search asked for a harvest of the pages (#436), and its result
    harvest_req: bool,
    harvested: Option<Vec<(Page, glass_ui::Harvested)>>,
    /// the pages this program's dock has (#793: `motorworld` has fewer); empty = `Page::ALL`
    pages: &'static [Page],
}

pub const CAM_MODES: [(CamMode, &str); 6] = [(CamMode::Chase, "chase"), (CamMode::FarChase, "far chase"), (CamMode::InCar, "in-car"), (CamMode::Bumper, "bumper"), (CamMode::Goal, "goal"), (CamMode::Tv, "tv")];

impl Tune {
    /// A pane open on `page` (shots).
    pub fn shown(page: Page) -> Tune {
        Tune { page: Some(page), ..Default::default() }
    }

    /// The dock's property search text (shots).
    pub fn set_search(&mut self, text: &str) {
        self.search = text.to_string();
    }

    /// F11: close the pane, or open it on the page it showed last (first: Car, or the program's first page without it).
    pub fn toggle(&mut self) {
        match self.page.take() {
            Some(p) => self.last = Some(p),
            None => {
                let first = if self.pages().contains(&Page::Car) { Page::Car } else { self.pages()[0] };
                self.page = Some(self.last.unwrap_or(first));
            }
        }
    }

    /// The pages of this program's dock (`Page::ALL` unless `set_pages`, #793).
    pub fn pages(&self) -> &'static [Page] {
        if self.pages.is_empty() { &Page::ALL } else { self.pages }
    }

    /// Limit the dock to `pages` (in `Page::ALL` order, not empty).
    pub fn set_pages(&mut self, pages: &'static [Page]) {
        self.pages = pages;
    }

    /// Remember the loaded values (after a track or car switch).
    pub fn loaded(&mut self, sess: Option<&Session>) {
        self.orig = sess.map(|s| s.race.racers.iter().map(|r| r.tuned()).collect()).unwrap_or_default();
        self.gravity = sess.map_or(0.0, |s| s.race.world.gravity);
        self.undo.clear();
    }

    /// The loaded state: the racers' parameters and the gravity as loaded, `own` = each racer's own paint (the car
    /// files' Colour1..3), the camera's source values (what the Camera page's dots compare with).
    pub fn orig_snap(&self, own: &[Paint]) -> Snap {
        Snap { params: self.orig.clone(), gravity: self.gravity, paints: own.to_vec(), cam: CamTune::default() }
    }

    /// The changes of `now` (`Snap::now`) against the loaded state (#434).
    pub fn changes(&self, now: &Snap, own: &[Paint], groups: &[String]) -> Vec<Change> {
        tc::changes(now, &self.orig_snap(own), &self.cam_saved, groups)
    }

    /// The Properties dock (when a page is open) along the right edge: the page rail as its own glass card on the
    /// outer edge, then the dock card (header, property search, the page's sections). Returns both widths in
    /// points. `extra` draws the pages whose state lives in the viewer (`Page::World`, `Page::Ghost`, `Page::Cine`).
    pub fn pane(&mut self, ui: &mut Ui, mut sess: Option<&mut Session>, mut t: Targets, extra: &mut dyn FnMut(Page, &mut Ui)) -> f32 {
        if std::mem::take(&mut self.harvest_req) {
            self.harvested = Some(self.harvest(ui, sess.as_deref_mut(), &mut t, extra));
        }
        let Some(mut page) = self.page else { return 0.0 };
        let ctx = ui.ctx().clone();
        glass_ui::set_filter(&ctx, &self.search);
        glass_ui::set_reset_all(&ctx, false);
        let (mut close, mut reset_page) = (false, false);
        let (sub, not_shown) = self.sub(page, sess.as_deref(), &t);
        let pages = self.pages();
        // added first = outermost
        let rail = egui::Panel::right("props_tabs")
            .resizable(false)
            .exact_size(RAIL_W)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(egui::Margin { left: 8, right: 12, top: 0, bottom: 10 }))
            .show(ui, |ui| {
                let card = glass_ui::glass_frame(&ctx).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let all = pages.len() == Page::ALL.len();
                    for (i, &p) in pages.iter().enumerate() {
                        if all && i == WORLD_AT {
                            glass_ui::rail_sep(ui);
                        }
                        if glass_ui::rail_item(ui, p.icon(), page == p).on_hover_text(p.name()).clicked() {
                            page = p;
                        }
                    }
                });
                glass_ui::finish(&ctx, &card.response);
            })
            .response;
        let rail = rail.rect.width();
        let dock = egui::Panel::right("props")
            .resizable(true)
            .default_size(DOCK_W)
            .size_range(320.0..=760.0)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(egui::Margin { left: 12, right: 0, top: 0, bottom: 10 }))
            .show(ui, |ui| {
                let card = glass_ui::glass_frame(&ctx).inner_margin(egui::Margin::symmetric(10, 10)).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    (reset_page, close) = glass_ui::dock_header(ui, page.icon(), page.name(), &sub, not_shown);
                    ui.add_space(8.0);
                    glass_ui::search(ui, &mut self.search, "find a property");
                    ui.add_space(4.0);
                    glass_ui::set_reset_all(&ctx, reset_page);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.body(ui, page, sess, &mut t, extra));
                    if std::mem::take(&mut self.consts.saved) {
                        self.cam_saved = CamTune::live();
                    }
                });
                glass_ui::finish(&ctx, &card.response);
            })
            .response;
        self.page = if close {
            self.last = Some(page);
            None
        } else {
            Some(page)
        };
        dock.rect.width() + rail
    }

    /// The dock header's line under the page name, and whether the page is Remaster-only while Classic is shown (#432: it
    /// edits settings that Classic does not draw).
    fn sub(&self, page: Page, sess: Option<&Session>, t: &Targets) -> (String, bool) {
        let sub = match (page, sess) {
            (Page::Car, Some(s)) => format!("{} · followed", s.racer_label(s.focus)),
            (Page::Camera, Some(s)) => format!("{} · followed car", CAM_MODES.iter().find(|m| m.0 == s.cam).map_or("?", |m| m.1)),
            (Page::World, _) => t.world_sub.clone(),
            (Page::Constants, _) => self.consts.caption(),
            _ => String::new(),
        };
        let not_shown = t.shown == RenderMode::Classic && page.remaster_only();
        (if not_shown { format!("not shown in Classic · {} switches", t.mode_key) } else { sub }, not_shown)
    }

    /// The open page docked without the rail or a card (motorworld's Properties, #793): the harvest as `pane` does it, a
    /// header line (`head` draws the caller's breadcrumb before the property search, given the page's sub line), then the
    /// page's sections scrolled. The page tabs are the caller's (`page` is set from them).
    pub fn page_body(&mut self, ui: &mut Ui, mut sess: Option<&mut Session>, t: &mut Targets, extra: &mut dyn FnMut(Page, &mut Ui), head: &mut dyn FnMut(&mut Ui, &str)) {
        if std::mem::take(&mut self.harvest_req) {
            self.harvested = Some(self.harvest(ui, sess.as_deref_mut(), t, extra));
        }
        let Some(page) = self.page else { return };
        let ctx = ui.ctx().clone();
        glass_ui::set_filter(&ctx, &self.search);
        glass_ui::set_reset_all(&ctx, false);
        let (sub, _) = self.sub(page, sess.as_deref(), t);
        ui.horizontal(|ui| {
            head(ui, &sub);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_max_width(ui.available_width().min(150.0));
                glass_ui::search(ui, &mut self.search, "find a property");
            });
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt(("page_body", page.name())).auto_shrink([false, false]).show(ui, |ui| {
            // a long caption must not widen the rows after it (motorview's dock grows instead; this pane keeps its width)
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            self.body(ui, page, sess, t, extra);
        });
        if std::mem::take(&mut self.consts.saved) {
            self.cam_saved = CamTune::live();
        }
    }

    /// Whether the property search holds text (motorworld draws every World tab then, #793).
    pub fn searching(&self) -> bool {
        !self.search.trim().is_empty()
    }

    /// A page's sections (the dock card's scrolled part).
    fn body(&mut self, ui: &mut Ui, page: Page, sess: Option<&mut Session>, t: &mut Targets, extra: &mut dyn FnMut(Page, &mut Ui)) {
        match page {
            Page::Sim => sim(ui, sess, t.time_scale),
            Page::Car => match sess {
                Some(s) => {
                    self.paint(ui, s.focus, t.paint);
                    model_file(ui, t.model);
                    self.car(ui, s);
                }
                None => {
                    ui.weak("no race loaded");
                }
            },
            Page::Camera => match sess {
                Some(s) => camera(ui, s),
                None => {
                    ui.weak("no race loaded");
                }
            },
            Page::Fog => fog(ui, t.view, t.track_fog, &mut self.fog_saved),
            Page::Weather => weather(ui, t.view, t.track_weather, &mut self.weather_saved, &mut self.weather_set),
            Page::Sky => sky(ui, t.view, t.track_sky, t.track_atmos, (t.track_sun, t.track_darkness), &mut self.sky_saved, &mut self.atmos_saved),
            Page::Lamps => lamps(ui, t.view),
            Page::CarLights => car_lights(ui, &mut t.view.remaster.car_lights),
            Page::LocalLight => local_light(ui, t.view, t.local_status, t.probe_gizmos.as_deref_mut()),
            Page::World | Page::Ghost | Page::Cine => extra(page, ui),
            Page::Constants => self.consts.ui(ui),
        }
    }

    /// Ask the next `pane` for a harvest of every page (motorview's command search, #436); `take_harvest` reads it.
    pub fn request_harvest(&mut self) {
        self.harvest_req = true;
    }

    pub fn take_harvest(&mut self) -> Option<Vec<(Page, glass_ui::Harvested)>> {
        self.harvested.take()
    }

    /// Every page but Constants (the command search lists `CATALOG` itself) drawn once, unseen and off the screen,
    /// recording its sections and rows (`glass_ui::harvest_begin`). Rows are recorded, not drawn, so no value can
    /// change; a page shows what it would show now (no race loaded: no Car rows).
    fn harvest(&mut self, ui: &mut Ui, mut sess: Option<&mut Session>, t: &mut Targets, extra: &mut dyn FnMut(Page, &mut Ui)) -> Vec<(Page, glass_ui::Harvested)> {
        let off = egui::Rect::from_min_size(egui::pos2(-20000.0, 0.0), egui::vec2(DOCK_W, 100_000.0));
        let mut out = Vec::new();
        for page in self.pages().iter().copied().filter(|p| *p != Page::Constants) {
            let mut ghost = ui.new_child(egui::UiBuilder::new().id_salt(("harvest", page.name())).max_rect(off).invisible());
            glass_ui::harvest_begin();
            self.body(&mut ghost, page, sess.as_deref_mut(), t, extra);
            out.extend(glass_ui::harvest_take().into_iter().map(|h| (page, h)));
        }
        out
    }

    /// The followed car's paint, CarColour1..3 (`paint`: as drawn, its own). An edit goes to
    /// `paint_req` and shows from there until the caller has reloaded the scene.
    fn paint(&mut self, ui: &mut Ui, focus: usize, paint: Option<(Paint, Paint)>) {
        let Some((drawn, own)) = paint else { return };
        let mut c = self.paint_req.filter(|p| p.0 == focus).map_or(drawn, |p| p.1);
        let mut ch = false;
        let reset = section(ui, ic::PALETTE, "Paint", true, |ui| {
            for (k, rgb) in c.iter_mut().enumerate() {
                let modified = *rgb != own[k];
                glass_ui::prow(ui, &format!("Colour {}", k + 1), modified, None, |ui| ch |= glass_ui::swatch_field(ui, rgb));
            }
        });
        if reset {
            (c, ch) = (own, true);
        }
        if ch {
            self.paint_req = Some((focus, c));
        }
    }

    fn car(&self, ui: &mut Ui, s: &mut Session) {
        let focus = s.focus;
        let mut ch = false;
        let tl = s.race.racers[focus].telemetry;
        let g0 = self.gravity;
        let g = &mut s.race.world.gravity;
        let reset_gravity = section(ui, ic::WIND, "World", true, |ui| {
            ch |= num(ui, "Gravity (track)", "m/s²", g, 0.05, Some(g0));
            if glass_ui::filter(ui.ctx()).is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    ui.add_space(22.0);
                    glass_ui::chip(ui, &format!("{:.0}", tl.kmh.round() + 0.0), "km/h");
                    glass_ui::chip(ui, &tl.gear.to_string(), "gear");
                    glass_ui::chip(ui, &format!("{:.0}", tl.rpm), "rpm");
                    glass_ui::chip(ui, &tl.contacts.to_string(), "wheels down");
                    if tl.wheelspin || tl.sliding {
                        glass_ui::chip(ui, if tl.wheelspin { "wheelspin" } else { "sliding" }, "");
                    }
                });
            }
        });
        if reset_gravity {
            s.race.world.gravity = self.gravity;
        }
        let r = &mut s.race.racers[focus];
        let before = r.car.p.clone();
        let orig = self.orig.get(focus).cloned();
        // the dots compare the values without the rubber band's scale (AI cars) with the file's (#434)
        let was = orig.as_ref().map(tc::param_vals);
        let cur = tc::param_vals(&r.tuned());
        let mut rows = tc::param_rows(&mut r.car.p);
        let mut draw = |ui: &mut Ui, sect: Sect| {
            for (i, row) in rows.iter_mut().enumerate().filter(|(_, row)| row.sect == sect) {
                let o = was.as_ref().map(|w| w[i]);
                ch |= table_row(ui, row, o, o.is_some_and(|o| o != cur[i]));
            }
        };
        let reset = section(ui, ic::CAR, "Physics", orig.is_some(), |ui| draw(ui, Sect::Physics));
        section(ui, ic::SLIDERS, "Grip", false, |ui| draw(ui, Sect::Grip));
        section_open(ui, ic::GAUGE, "Gears", false, false, |ui| draw(ui, Sect::Gears));
        drop(rows);
        if let (true, Some(o)) = (reset, orig) {
            r.set_tuned(&o);
            return;
        }
        if ch {
            // keep the edit through the rubber band (AI cars)
            r.rebase(&before);
        }
    }
}

/// The Sim page (#433): the time scale and the race table. A row follows that car (like N); the followed one is lit.
fn sim(ui: &mut Ui, sess: Option<&mut Session>, scale: &mut usize) {
    section(ui, ic::CLOCK, "Time", false, |ui| {
        glass_ui::prow(ui, "Time scale", false, None, |ui| {
            let names: Vec<String> = TIME_SCALES.iter().map(|x| format!("x{x}")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            if let Some(n) = glass_ui::choice_dropdown(ui, 96.0, "Time scale", &refs, *scale) {
                *scale = n;
            }
        })
    });
    let Some(s) = sess else {
        ui.weak("no race loaded");
        return;
    };
    let clock = if s.race.started() { fmt_ms(s.race.clock_ms as u32) } else { format!("countdown {}", s.race.countdown.ceil().max(1.0)) };
    section(ui, ic::CHART, &format!("Race ({} cars, {} laps)", s.race.racers.len(), s.race.laps), false, |ui| {
        glass_ui::prow(ui, "Race clock", false, None, |ui| {
            ui.label(egui::RichText::new(clock).monospace().color(crate::theme::WHITE));
        });
        glass_ui::race_row(ui, true, false, ["P", "Car", "Lap", "Gap", "km/h"]);
        let order = s.race.standings();
        let lead = order.first().copied();
        let mut follow = None;
        for (place, &i) in order.iter().enumerate() {
            let r = &s.race.racers[i];
            let p = &r.progress;
            let gap = match lead.filter(|&l| l != i) {
                None => "—".to_string(),
                Some(l) => match motor_sim::race::live_gap(&s.race.line, &s.race.racers[l].progress, p, s.race.clock_ms as u32) {
                    Some(motor_sim::race::Gap::Time(ms)) => format!("+{:.1}s", ms as f32 / 1000.0),
                    Some(motor_sim::race::Gap::Laps(n)) => format!("+{n} lap{}", if n == 1 { "" } else { "s" }),
                    None => "—".to_string(),
                },
            };
            let lap = format!("{}/{}", p.lap, p.laps);
            let name = crate::scene::car_label(r.car_id, &r.car.p.name);
            let who = if r.human { format!("{name} (you)") } else { name };
            let cells = [format!("P{}", place + 1), who, lap, gap, format!("{:.0}", r.telemetry.kmh.abs())];
            if glass_ui::race_row(ui, false, i == s.focus, [&cells[0], &cells[1], &cells[2], &cells[3], &cells[4]]).on_hover_text(format!("slot {i} · {}: click to follow", r.driver.name)).clicked() {
                follow = Some(i);
            }
        }
        if let Some(i) = follow {
            s.focus = i;
        }
    });
}

fn camera(ui: &mut Ui, s: &mut Session) {
    section(ui, ic::VIDEO, "View", false, |ui| {
        glass_ui::prow(ui, "View", false, None, |ui| {
            ComboBox::from_id_salt("cam_view").selected_text(CAM_MODES.iter().find(|m| m.0 == s.cam).map_or("?", |m| m.1)).show_ui(ui, |ui| {
                for (m, name) in CAM_MODES {
                    ui.selectable_value(&mut s.cam, m, name);
                }
            });
        });
    });
    // the page edits a copy of the live values and stores a change back: the Constants page and tune.cfg see the same numbers
    let before = CamTune::live();
    let mut t = before;
    let d = CamTune::default();
    let was = tc::cam_vals(&d);
    let mut rows = tc::cam_rows(&mut t);
    let mut draw = |ui: &mut Ui, sect: Sect| {
        for (i, row) in rows.iter_mut().enumerate().filter(|(_, row)| row.sect == sect) {
            let modified = was[i] != row.f.get();
            table_row(ui, row, Some(was[i]), modified);
        }
    };
    let mut reset = false;
    reset |= section(ui, ic::MOVE, "Offsets", true, |ui| draw(ui, Sect::Offsets));
    reset |= section(ui, ic::SLIDERS, "Easing and walls", true, |ui| draw(ui, Sect::Easing));
    drop(rows);
    if reset {
        t = d;
    }
    if t != before {
        t.store();
    }
}

fn fog(ui: &mut Ui, v: &mut View, track_fog: Option<(u32, FogTune)>, saved: &mut Option<(u32, FogTune)>) {
    let r = &mut v.remaster;
    ui.horizontal(|ui| {
        ui.label("fog");
        for st in FogStyle::ALL {
            ui.selectable_value(&mut r.fog_style, st, st.name());
        }
    });
    // per track (fog.rs): the track's own values until overridden here; saving writes them for the track
    let own = track_fog.map(|t| t.1).unwrap_or_default();
    let mut over = r.fog_tune.is_some();
    if ui.checkbox(&mut over, "override this track's fog").changed() {
        r.fog_tune = over.then_some(own);
    }
    let mut shown = r.fog_tune.unwrap_or(own);
    let mut ch = false;
    ui.add_enabled_ui(over, |ui| {
        glass_ui::caption(ui, "distance fog (metres; the clip plane is always fully fogged)");
        ch |= glass_ui::slider_row(ui, "start m", &mut shown.start, 0.0..=400.0);
        ch |= glass_ui::slider_row(ui, "full m (reaches opacity)", &mut shown.full, 10.0..=800.0);
        ch |= glass_ui::slider_row(ui, "opacity", &mut shown.opacity, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "curve (1 linear, >1 soft start)", &mut shown.curve, 0.5..=3.0);
        glass_ui::caption(ui, "height haze");
        ch |= glass_ui::slider_row(ui, "density (optical depth per 100 m at ground)", &mut shown.density, 0.0..=3.0);
        ch |= glass_ui::slider_row(ui, "height scale m", &mut shown.height, 5.0..=300.0);
        glass_ui::caption(ui, "colour");
        ui.horizontal(|ui| {
            let was = shown.colour;
            ui.selectable_value(&mut shown.colour, FogColour::Sky, "sky horizon");
            ui.selectable_value(&mut shown.colour, FogColour::Track, "track CueColour");
            let mut rgb = matches!(shown.colour, FogColour::Rgb(_));
            if ui.selectable_label(rgb, "custom").clicked() && !rgb {
                shown.colour = FogColour::Rgb([0.5; 3]);
                rgb = true;
            }
            if let (true, FogColour::Rgb(c)) = (rgb, &mut shown.colour) {
                ch |= ui.color_edit_button_rgb(c).changed();
            }
            ch |= shown.colour != was;
        });
        ch |= glass_ui::slider_row(ui, "brightness", &mut shown.brightness, 0.0..=3.0);
        ui.horizontal(|ui| {
            ui.label("tint");
            ch |= ui.color_edit_button_rgb(&mut shown.tint).changed();
            if ui.small_button("white").clicked() {
                shown.tint = [1.0; 3];
                ch = true;
            }
        });
        glass_ui::caption(ui, "sun and sky");
        ch |= glass_ui::slider_row(ui, "sun glow", &mut shown.glow, 0.0..=2.0);
        ch |= glass_ui::slider_row(ui, "glow anisotropy (HG g)", &mut shown.anisotropy, 0.0..=0.95);
        ch |= glass_ui::slider_row(ui, "sky haze (how far up the sky)", &mut shown.sky_haze, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "lamp scatter (volumetric)", &mut shown.lamps, 0.0..=40.0);
        ch |= glass_ui::slider_row(ui, "sun shafts (haze darkening in shadow, volumetric)", &mut shown.shafts, 0.0..=1.0);
        glass_ui::caption(ui, "tunnels");
        ch |= glass_ui::slider_row(ui, "tunnel dust (sun beams under cover, Remaster; 0 = none)", &mut shown.dust, 0.0..=0.3);
        // #856: the beams' colour over the sun's
        ui.horizontal(|ui| {
            ui.label("beam tint");
            ch |= ui.color_edit_button_rgb(&mut shown.beam_tint).on_hover_text("the sun beams' colour over the sun's own (and the sun tint of the Dynamic sky): its hue only, the brightness is kept; white = the sun's colour").changed();
            if ui.small_button("white").clicked() {
                shown.beam_tint = [1.0; 3];
                ch = true;
            }
        });
    });
    if ch {
        r.fog_tune = Some(shown);
    }
    ui.horizontal(|ui| {
        if ui.button("reset to track").clicked() {
            r.fog_tune = None;
        }
        if let Some((n, _)) = track_fog {
            if ui.add_enabled(over, egui::Button::new(format!("save for track {n}"))).clicked() {
                *saved = Some((n, shown));
            }
        }
    });
}

/// REMASTER rain (#201): the wet race's look (`weather.rs`), the track's own until overridden here; saving writes it for
/// the track. The Rain switch wets or dries the running race (`set`, grip and picture; `--weather rain` starts it wet);
/// a dry race has no look to tune.
fn weather(ui: &mut Ui, v: &mut View, track: Option<(u32, motor_sim::Weather, Option<crate::weather::WeatherLook>)>, saved: &mut Option<(u32, crate::weather::WeatherLook)>, set: &mut Option<motor_sim::Weather>) {
    use motor_sim::Weather;
    let r = &mut v.remaster;
    let Some((n, now, own)) = track else {
        return;
    };
    // the race's weather: switches the running race without a restart (--weather starts it so)
    let sel = [Weather::Dry, Weather::LightRain, Weather::Rain].iter().position(|&w| w == now).unwrap_or(0);
    let opts = [glass_ui::SegOpt { icon: "", text: "Dry" }, glass_ui::SegOpt { icon: "", text: "Light" }, glass_ui::SegOpt { icon: "", text: "Heavy" }];
    if let Some(i) = glass_ui::seg(ui, &opts, sel, None).filter(|&i| i != sel) {
        *set = Some([Weather::Dry, Weather::LightRain, Weather::Rain][i]);
        r.weather_tune = None;
    }
    // first: the beads are tuned most (they show in any weather the race is in, wet paint only in the rain)
    car_beads(ui);
    let Some(own) = own else {
        glass_ui::caption(ui, "this race is dry: switch the rain on to tune it");
        return;
    };
    let light = now == Weather::LightRain;
    if light {
        glass_ui::caption(ui, "light rain: the track's rain thinned out by the Constants > Graphics/Rain LIGHT_* values; save is for heavy rain");
    }
    let mut over = r.weather_tune.is_some();
    if ui.checkbox(&mut over, "override this track's rain").changed() {
        r.weather_tune = over.then_some(own);
    }
    let mut shown = r.weather_tune.unwrap_or(own);
    let mut ch = false;
    ui.add_enabled_ui(over, |ui| {
        glass_ui::caption(ui, "the roll (Random weather; RedRock never rains)");
        ch |= glass_ui::slider_row(ui, "chance", &mut shown.chance, 0.0..=1.0);
        glass_ui::caption(ui, "light (HDRI and Classic skies: the sun's share; every sky: the ambient's grey)");
        ch |= glass_ui::slider_row(ui, "overcast", &mut shown.overcast, 0.0..=1.0);
        glass_ui::caption(ui, "Dynamic sky clouds");
        ch |= glass_ui::slider_row(ui, "cloud cover", &mut shown.cloud_cover, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "cloud darkness", &mut shown.cloud_darkness, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "cloud density x", &mut shown.cloud_density, 0.0..=2.0);
        ch |= glass_ui::slider_row(ui, "cloud base x", &mut shown.cloud_base, 0.1..=1.5);
        ch |= glass_ui::slider_row(ui, "wind x", &mut shown.wind, 0.0..=4.0);
        glass_ui::caption(ui, "haze (on top of the track's fog)");
        ch |= glass_ui::slider_row(ui, "density x", &mut shown.fog_density, 0.0..=4.0);
        ch |= glass_ui::slider_row(ui, "brightness x", &mut shown.fog_brightness, 0.0..=2.0);
        ch |= glass_ui::slider_row(ui, "grey", &mut shown.fog_grey, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "sky haze +", &mut shown.sky_haze, 0.0..=1.0);
        glass_ui::caption(ui, "wet air (#774: the rain's own grey wash over the distance, 0 = none, and the low mist over the road; the mist's density and height are F11 Constants > Graphics/Rain RAIN_MIST_*)");
        ch |= glass_ui::slider_row(ui, "visibility m", &mut shown.visibility, 0.0..=3000.0);
        ch |= glass_ui::slider_row(ui, "mist", &mut shown.mist, 0.0..=1.0);
        glass_ui::caption(ui, "rain and road (the sound, the streaks, the ripples and the wet road; the streak count, fall and drift are F11 Constants > Graphics/Rain)");
        ch |= glass_ui::slider_row(ui, "intensity", &mut shown.intensity, 0.0..=1.0);
        ch |= glass_ui::slider_row(ui, "wet", &mut shown.wet, 0.0..=1.0);
        glass_ui::caption(ui, "lightning (heavy rain; the flash, bolt and thunder are F11 Constants > Graphics/Rain, Audio/Weather)");
        ch |= glass_ui::slider_row(ui, "lightning rate x", &mut shown.lightning, 0.0..=4.0);
        glass_ui::caption(ui, "wheel spray drops and water sheet (#735; the mist is F11 Constants > Graphics/Rain SPRAY_ALPHA)");
        ch |= glass_ui::slider_row(ui, "drop opacity x", &mut shown.spray_alpha, 0.0..=4.0);
        ch |= glass_ui::slider_row(ui, "drop brightness x", &mut shown.spray_bright, 0.0..=4.0);
        glass_ui::caption(ui, "car lights (#778: headlights and tail lights in this rain on a day track, 1 = as lit at night; light rain: F11 Constants > Graphics/Rain LIGHT_CAR_LIGHTS)");
        ch |= glass_ui::slider_row(ui, "car lights", &mut shown.car_lights, 0.0..=1.0);
    });
    if ch {
        r.weather_tune = Some(shown);
    }
    ui.horizontal(|ui| {
        if ui.button("reset to track").clicked() {
            r.weather_tune = None;
        }
        if ui.add_enabled(over && !light, egui::Button::new(format!("save for track {n}"))).on_disabled_hover_text("the track's file holds the heavy rain; switch to Heavy to save").clicked() {
            *saved = Some((n, shown));
        }
    });
}

/// REMASTER rain (#201 phase 5b): the water beads on the wet cars, live (the Constants page, Graphics/Rain, holds the same
/// `CAR_BEAD_*` values; "Save tune.cfg" there keeps them). The section's reset puts the source defaults back.
fn car_beads(ui: &mut Ui) {
    use crate::grime::{CAR_BEAD_AMOUNT, CAR_BEAD_LIFE, CAR_BEAD_SIZE};
    let row = |ui: &mut Ui, label: &str, tip: &str, t: &motor_tune::Tun<f32>, range: std::ops::RangeInclusive<f32>, unit: Option<&str>| {
        let mut v = t.get();
        glass_ui::prow(ui, label, v != t.default_value(), unit, |ui| {
            ui.spacing_mut().slider_width = 96.0;
            // motorworld (#793): the flat drag-number field; a double-click puts the default back
            let r = if glass_ui::flat(ui.ctx()) { crate::flat_ui::drag_number(ui, &mut v, range, Some(t.default_value())) } else { crate::gui::wheel_slider(ui, &mut v, range, |s| s) };
            if r.on_hover_text(tip).changed() {
                t.set(v);
            }
        });
    };
    let reset = section(ui, ic::WAVES, "Car water beads", true, |ui| {
        glass_ui::caption(ui, "the beads on a wet car's paint (also F11 Constants > Graphics/Rain, CAR_BEAD_*; Save tune.cfg keeps them)");
        row(ui, "Size", "the medium bead's cell, small ones 0.6 of it, big ones 1.6: smaller = finer water (CAR_BEAD_SIZE)", &CAR_BEAD_SIZE, 0.005..=0.08, Some("m"));
        row(ui, "Amount", "the share of the cells holding a bead on fully wet paint (CAR_BEAD_AMOUNT)", &CAR_BEAD_AMOUNT, 0.0..=1.0, None);
        row(ui, "Life", "how long a bead sits on a standing car's roof before a new one takes its place; faces the rain hits harder turn over faster (CAR_BEAD_LIFE)", &CAR_BEAD_LIFE, 2.0..=300.0, Some("s"));
    });
    if reset {
        CAR_BEAD_SIZE.set(CAR_BEAD_SIZE.default_value());
        CAR_BEAD_AMOUNT.set(CAR_BEAD_AMOUNT.default_value());
        CAR_BEAD_LIFE.set(CAR_BEAD_LIFE.default_value());
    }
}

/// The F11 values add to the track's sky.cfg line (`sky::Dome`); saving writes the sum as the new line
/// and the caller then resets the F11 values, so the picture stays the same.
fn sky(ui: &mut Ui, v: &mut View, track_sky: Option<(u32, crate::sky::Dome)>, track_atmos: Option<(u32, Recipe)>, (track_sun, track_darkness): (Option<[f32; 3]>, Option<f32>), saved: &mut Option<(u32, f32, f32, bool)>, atmos_saved: &mut Option<(u32, Recipe)>) {
    let r = &mut v.remaster;
    ui.horizontal(|ui| {
        ui.label("sky");
        for src in SkySource::ALL {
            ui.selectable_value(&mut r.sky, src, src.name());
        }
    });
    glass_ui::caption(ui, "HDRI needs remaster/sky/trackNN.exr; Dynamic is the simulated atmosphere (remaster/sky/trackNN.sky)");
    let t = &mut r.sky_tune;
    let reset = section(ui, ic::SUN, "Sky tuning", true, |ui| {
        glass_ui::slider_row(ui, "HDRI exposure (stops)", &mut t.exposure, -6.0..=4.0);
        glass_ui::slider_row(ui, "HDRI turn °", &mut t.yaw, -180.0..=180.0);
        ui.checkbox(&mut t.sun, "sun of cars and shadows follows the HDRI's sun");
        ui.checkbox(&mut t.ambient, "ambient light of cars and props from the sky (SH; HDRI and Dynamic)");
        glass_ui::slider_row(ui, "ambient tint", &mut t.ambient_tint, 0.0..=1.0);
    });
    if reset {
        *t = Default::default();
    }
    ui.horizontal(|ui| {
        let n = track_sky.map(|s| s.0);
        let label = n.map_or("save for track".to_string(), |n| format!("save for track {n}"));
        if ui.add_enabled(n.is_some(), egui::Button::new(label)).on_hover_text("write the sum of these values and the track's sky.cfg line to remaster/sky/sky.cfg").clicked() {
            if let Some((n, d)) = track_sky {
                *saved = Some((n, t.yaw + d.yaw, t.exposure - SkyTune::default().exposure + d.exposure, t.sun && d.follow_sun));
            }
        }
        if track_sky.is_none() {
            ui.weak("this track has no HDRI");
        }
    });
    atmos(ui, r, track_atmos, track_sun, track_darkness, atmos_saved);
}

/// REMASTER Dynamic sky (#439): the track's recipe (sky_dyn.rs) until overridden here; saving writes it for the track.
fn atmos(ui: &mut Ui, r: &mut crate::render::RemasterView, track_atmos: Option<(u32, Recipe)>, track_sun: Option<[f32; 3]>, track_darkness: Option<f32>, saved: &mut Option<(u32, Recipe)>) {
    section(ui, ic::CLOUD, "Dynamic sky", false, |ui| {
        let own = track_atmos.map(|t| t.1).unwrap_or_default();
        let mut over = r.sky_recipe.is_some();
        if ui.checkbox(&mut over, "override this track's recipe").changed() {
            r.sky_recipe = over.then_some(own);
        }
        let mut shown = r.sky_recipe.unwrap_or(own);
        let mut ch = false;
        let rgb = |ui: &mut Ui, label: &str, c: &mut [f32; 3], range: std::ops::RangeInclusive<f32>| {
            let mut ch = false;
            for (k, name) in ["R", "G", "B"].iter().enumerate() {
                ch |= glass_ui::slider_row(ui, &format!("{label} {name}"), &mut c[k], range.clone());
            }
            ch
        };
        // #444 phase 7: the time of day (the sun on the track's day arc, `sky_dyn::DayArc`; over the recipe's sun)
        let place = crate::sky_dyn::place(track_atmos.map_or(0, |t| t.0));
        let arc = crate::sky_dyn::DayArc::of(crate::render::day_anchor(shown.sun_place, track_sun.unwrap_or([0.0, 1.0, 0.0]), track_darkness.unwrap_or(0.0)), place);
        let own_hour = arc.own_hour;
        let mut timed = r.time_of_day.is_some();
        if ui.checkbox(&mut timed, "time of day").on_hover_text("the sun on the track's day arc, its path at the latitude and longitude of the place the loading screen names, turned to pass through the race's sun without a time (the recipe's placed sun, else the track's own) at its own hour, where the race looks as without a time; the scenery's light follows the sun from there. On the night tracks the own hour is an evening twilight: the hours before it are daylight (the sky turns to a day sky, lamps and headlights go out), the hours after it full night").changed() {
            r.time_of_day = timed.then(|| crate::render::TimeOfDay::at(own_hour));
        }
        // `--time own` and the presets (#444 phase 8) become the hour they stand for, so the slider moves them
        let mut t = r.time_of_day.unwrap_or(crate::render::TimeOfDay::at(own_hour)).resolved(&arc);
        let mut tch = false;
        ui.add_enabled_ui(timed, |ui| {
            // #444 phase 7 stage B: while the day runs the slider shows and sets the hour now
            let mut now = t.hour_on(&arc);
            if glass_ui::slider_row(ui, "hour", &mut now, 0.0..=24.0) {
                t.set_now(now);
                tch = true;
            }
            let mut minutes = t.day_minutes;
            if glass_ui::slider_row(ui, "day minutes (0 = still)", &mut minutes, 0.0..=60.0) {
                t.set_day_minutes(minutes, &arc);
                tch = true;
            }
            let clock = |h: f32| {
                let m = (h * 60.0).round() as u32;
                format!("{:02}:{:02}", m / 60 % 24, m % 60)
            };
            glass_ui::caption(ui, &format!("the race's own sun stands at {}", clock(own_hour)));
            let lowered = if arc.latitude < place.latitude { format!(", lowered from {:.1}° for that sun", place.latitude) } else { String::new() };
            glass_ui::caption(ui, &format!("solar noon {} at {:.1}° N{lowered}", clock(arc.noon), arc.latitude));
        });
        if timed && tch {
            r.time_of_day = Some(t);
        }
        ui.add_enabled_ui(over, |ui| {
            glass_ui::caption(ui, "air (Rayleigh; per Mm, km)");
            ch |= rgb(ui, "scattering", &mut shown.rayleigh, 0.0..=80.0);
            ch |= glass_ui::slider_row(ui, "height km", &mut shown.rayleigh_height, 1.0..=20.0);
            glass_ui::caption(ui, "haze (Mie; per Mm, km)");
            ch |= glass_ui::slider_row(ui, "scattering", &mut shown.mie, 0.0..=100.0);
            ch |= rgb(ui, "absorption", &mut shown.mie_absorb, 0.0..=40.0);
            ch |= glass_ui::slider_row(ui, "height km", &mut shown.mie_height, 0.2..=10.0);
            ch |= glass_ui::slider_row(ui, "sun glow (HG g)", &mut shown.mie_g, 0.0..=0.95);
            glass_ui::caption(ui, "sun, ground and grade");
            ch |= glass_ui::slider_row(ui, "ozone ×", &mut shown.ozone, 0.0..=4.0);
            ch |= glass_ui::slider_row(ui, "sun", &mut shown.sun, 0.0..=80.0);
            ch |= glass_ui::slider_row(ui, "sun disc ° (0 = none)", &mut shown.sun_size, 0.0..=5.0);
            // #635: where the sun is (cars, props, clouds and shadows follow; the pre-lit world its brightness and colour, #444 phase 7)
            let own_place = crate::sky_dyn::sun_place(track_sun.unwrap_or([0.0, 1.0, 0.0]));
            let mut placed = shown.sun_place.is_some();
            if ui.checkbox(&mut placed, "place the sun by hand").on_hover_text("off: the track's own sun. The pre-lit world takes the placed sun's brightness and colour, its light keeps the baked direction (the world's sun shadows follow); below the horizon the track turns to night (#444)").changed() {
                shown.sun_place = placed.then_some(own_place);
                ch = true;
            }
            let mut p = shown.sun_place.unwrap_or(own_place);
            ui.add_enabled_ui(placed, |ui| {
                ch |= glass_ui::slider_row(ui, "sun azimuth °", &mut p[0], 0.0..=360.0);
                ch |= glass_ui::slider_row(ui, "sun elevation °", &mut p[1], -30.0..=90.0);
            });
            if placed {
                shown.sun_place = Some(p);
            }
            ch |= glass_ui::slider_row(ui, "exposure (stops)", &mut shown.exposure, -6.0..=4.0);
            ui.horizontal(|ui| {
                ui.label("ground albedo");
                ch |= ui.color_edit_button_rgb(&mut shown.albedo).changed();
                ui.label("tint");
                ch |= ui.color_edit_button_rgb(&mut shown.tint).changed();
                if ui.small_button("white").clicked() {
                    shown.tint = [1.0; 3];
                    ch = true;
                }
            });
            // #856: the colour of the sunlight (hue only, brightness kept)
            ui.horizontal(|ui| {
                ui.label("sun tint");
                ch |= ui.color_edit_button_rgb(&mut shown.sun_tint).on_hover_text("the colour of the sunlight on cars, props, water, the beams and the world's sunlit surfaces: its hue only, the brightness is kept; white = the track's own").changed();
                if ui.small_button("white").clicked() {
                    shown.sun_tint = [1.0; 3];
                    ch = true;
                }
            });
            // #856: the sunlit world in the sun's hue instead of the 1998 bake's (shader `sun_hue_k`)
            ch |= glass_ui::slider_row(ui, "sun colour on the world (0 = the bake's hue)", &mut shown.sun_hue, 0.0..=1.0);
            // #439 phase 2 (cumulus.rs): the march's own values are on the Constants page (Graphics/Sky)
            glass_ui::caption(ui, "clouds and wind");
            ch |= glass_ui::slider_row(ui, "cloud cover", &mut shown.cloud_cover, 0.0..=1.0);
            ch |= glass_ui::slider_row(ui, "cloud base m", &mut shown.cloud_base, 500.0..=5000.0);
            ch |= glass_ui::slider_row(ui, "cloud thickness m", &mut shown.cloud_thickness, 300.0..=5000.0);
            ch |= glass_ui::slider_row(ui, "cloud density ×", &mut shown.cloud_density, 0.1..=4.0);
            ch |= glass_ui::slider_row(ui, "wind to °", &mut shown.wind_heading, 0.0..=360.0);
            ch |= glass_ui::slider_row(ui, "wind m/s", &mut shown.wind_speed, 0.0..=60.0);
            // #439 phase 3: the thin high layer (its look and the shadow strengths are on the Constants page too)
            ch |= glass_ui::slider_row(ui, "cirrus cover", &mut shown.cirrus_cover, 0.0..=1.0);
            ch |= glass_ui::slider_row(ui, "cirrus height m", &mut shown.cirrus_height, 5000.0..=12000.0);
            // #836: sunbeams through the cloud gaps (their march's own values are on the Constants page)
            ch |= glass_ui::slider_row(ui, "god rays", &mut shown.god_rays, 0.0..=8.0);
            // #439 phase 4: the street lights' glow on the cloud bases (dark tracks)
            ch |= rgb(ui, "city glow on clouds", &mut shown.city_glow, 0.0..=2.0);
            // #630: the moon (shader `moon_disc`; its look's constants are on the Constants page)
            glass_ui::caption(ui, "moon (0 = none)");
            ch |= glass_ui::slider_row(ui, "moon size °", &mut shown.moon_size, 0.0..=12.0);
            ch |= glass_ui::slider_row(ui, "moon azimuth °", &mut shown.moon_azimuth, 0.0..=360.0);
            ch |= glass_ui::slider_row(ui, "moon elevation °", &mut shown.moon_elevation, -10.0..=89.0);
            ch |= glass_ui::slider_row(ui, "moon phase (lit part)", &mut shown.moon_phase, 0.0..=1.0);
            ch |= glass_ui::slider_row(ui, "moon bright limb °", &mut shown.moon_limb, 0.0..=360.0);
            ch |= glass_ui::slider_row(ui, "moon brightness", &mut shown.moon_gain, 0.0..=24.0);
            ch |= glass_ui::slider_row(ui, "moon relief (0 = smooth)", &mut shown.moon_relief, 0.0..=6.0);
            // #630 phase 3: the stars (shader `star_field`; extinction, point size, the sky's fade and colour are on the
            // Constants page)
            glass_ui::caption(ui, "stars (0 = none)");
            ch |= glass_ui::slider_row(ui, "star brightness", &mut shown.star_gain, 0.0..=40.0);
            ch |= glass_ui::slider_row(ui, "faintest star (mag)", &mut shown.star_limit, 0.0..=7.0);
            ch |= glass_ui::slider_row(ui, "star twinkle", &mut shown.star_twinkle, 0.0..=1.0);
            ch |= glass_ui::slider_row(ui, "star twinkle speed Hz", &mut shown.star_twinkle_speed, 0.0..=10.0);
            ch |= glass_ui::slider_row(ui, "moon dims stars (mag)", &mut shown.star_moon_dim, 0.0..=6.0);
            ch |= glass_ui::slider_row(ui, "moon dims stars within °", &mut shown.star_moon_reach, 1.0..=90.0);
            ch |= glass_ui::slider_row(ui, "star sky: north at °", &mut shown.star_north, 0.0..=360.0);
            ch |= glass_ui::slider_row(ui, "star sky: turn (sidereal) °", &mut shown.star_turn, 0.0..=360.0);
            ch |= glass_ui::slider_row(ui, "star sky: latitude °", &mut shown.star_latitude, -90.0..=90.0);
        });
        if ch {
            r.sky_recipe = Some(shown);
        }
        ui.horizontal(|ui| {
            if ui.button("reset to track").clicked() {
                r.sky_recipe = None;
            }
            if let Some((n, _)) = track_atmos {
                if ui.add_enabled(over, egui::Button::new(format!("save for track {n}"))).on_hover_text("write these values to remaster/sky/trackNN.sky").clicked() {
                    *saved = Some((n, shown));
                }
            }
        });
    });
}

/// The light shadows' tuning (modes and quality: ribbon Remaster > Shadows).
fn lamps(ui: &mut Ui, v: &mut View) {
    let r = &mut v.remaster;
    let l = &mut r.lamp_lights;
    let reset = section(ui, ic::BULB, "Light shadows", true, |ui| {
        glass_ui::slider_row(ui, "gain", &mut l.gain, 0.0..=6.0);
        glass_ui::slider_row(ui, "range ×", &mut l.range, 0.3..=3.0);
        glass_ui::slider_row(ui, "cone inner °", &mut l.inner, 0.0..=80.0);
        glass_ui::slider_row(ui, "cone outer °", &mut l.outer, 10.0..=89.0);
        glass_ui::slider_row(ui, "shadow on world", &mut l.shadow, 0.0..=3.0);
        glass_ui::slider_row(ui, "shadow bias m", &mut l.bias, 0.0..=0.5);
        glass_ui::slider_row(ui, "shadow distance m", &mut l.distance, 20.0..=500.0);
        glass_ui::slider_row(ui, "shadow reach ×", &mut l.reach, 1.0..=8.0);
        glass_ui::slider_row(ui, "shadow cone °", &mut l.shadow_cone, 30.0..=84.0);
        glass_ui::slider_row(ui, "headlight shadow reach m", &mut l.head_reach, 20.0..=140.0);
        glass_ui::slider_row(ui, "headlight map half width °", &mut l.head_fov_x, 20.0..=80.0);
        glass_ui::slider_row(ui, "headlight map half height °", &mut l.head_fov_y, 10.0..=60.0);
    });
    if reset {
        *l = Default::default();
    }
}

/// REMASTER local light (#83): the option, the probes' strength and the probe gizmos.
fn local_light(ui: &mut Ui, v: &mut View, status: &str, gizmos: Option<&mut bool>) {
    ui.checkbox(&mut v.remaster.local_light, "local light (Detail row; Remaster only)");
    ui.weak(format!("probe volume: {status}"));
    let t = &mut v.remaster.local_tune;
    let reset = section(ui, ic::SHADOW, "Strength", true, |ui| {
        glass_ui::slider_row(ui, "sky occlusion", &mut t.occlusion, 0.0..=1.0);
        glass_ui::slider_row(ui, "bounce gain", &mut t.bounce, 0.0..=4.0);
    });
    if reset {
        *t = LocalLightTune::default();
    }
    if let Some(g) = gizmos {
        ui.checkbox(g, "probe gizmos (an upward face's ambient per probe; magenta = inside geometry)");
    }
}

/// REMASTER (#478): the followed car's model file, as the loader read it (`scene::ModelCheck`): what to fix
/// before it is the car (a missing wheel, a name no rule knows, a track width off the sim's).
fn model_file(ui: &mut Ui, m: Option<&crate::scene::ModelCheck>) {
    use crate::procgen::carmodel;
    section(ui, ic::BOX, "Model file", false, |ui| {
        let Some(m) = m else {
            ui.weak("no model file (remaster/cars/carNN.glb)");
            return;
        };
        let text = |ui: &mut Ui, s: String| {
            ui.label(egui::RichText::new(s).monospace().color(crate::theme::WHITE));
        };
        let name = m.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        glass_ui::prow(ui, "File", false, None, |ui| text(ui, name));
        glass_ui::prow(ui, "Car model", false, None, |ui| text(ui, carmodel::source().name().to_string()));
        if let Some(e) = &m.error {
            ui.label(egui::RichText::new(format!("does not load, the recipe takes over: {e}")).color(crate::theme::ORANGE_TEXT));
            return;
        }
        glass_ui::prow(ui, "Triangles", false, None, |ui| text(ui, format!("{} body + {} wheels", m.body_tris, m.wheel_tris)));
        glass_ui::prow(ui, "Scale", false, Some("m / unit"), |ui| text(ui, format!("{:.5}", m.scale)));
        glass_ui::prow(ui, "Fit", false, None, |ui| match m.hub_err_mm {
            Some(e) => text(ui, format!("hubs, error {e:.1} mm")),
            None => text(ui, "original body's box".into()),
        });
        let have: Vec<&str> = m.wheels_from_file.iter().zip(carmodel::WHEEL_NODES).filter(|(h, _)| **h).map(|(_, n)| &n["wheel_".len()..]).collect();
        glass_ui::prow(ui, "Wheels in file", false, None, |ui| text(ui, if have.is_empty() { "none (generated)".into() } else { have.join(" ") }));
        glass_ui::prow(ui, "Lamps", false, None, |ui| text(ui, m.lamps.to_string()));
        // wrapped text, indented as the rows' labels are
        let warn = |ui: &mut Ui, s: String| {
            Frame::NONE.inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| ui.label(egui::RichText::new(s).color(crate::theme::ORANGE_TEXT)));
        };
        if !m.plain_materials.is_empty() {
            warn(ui, format!("plain materials: {}", m.plain_materials.join(", ")));
        }
        for w in &m.warnings {
            warn(ui, w.clone());
        }
    });
}

fn car_lights(ui: &mut Ui, c: &mut CarLightTune) {
    glass_ui::slider_row(ui, "brake preview", &mut c.brake_preview, 0.0..=1.0);
    for (name, l) in [("head lights", &mut c.head), ("tail lights", &mut c.tail)] {
        section(ui, ic::BULB, name, false, |ui| lamp(ui, l));
    }
    if ui.button("reset car lights").clicked() {
        *c = CarLightTune { brake_preview: c.brake_preview, ..Default::default() };
    }
}

fn lamp(ui: &mut Ui, l: &mut LampTune) {
    let rows: [(&str, &mut f32, f32); 21] = [
        ("halo", &mut l.halo, 0.01),
        ("halo night", &mut l.night, 0.01),
        ("glare", &mut l.glare, 0.05),
        ("glare size", &mut l.glare_size, 0.01),
        ("glare day", &mut l.glare_day, 0.05),
        ("size", &mut l.size, 0.01),
        ("burst size", &mut l.burst_size, 0.01),
        ("burst gain", &mut l.burst_gain, 0.01),
        ("scale", &mut l.scale, 0.01),
        ("spot", &mut l.spot, 0.02),
        ("flare", &mut l.flare, 0.01),
        ("flare day", &mut l.flare_day, 0.01),
        ("flare night", &mut l.flare_night, 0.01),
        ("brake: halo x", &mut l.brake_halo, 0.02),
        ("brake: size", &mut l.brake_size, 0.01),
        ("brake: burst size", &mut l.brake_burst_size, 0.01),
        ("brake: burst gain", &mut l.brake_burst_gain, 0.01),
        ("brake: spot +", &mut l.brake_spot, 0.02),
        ("brake: flare +", &mut l.brake_flare, 0.01),
        ("strip gain", &mut l.strip, 0.01),
        ("strip width", &mut l.strip_width, 0.01),
    ];
    for (name, v, speed) in rows {
        num_in(ui, &glass_ui::cap_first(name), "", v, speed, 0.0..=50.0, None);
    }
}

/// A property row with a number field (`unit` shown after it); `orig` = the value in the file: the row gets the
/// modified dot when it differs. True when it changed.
fn num(ui: &mut Ui, name: &str, unit: &str, v: &mut f32, speed: f32, orig: Option<f32>) -> bool {
    let modified = orig.is_some_and(|o| o != *v);
    let mut ch = false;
    glass_ui::prow(ui, name, modified, Some(unit), |ui| ch = glass_ui::num_field(ui, v, speed, None, modified).changed());
    ch
}

/// `num` with a range: the field's range bar shows where the value sits in it.
fn num_in(ui: &mut Ui, name: &str, unit: &str, v: &mut f32, speed: f32, range: std::ops::RangeInclusive<f32>, orig: Option<f32>) -> bool {
    let modified = orig.is_some_and(|o| o != *v);
    let mut ch = false;
    glass_ui::prow(ui, name, modified, Some(unit), |ui| ch = glass_ui::num_field(ui, v, speed, Some(range), modified).changed());
    ch
}

/// A row of a field table (`tune_changes`): `orig` = its loaded value (a vector's per-axis dots), `modified` = its dot.
/// True when it changed.
fn table_row(ui: &mut Ui, row: &mut Row, orig: Option<Val>, modified: bool) -> bool {
    let Row { label, unit, speed, range, f, .. } = row;
    match f {
        F::Num(v) => {
            let mut ch = false;
            glass_ui::prow(ui, label, modified, Some(unit), |ui| ch = glass_ui::num_field(ui, v, *speed, range.clone(), modified).changed());
            ch
        }
        F::V3(v) => vec3(ui, label, v, *speed, orig.and_then(Val::v3)),
    }
}

/// A property row with a vector (game axes); true when it changed.
fn vec3(ui: &mut Ui, name: &str, v: &mut Vec3, speed: f32, orig: Option<Vec3>) -> bool {
    let modified = orig.is_some_and(|o| o != *v);
    let mut ch = false;
    // 3 fields of 76, 2 gaps of 4 and the unit column
    let wide = ui.painter().layout_no_wrap(name.to_string(), egui::FontId::proportional(14.0), egui::Color32::WHITE).size().x > glass_ui::label_room(ui, 3.0 * 76.0 + 8.0);
    if wide {
        // the label takes its own line, the fields the next
        glass_ui::prow(ui, name, modified, None, |_| {});
        glass_ui::prow_cont(ui, None, |ui| ch = glass_ui::vec3_field(ui, v, speed, orig));
    } else {
        glass_ui::prow(ui, name, modified, None, |ui| ch = glass_ui::vec3_field(ui, v, speed, orig));
    }
    ch
}

/// A collapsible section (`.sect`): glass header with chevron, icon and dashed rule, `reset` adds a reset button at
/// its right end (true when it was clicked, or the page header's reset was). While the property search has text
/// every section is open and its rows are filtered.
pub fn section(ui: &mut Ui, icon: &str, title: &str, reset: bool, body: impl FnOnce(&mut Ui)) -> bool {
    section_open(ui, icon, title, reset, true, body)
}

/// `section` with its first state: `open` false = shut until the user opens it.
pub fn section_open(ui: &mut Ui, icon: &str, title: &str, reset: bool, open: bool, body: impl FnOnce(&mut Ui)) -> bool {
    section_counted(ui, icon, title, None, reset, open, body)
}

/// `section_open` with a count after the name (the outliner's piece count).
#[allow(clippy::too_many_arguments)]
pub fn section_counted(ui: &mut Ui, icon: &str, title: &str, count: Option<&str>, reset: bool, open: bool, body: impl FnOnce(&mut Ui)) -> bool {
    // a harvest (#436): the title and every row, unseen, whether the section is open or not; no state is touched
    if glass_ui::harvesting() {
        glass_ui::harvest_section(title);
        let mut ghost = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).invisible());
        body(&mut ghost);
        glass_ui::harvest_section("");
        return false;
    }
    let ctx = ui.ctx().clone();
    let id = ui.make_persistent_id(("glass section", title));
    let mut open = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || open));
    let filtering = !glass_ui::filter(&ctx).is_empty();
    // the rows the search left in this section last pass: none = the section is not shown (its body still runs,
    // unseen, to count them again)
    let rows_id = id.with("rows");
    let hide = filtering && ctx.data(|d| d.get_temp::<usize>(rows_id)).is_some_and(|n| n == 0);
    glass_ui::section_enter(&ctx, title);
    glass_ui::rows_begin(&ctx);
    let mut clicked = false;
    if hide {
        let mut ghost = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).invisible());
        body(&mut ghost);
    } else {
        ui.add_space(4.0);
        clicked = glass_ui::section_header(ui, icon, title, count, &mut open, reset);
        ctx.data_mut(|d| d.insert_temp(id, open));
        if (open || filtering) && glass_ui::flat(&ctx) {
            // the flat panel's body (`.pnl > .pc`): a little room under its header, rows 3 apart
            egui::Frame::NONE.inner_margin(egui::Margin { left: 2, right: 2, top: 5, bottom: 3 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                body(ui);
            });
        } else if open || filtering {
            body(ui);
        }
    }
    // a section whose own name matches the search stays even without a row of it
    let n = glass_ui::rows_drawn(&ctx) + usize::from(glass_ui::section_matched(&ctx));
    ctx.data_mut(|d| d.insert_temp(rows_id, n));
    clicked |= reset && glass_ui::reset_all(&ctx);
    clicked
}
