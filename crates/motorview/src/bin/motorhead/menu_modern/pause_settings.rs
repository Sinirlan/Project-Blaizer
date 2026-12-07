//! REMASTER pause menu settings tabs (#300 phase 2): the rows card and the info card of concept C
//! (`reference_materials/pause-overhaul/C-paddock.html`, `settingsHTML` / `valueHTML`, styles in
//! `assets/glass.css`). One drawing path for the five settings tabs (Sound, Controls, Camera and, phase 3,
//! Graphics and HUD, whose info card holds the HUD preview). Design px through `Glass`, the rules are
//! 19-glass-hud-design-language.

use super::*;
use crate::hud_layout::HudElem;

/// design px of a row, a section caption, the list window and a row's control column
const ROW_H: f32 = 36.0;
const HEAD_H: f32 = 30.0;
const LIST_H: f32 = 352.0;
const CTL_W: f32 = 210.0;
/// REMASTER Graphics sub-pages (#717, the mockup's `.subpages`): the bar's top and height in the rows card, and the
/// list window under it (eight rows from y + 66)
const SUB_TOP: f32 = 10.0;
const SUB_H: f32 = 40.0;
const SUB_LIST_TOP: f32 = 66.0;
const SUB_LIST_H: f32 = 288.0;
/// REMASTER (#760): how far a row under a master switch (`PauseRow::sub`) is indented
const SUB_INDENT: f32 = 30.0;
/// `.dopt`: an option of an open dropdown, the list's padding and the gap above each group after the first
const DROP_OPT_H: f32 = 26.0;
const DROP_PAD: f32 = 4.0;
const DROP_GROUP_GAP: f32 = 5.0;
/// the pause menu's rows card and info card (design px)
pub(super) const ROWS_CARD: (f32, f32, f32, f32) = (62.0, 228.0, 700.0, 372.0);
pub(super) const INFO_CARD: (f32, f32, f32, f32) = (782.0, 228.0, 436.0, 372.0);

/// The help of the four pad tuning sliders (the Controls tab's last rows).
pub(super) const CTL_TUNE_HELP: [&str; 4] = [
    "How far the stick moves before the car steers. Raise it if the car pulls on its own.",
    "How far the triggers move before throttle and brake respond.",
    "Steering per stick travel. Above 100% reaches full lock before the end of the stick.",
    "Strength of the pad's rumble: rough surfaces, kerbs, wheelspin and hits. 0% turns it off.",
];

/// One cap of a binding: a PromptFont glyph (a key cap or button already) or a name on a drawn cap.
pub(super) enum Cap {
    Glyph(char, [f32; 4]),
    Text(String),
}

/// A task's key and pad caps; `waiting` while a binding waits for its control.
pub(super) struct BindCaps {
    pub key: Cap,
    pub pad: Cap,
    pub pad_dim: bool,
    pub waiting: bool,
    /// which of the two caps the row has: a car task has both, a push-to-talk row (#569) one
    pub show: (bool, bool),
    /// the line under the caps while the binding waits
    pub prompt: &'static str,
}

pub(super) enum PauseVal {
    Choice(Vec<String>, usize),
    Switch(bool),
    Slider(f32, String),
    Bind(BindCaps),
    /// a text field (the Personal screen, #91): the value, its length limit (the counter shows up to
    /// 15) and, while it is typed into, the caret and the selection's other end (#707 `Game::edit_at`); `hint` is the
    /// dimmed placeholder shown while the value is empty (None: `--`)
    Text { value: String, max: usize, edit: Option<(usize, usize)>, hint: Option<&'static str> },
    /// a colour swatch and its name between the arrows; `first` / `last` dim the arrow at an end of the list
    Swatch { rgb: [u8; 3], name: String, first: bool, last: bool },
    /// the Sound screen's output choice (#260): a wide `< NAME >` and, in the info card, the list of outputs
    Device(DeviceView),
    /// a row that opens a screen (the HUD tab's Edit layout, #542): its state and the Enter key's glyph
    Action(String),
    /// a dropdown (#717, the Graphics sub-pages' Render AA and Post AA): the values and the one set (the open list is
    /// `drop_list`)
    Drop { list: Vec<String>, cur: usize },
}

pub(super) struct PauseRow {
    pub label: String,
    pub help: String,
    pub val: PauseVal,
    /// 1.0, or 0.4 for a row that does not apply
    pub dim: f32,
    /// REMASTER (#760): a row that hangs under a master switch (the traced effects): indented, with a rail down its side
    pub sub: bool,
}

/// What the selected row of a settings screen is, for its hints: a key binding (Enter changes it), a dropdown (Enter
/// opens it) or anything else (the arrows change it).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SelKind {
    Bind,
    Drop,
    Other,
}

pub(super) enum PauseItem {
    /// a section caption with its dashed rule
    Head(String),
    Row(PauseRow),
}

impl PauseRow {
    /// A row of today's option panels (`OptRow`) with its help text.
    pub fn from_opt(row: OptRow, help: &str) -> PauseRow {
        let val = match row.val {
            RowValue::Control(Control::Switch(on)) => PauseVal::Switch(on),
            RowValue::Control(Control::Slider(f, text)) => PauseVal::Slider(f, text),
            // the panels' own check box for an Off / On choice
            RowValue::Choices(list, cur) if list.len() == 2 && list[0] == "Off" && list[1] == "On" => PauseVal::Switch(cur == 1),
            RowValue::Choices(list, cur) => PauseVal::Choice(list.iter().map(|s| s.trim_matches(|c| c == '<' || c == '>' || c == ' ').to_string()).collect(), cur),
        };
        PauseRow { label: row.label.trim_end_matches(':').to_string(), help: help.to_string(), val, dim: row.dim, sub: false }
    }
}

/// The item index of row number `sel` (`sel` counts rows only, not captions).
fn row_item(items: &[PauseItem], sel: usize) -> usize {
    items.iter().enumerate().filter(|(_, i)| matches!(i, PauseItem::Row(_))).nth(sel).map_or(0, |(i, _)| i)
}

/// First item shown in a list window of `avail` design px: the selected item centred, no blank
/// space at the end, whole rows only (`Batch` cannot clip, so the list steps a row at a time).
pub(super) fn rows_first(heights: &[f32], sel: usize, avail: f32) -> usize {
    if heights.iter().sum::<f32>() <= avail {
        return 0;
    }
    // the first item from which everything to the end still fits
    let (mut tail, mut max_first) = (0.0, heights.len());
    for (i, h) in heights.iter().enumerate().rev() {
        if tail + h > avail {
            break;
        }
        tail += h;
        max_first = i;
    }
    let want = heights[..sel].iter().sum::<f32>() - (avail - heights[sel]) * 0.5;
    let (mut y, mut first) = (0.0, 0);
    while y < want && first < sel {
        y += heights[first];
        first += 1;
    }
    first.min(max_first)
}

fn with_a(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * a]
}

/// A CSS line box with the font's normal line height, in design px.
pub(super) fn line_h(f: HudFont, px: f32) -> f32 {
    let face = ui_font::face(f);
    (face.ascender - face.descender) * px / ui_font::SRC
}

/// The text wrapped to `max_w` canvas px.
pub(super) fn wrap_text(b: &Batch, f: HudFont, st: &FontStyle, text: &str, max_w: f32) -> Vec<String> {
    let (mut lines, mut line) = (Vec::new(), String::new());
    for word in text.split(' ') {
        let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if !line.is_empty() && b.font_width(f, &next, st) - st.tracking > max_w {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = next;
        }
    }
    lines.push(line);
    lines
}

/// `.card.panel`: the glass card a little darker under long text (the standings' fill).
pub(crate) fn glass_panel(m: &mut Mesh, d: Glass, rect: (f32, f32, f32, f32)) {
    m.fill(&vec::rounded_rect(rect.0, rect.1, rect.2, rect.3, d.d(12.0)), [6.0 / 255.0, 14.0 / 255.0, 28.0 / 255.0, 0.38], d.px);
    glass_card(m, d, rect, d.d(12.0), (0.11, 0.03), 0.36, (10.0, 26.0, 0.45), 0.35, None);
}

/// `.check` (19.4): a check box `size` design px square with corners of `radius` at (bx, by), lit cyan with its tick
/// when on (the tick drawn in the 22 px box's units).
pub(super) fn check_box(m: &mut Mesh, d: Glass, at: (f32, f32), size: (f32, f32), lit: bool, a: f32) {
    check_box_in(m, d, at, size, lit.then_some(CHECK_BLUE), a);
}

/// A lit check box's glow and the top and bottom of its fill.
pub(super) type CheckTint = (u32, u32, u32);
/// `.check.on`: sector-1 blue.
const CHECK_BLUE: CheckTint = (0x50c8ff, 0x6fdcff, 0x2aa6d4);

/// `check_box` in a colour of the caller's (`None` = off): the room's READY card ticks in green (#714).
pub(super) fn check_box_in(m: &mut Mesh, d: Glass, (bx, by): (f32, f32), (size, radius): (f32, f32), lit: Option<CheckTint>, a: f32) {
    let (s, k) = (d.d(size), size / 22.0);
    let r = vec::rounded_rect(bx, by, s, s, d.d(radius));
    if let Some((glow, top, bottom)) = lit {
        m.halo(&r, d.d(14.0), hex(glow, 0.75 * a));
        m.fill_with(&r, &|q| {
            let t = ((q[1] - by) / s).clamp(0.0, 1.0);
            let mix = |shift: u32| {
                let (from, to) = (((top >> shift) & 0xff) as f32, ((bottom >> shift) & 0xff) as f32);
                (from + (to - from) * t) / 255.0
            };
            [mix(16), mix(8), mix(0), a]
        }, d.px);
        m.stroke(&[[bx + d.d(5.0 * k), by + d.d(1.0)], [bx + s - d.d(5.0 * k), by + d.d(1.0)]], false, d.w(1.0), Ends::Butt, [1.0, 1.0, 1.0, 0.6 * a], d.px);
        let tick = [[bx + d.d(5.0 * k), by + d.d(11.5 * k)], [bx + d.d(9.0 * k), by + d.d(15.5 * k)], [bx + d.d(17.0 * k), by + d.d(6.5 * k)]];
        m.stroke(&tick, false, d.w(2.4 * k), Ends::Round, hex(0x04243a, a), d.px);
    } else {
        m.fill(&r, [1.0, 1.0, 1.0, 0.08 * a], d.px);
        m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_LINE, 0.5 * a), d.px);
    }
}

/// `.kcap`'s body: a key cap (`round`: a pad button's pill) of `w` x `h` canvas px at (x, y).
pub(super) fn cap_body(m: &mut Mesh, d: Glass, (x, y, w, h): (f32, f32, f32, f32), round: bool, a: f32) {
    let body = vec::rounded_rect(x, y, w, h, if round { h * 0.5 } else { d.d(5.0) });
    m.fill(&vec::rounded_rect(x, y + d.d(2.0), w, h, if round { h * 0.5 } else { d.d(5.0) }), [0.0, 0.0, 0.0, 0.45 * a], d.px);
    m.fill_with(&body, &|q| [1.0, 1.0, 1.0, (0.28 - 0.20 * ((q[1] - y) / h).clamp(0.0, 1.0)) * a], d.px);
    m.stroke(&body, true, d.w(1.0), Ends::Round, [1.0, 1.0, 1.0, 0.4 * a], d.px);
}

impl Game {
    /// The Sound tab's rows in the pause order (SFX, CD volume, CD music, ambient, engine sound, acoustics).
    pub(super) fn pause_sound_rows(&self) -> Vec<(OptRow, &'static str)> {
        let mut all: Vec<Option<_>> = self.sound_items().into_iter().map(Some).collect();
        [0, 1, 3, 2, 6, 7].into_iter().map(|i| all[i].take().expect("sound item")).collect()
    }

    /// The Controls tab: the car tasks with their key and pad caps, then the keyboard layout and the
    /// pad's tuning sliders under their own captions.
    fn pause_controls_items(&self) -> Vec<PauseItem> {
        let dev = self.pad_device();
        let layout = self.controls.layout();
        let pad_off = !self.controls.pad_active();
        let mut help = "Press Enter, then the key or button for this task. Esc cancels; Start cancels a pad binding.".to_string();
        if !layout.is_custom() {
            help += &format!(" Binding a key copies the {} layout to Custom first.", layout.name);
        }
        if pad_off {
            help += &format!(" The {} layout drives the pad itself, so the pad bindings are off.", layout.name);
        }
        let mut items: Vec<PauseItem> = (0..CAR_TASKS)
            .map(|t| {
                let key = match layout.bind[t] {
                    Some(c) => code_glyph(c, dev).map_or_else(|| Cap::Text(c.name().to_uppercase()), |(g, tint)| Cap::Glyph(g, tint)),
                    None => Cap::Text("-".into()),
                };
                let pad = self.controls.pad_bind[t].map_or(Cap::Text("-".into()), |p| {
                    let (g, tint) = pad_glyph(p, dev);
                    Cap::Glyph(g, tint)
                });
                let waiting = self.capture.is_some_and(|c| c.task == t && c.any);
                PauseItem::Row(PauseRow { label: TASK_LABELS[t].into(), help: help.clone(), val: PauseVal::Bind(BindCaps { key, pad, pad_dim: pad_off, waiting, show: (true, true), prompt: "PRESS A KEY OR A BUTTON" }), dim: 1.0, sub: false })
            })
            .collect();
        items.push(PauseItem::Head("Keyboard".into()));
        let names = self.controls.layouts.iter().map(|l| l.name.clone()).collect();
        items.push(PauseItem::Row(PauseRow {
            label: "Layout".into(),
            help: "The control layout: the presets of the install (Game/*.clo) and Custom. Changing a key edits Custom.".into(),
            val: PauseVal::Choice(names, self.controls.active),
            dim: 1.0,
            sub: false,
        }));
        items.push(PauseItem::Head("Controller".into()));
        for (i, label) in CTL_TUNE_LABELS.iter().enumerate() {
            let (lo, hi) = PAD_TUNE_RANGE[i];
            let v = self.settings.pad_tune[i];
            items.push(PauseItem::Row(PauseRow { label: (*label).into(), help: CTL_TUNE_HELP[i].into(), val: PauseVal::Slider((v - lo) as f32 / (hi - lo) as f32, format!("{v}%")), dim: 1.0, sub: false }));
        }
        items.extend(self.talk_items(dev));
        items
    }

    /// The push-to-talk rows (#569): the key combination the voice chat listens for, and the pad button that holds it.
    fn talk_items(&self, dev: Device) -> Vec<PauseItem> {
        let s = &self.settings;
        let mut keys_help = "The key or keys Discord's push-to-talk is set to (Discord: Settings, Keybinds). Press Enter, then press them together; a modifier alone works too. Delete clears it. The game holds these keys while you hold the button below, and ignores them meanwhile.".to_string();
        let button_help = "The pad or wheel button to hold while you talk. It does nothing else in the game: a car task on the same button gives way to it. Press Enter, then the button. Delete clears it; Esc or Start cancels.";
        if let Some(e) = &self.talk_err {
            keys_help += &format!(" NOT WORKING: {e}.");
        } else if s.talk_keys.is_empty() != s.talk_button.is_none() {
            keys_help += " Set both rows for it to work.";
        }
        let waiting = |r| self.capture.is_some_and(|c| c.talk == Some(r));
        let keys = if s.talk_keys.is_empty() { Cap::Text("-".into()) } else { Cap::Text(talk_key::label(&s.talk_keys)) };
        let pad = s.talk_button.map_or(Cap::Text("-".into()), |b| {
            let (g, tint) = pad_glyph(PadIn::Button(b), dev);
            Cap::Glyph(g, tint)
        });
        let caps = |key, pad, show, waiting, prompt| PauseVal::Bind(BindCaps { key, pad, pad_dim: false, waiting, show, prompt });
        vec![
            PauseItem::Head("Push to talk".into()),
            PauseItem::Row(PauseRow {
                label: "Discord key".into(),
                help: keys_help,
                val: caps(keys, Cap::Text("-".into()), (true, false), waiting(TalkRow::Keys), "PRESS THE KEYS DISCORD LISTENS FOR"),
                dim: 1.0,
                sub: false,
            }),
            PauseItem::Row(PauseRow {
                label: "Push-to-talk button".into(),
                help: button_help.into(),
                val: caps(Cap::Text("-".into()), pad, (false, true), waiting(TalkRow::Button), "PRESS A PAD BUTTON"),
                dim: 1.0,
                sub: false,
            }),
        ]
    }

    /// The rows of the settings tab on screen, captions included.
    fn settings_items(&self, b: &Batch, r: Option<&RaceState>) -> Vec<PauseItem> {
        match self.screen {
            Screen::Sound => {
                let mut items: Vec<PauseItem> = self.sound_items().into_iter().map(|(r, h)| PauseItem::Row(PauseRow::from_opt(r, h))).collect();
                // #260: the main menu's Sound screen only; the pause tab (`pause_sound_rows`) keeps its six
                items.push(self.device_row());
                items
            }
            Screen::PauseSfx => self.pause_sound_rows().into_iter().map(|(r, h)| PauseItem::Row(PauseRow::from_opt(r, h))).collect(),
            Screen::Graphics | Screen::PauseGfx | Screen::PauseCam | Screen::PauseHud => {
                let e = self.gfx.unwrap_or_else(|| GfxEdit::new(&self.settings));
                let paged = self.gfx_paged();
                let mut items = Vec::new();
                for (k, (name, rows)) in modern_sections(self.screen, self.gfx_page, &self.settings.view).into_iter().enumerate() {
                    // the Graphics sub-page's name is the bar over the list (#717), not a caption in it; the captions of the
                    // sections after its first rows are (#760: Lighting's traced effects)
                    if !name.is_empty() && (!paged || k > 0) {
                        items.push(PauseItem::Head(name.into()));
                    }
                    for row in rows {
                        let (label, val) = self.gfx_row_view_modern(row, &e);
                        let dim = if row.active_in(&self.settings) { 1.0 } else { 0.4 };
                        let mut pr = PauseRow::from_opt(OptRow { label: label.into(), val, dim }, row.help_modern());
                        pr.sub = paged && row.rt_section().is_some();
                        if row == GfxRow::HudLayout {
                            pr.val = PauseVal::Action(if self.settings.hud.layout.custom { "CUSTOM" } else { "STOCK" }.into());
                        }
                        if let (true, true, PauseVal::Choice(list, cur)) = (paged, row.dropdown(), &pr.val) {
                            pr.val = PauseVal::Drop { list: list.clone(), cur: *cur };
                        }
                        // the Modern HUD shrinks to fit a small window: say what it is drawn at
                        if let (GfxRow::HudScale, Some(r), true) = (row, r, dim == 1.0) {
                            let (asked, fit) = (self.settings.hud.scale, hud::effective_scale(self, r, b));
                            if fit + 0.005 < asked as f32 / 100.0 {
                                pr.help += &format!(" Now drawn at {:.0}% to fit.", fit * 100.0);
                            }
                        }
                        items.push(PauseItem::Row(pr));
                    }
                }
                items
            }
            Screen::PauseControls | Screen::Controls => self.pause_controls_items(),
            // #601: the rows the Classic page draws too
            Screen::AiOptions => self.ai_rows().into_iter().map(|(label, choices, cur, help)| PauseItem::Row(PauseRow::from_opt(OptRow { label: label.into(), val: RowValue::Choices(choices, cur), dim: 1.0 }, &help))).collect(),
            _ => Vec::new(),
        }
    }

    /// REMASTER (#717): the screen on show is Graphics in its sub-pages (the main menu's screen or the pause tab).
    pub(super) fn gfx_paged(&self) -> bool {
        matches!(self.screen, Screen::Graphics | Screen::PauseGfx) && self.settings.view.modern_menu()
    }

    /// The rows card and the info card of the settings screen on show (pause tab or main menu
    /// screen); what the selected row is (for the hints).
    fn settings_cards(&self, b: &mut Batch, d: Glass, r: Option<&RaceState>, pulse: f32) -> SelKind {
        let items = self.settings_items(b, r);
        let n_rows = items.iter().filter(|i| matches!(i, PauseItem::Row(_))).count();
        if n_rows == 0 {
            return SelKind::Other;
        }
        let sel = self.sel.min(n_rows - 1);
        let (name, icon) = match self.screen {
            Screen::PauseSfx | Screen::Sound => ("Sound", ui_font::icon::VOLUME),
            Screen::PauseControls | Screen::Controls => ("Controls", ui_font::icon::GAMEPAD),
            Screen::AiOptions => ("Difficulty", ui_font::icon::USERS),
            Screen::PauseGfx => ("Graphics", ui_font::icon::MONITOR),
            Screen::Graphics => ("Graphics", ui_font::icon::MONITOR),
            Screen::PauseHud => ("HUD", ui_font::icon::GAUGE),
            _ => ("Camera", ui_font::icon::CAMERA),
        };
        // Graphics names its sub-page in the caption (#717)
        let name = if self.gfx_paged() { format!("{name} // {}", GFX_SUBPAGES[self.gfx_page.min(GFX_SUBPAGES.len() - 1)].0) } else { name.to_string() };
        self.pause_rows_card(b, d, &items, sel, pulse);
        // the selected option row of the Graphics, HUD or Camera page, and why it does nothing now (#717)
        let gfx_row = matches!(self.screen, Screen::Graphics | Screen::PauseGfx | Screen::PauseCam | Screen::PauseHud)
            .then(|| gfx_page_rows(self.screen, self.gfx_page, &self.settings.view).get(sel).copied())
            .flatten();
        let why = gfx_row.and_then(|row| row.why(&self.settings));
        // the HUD tab shows the race screen's pieces instead of the value: the selected row's lit
        let hud = (self.screen == Screen::PauseHud).then(|| (gfx_row.map_or(&[][..], |row| row.hud_lit()), self.hud_pieces_shown()));
        let note = gfx_row.and_then(|row| row.note(&self.settings));
        self.pause_info_card(b, d, &items, sel, &name, icon, hud, why, note, pulse);
        // display changes wait for Apply (and the keep-settings question)
        if matches!(self.screen, Screen::Graphics | Screen::PauseGfx) && self.gfx.is_some_and(|e| e.display != self.settings.display) {
            let (ix, iy, iw, _) = INFO_CARD;
            let st = d.font(HudFont::Glass, 10.0, 1.5, hex(G_ORANGE, 1.0));
            let text = "NOT APPLIED";
            let tw = b.font_width(HudFont::Glass, text, &st) - st.tracking;
            let (w, h) = (tw + d.d(16.0), d.d(18.0));
            let (x, y) = (d.x(ix + iw - 16.0) - w, d.y(iy + 40.0));
            let tag = vec::rounded_rect(x, y, w, h, d.d(7.0));
            let mut m = Mesh::default();
            m.fill(&tag, hex(0x0a1626, 1.0), d.px);
            m.stroke(&tag, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 0.6), d.px);
            b.mesh(&m);
            b.font_text(HudFont::Glass, text, x + d.d(8.0), d.cap_top(HudFont::Glass, 10.0, y, Some(18.0)), &st);
        }
        match &items[row_item(&items, sel)] {
            PauseItem::Row(PauseRow { val: PauseVal::Bind(_), .. }) => SelKind::Bind,
            PauseItem::Row(PauseRow { val: PauseVal::Drop { .. }, .. }) => SelKind::Drop,
            _ => SelKind::Other,
        }
    }

    /// The pause menu's Sound, Camera, Controls, Graphics or HUD tab: the cards and the hints.
    pub(super) fn pause_settings_tab(&self, b: &mut Batch, d: Glass, r: &RaceState, pulse: f32) {
        let kind = self.settings_cards(b, d, Some(r), pulse);
        if self.asking() {
            return;
        }
        if self.drop_hints(b, d) {
            return;
        }
        // the hints: the tab's own after TABS / MOVE / CHANGE / RESUME
        if self.capture.is_some() {
            let pad = self.pad_device();
            Self::glass_hints_dev(b, d, &[(&[(Device::Keyboard, 3), (pad, 8)], "CANCEL")], 626.0);
            return;
        }
        let device = self.controls.last;
        let mut hints: Vec<(&[usize], &str)> = vec![(&[4, 5], "TABS")];
        if self.gfx_paged() {
            hints.push((&[14, 15], "PAGE"));
        }
        hints.extend([(&[9, 10][..], "MOVE"), Self::change_hint(kind), (&[3], "RESUME")]);
        match self.screen {
            Screen::PauseCam | Screen::PauseGfx => hints.extend([(&[6][..], "APPLY"), (&[7][..], "DEFAULTS")]),
            Screen::PauseHud => hints.push((&[7], "DEFAULTS")),
            Screen::PauseControls => hints.push((&[7], "DEFAULTS")),
            _ => {}
        }
        Self::glass_hints_pulse(b, d, device, &hints, 626.0, self.apply_pulse(&hints, pulse));
    }

    /// A main menu settings screen (Graphics): the cards and the hints, BACK instead of RESUME.
    pub(super) fn settings_screen_body(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let kind = self.settings_cards(b, d, None, pulse);
        if self.asking() {
            return;
        }
        if self.drop_hints(b, d) {
            return;
        }
        if self.capture.is_some() {
            let pad = self.pad_device();
            Self::glass_hints_dev(b, d, &[(&[(Device::Keyboard, 3), (pad, 8)], "CANCEL")], 626.0);
            return;
        }
        let mut hints: Vec<(&[usize], &str)> = Vec::new();
        if self.screen == Screen::Graphics {
            hints.push((&[14, 15], "PAGE"));
        }
        if self.screen == Screen::Sound {
            hints.push((&[4, 5], "PAGES"));
        }
        hints.extend([(&[9, 10][..], "MOVE"), Self::change_hint(kind)]);
        if self.screen == Screen::Graphics {
            hints.extend([(&[6][..], "APPLY"), (&[7][..], "DEFAULTS")]);
        } else if matches!(self.screen, Screen::Controls | Screen::AiOptions) {
            hints.push((&[7], "DEFAULTS"));
        }
        hints.push((&[3], "BACK"));
        Self::glass_hints_pulse(b, d, self.controls.last, &hints, 626.0, self.apply_pulse(&hints, pulse));
    }

    /// REMASTER (#717): the APPLY hint pulses while the Graphics pages wait for a display change (NOT APPLIED).
    fn apply_pulse(&self, hints: &[(&[usize], &str)], pulse: f32) -> Option<(usize, f32)> {
        let waiting = self.gfx_paged() && self.gfx.is_some_and(|e| e.display != self.settings.display);
        hints.iter().position(|h| h.1 == "APPLY").filter(|_| waiting).map(|i| (i, pulse))
    }

    /// The CHANGE hint for the selected row: Enter on a binding, Enter (OPEN) on a dropdown, else the arrows.
    fn change_hint(kind: SelKind) -> (&'static [usize], &'static str) {
        match kind {
            SelKind::Bind => (&[2], "CHANGE"),
            SelKind::Drop => (&[2], "OPEN"),
            SelKind::Other => (&[0, 1], "CHANGE"),
        }
    }

    /// While a dropdown is open (#717): its list over everything and only its hints (MOVE, SELECT, CANCEL). False when
    /// none is open.
    fn drop_hints(&self, b: &mut Batch, d: Glass) -> bool {
        if !self.gfx_paged() || !self.gfx.is_some_and(|e| e.drop.is_some()) {
            return false;
        }
        Self::glass_hints(b, d, self.controls.last, &[(&[9, 10], "MOVE"), (&[2], "SELECT"), (&[3], "CANCEL")], 626.0);
        self.drop_list(b, d);
        true
    }

    /// The rows card: the list window round the selected row, the scroll bar at its right edge. Graphics (#717) has its
    /// sub-page bar at the top and eight rows under it.
    fn pause_rows_card(&self, b: &mut Batch, d: Glass, items: &[PauseItem], sel: usize, pulse: f32) {
        if !self.gfx_paged() {
            return self.rows_card(b, d, ROWS_CARD, 672.0, LIST_H, items, sel, pulse);
        }
        let (cx, cy, cw, ch) = ROWS_CARD;
        let mut m = Mesh::default();
        glass_panel(&mut m, d, (d.x(cx), d.y(cy), d.d(cw), d.d(ch)));
        b.mesh(&m);
        self.subpage_bar(b, d);
        let (first, heights) = self.rows_in(b, d, (cx + 10.0, cy + SUB_LIST_TOP), 672.0, SUB_LIST_H, items, sel, pulse);
        // (#760: Lighting with ray tracing on is longer than its window)
        Self::scroll_bar(b, d, (cx, cy + SUB_LIST_TOP - 10.0, cw, ch - SUB_LIST_TOP + 10.0), SUB_LIST_H, first, &heights);
    }

    /// `.droplist`: the open dropdown's values under its field (above it when there is no room below, else moved to fit
    /// the screen), over every card. The value set is lit blue with a tick, the cursor has the orange rim; a rule
    /// marks where a method starts. A scrim under it takes a click anywhere else (closes the list).
    fn drop_list(&self, b: &mut Batch, d: Glass) {
        let Some(cur) = self.gfx.and_then(|e| e.drop) else { return };
        let rows = gfx_page_rows(self.screen, self.gfx_page, &self.settings.view);
        let Some(&row) = rows.get(self.sel.min(rows.len().saturating_sub(1))) else { return };
        let Some((list, set)) = row.merged(&self.settings.view) else { return };
        let group = |i: usize| i % AA_STOPS.len() == 1;
        // the field (design px): the selected row's control column; a sub-page lists at most eight rows, so from its top
        let (fx, fw) = (ROWS_CARD.0 + 10.0 + 672.0 - 15.0 - CTL_W, CTL_W);
        let ftop = ROWS_CARD.1 + SUB_LIST_TOP + self.sel.min(rows.len() - 1) as f32 * ROW_H + (ROW_H - 28.0) * 0.5;
        let h = list.len() as f32 * DROP_OPT_H + (1..list.len()).filter(|&i| group(i)).count() as f32 * DROP_GROUP_GAP + 2.0 * DROP_PAD + 2.0;
        let below = ftop + 28.0 + 2.0;
        let y = if below + h <= 700.0 { below } else if ftop - 2.0 - h >= 20.0 { ftop - 2.0 - h } else { (700.0 - h).max(20.0) };
        menu_hits::hit(menu_hits::MenuAct::DropClose, [0.0, 0.0, b.canvas.w, b.canvas.h]);
        let mut m = Mesh::default();
        let r = vec::rounded_rect(d.x(fx), d.y(y), d.d(fw), d.d(h), d.d(10.0));
        m.halo(&vec::rounded_rect(d.x(fx), d.y(y + 14.0), d.d(fw), d.d(h), d.d(10.0)), d.d(34.0), [0.0, 0.0, 0.0, 0.7]);
        m.fill(&r, hex(0x07101f, 1.0), d.px);
        m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_LINE, 0.4), d.px);
        let (ox, ow) = (fx + 1.0 + DROP_PAD, fw - 2.0 - 2.0 * DROP_PAD);
        let mut oy = y + 1.0 + DROP_PAD;
        let mut texts = Vec::new();
        for (i, text) in list.iter().enumerate() {
            if group(i) {
                oy += DROP_GROUP_GAP;
                m.stroke(&[[d.x(ox + 8.0), d.y(oy - 4.0)], [d.x(ox + ow - 8.0), d.y(oy - 4.0)]], false, d.w(1.0), Ends::Butt, hex(G_LINE, 0.25), d.px);
            }
            let rect = menu_hits::design(d, (ox, oy, ow, DROP_OPT_H));
            menu_hits::hit(menu_hits::MenuAct::DropOpt(i), rect);
            let rr = vec::rounded_rect(rect[0], rect[1], rect[2], rect[3], d.d(6.0));
            let mid = oy + DROP_OPT_H * 0.5;
            if i == set {
                m.fill(&rr, hex(G_S1, 0.18), d.px);
                // `.dopt.on::after`: the tick, an L turned 45 degrees, 15 px in
                let p = |u: f32, v: f32| [d.x(ox + 15.0 + u), d.y(mid + v)];
                m.stroke(&[p(-4.0, 1.0), p(-1.5, 3.5), p(4.0, -2.5)], false, d.w(2.0), Ends::Butt, hex(G_S1, 1.0), d.px);
            }
            if i == cur {
                m.fill(&rr, hex(G_ORANGE, 0.08), d.px);
                m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 1.0), d.px);
            }
            texts.push((text.to_uppercase(), oy, i == cur));
            oy += DROP_OPT_H;
        }
        b.mesh(&m);
        for (text, top, at) in &texts {
            let st = d.font(HudFont::GlassMed, 15.0, 0.5, hex(if *at { G_ORANGE } else { 0xffffff }, 1.0));
            let w = b.font_width(HudFont::GlassMed, text, &st) - st.tracking;
            b.font_text(HudFont::GlassMed, text, d.x(ox + ow * 0.5) - w * 0.5, d.cap_top(HudFont::GlassMed, 15.0, d.y(*top), Some(DROP_OPT_H)), &st);
        }
    }

    /// `.subpages`: the Z cap (LT on a pad), the seven sub-page names as equal chips, the selected one white on sector-1
    /// blue like `.vchip.on`, the C cap (RT), then the dashed rule over the rows. Each chip takes a click, the caps step
    /// like their keys.
    fn subpage_bar(&self, b: &mut Batch, d: Glass) {
        let (cx, cy, _, _) = ROWS_CARD;
        let n = GFX_SUBPAGES.len();
        // 14 px in from each side: a cap with 3 px either side, 4 px between the items
        let (left, width) = (cx + 14.0, 672.0);
        let cap = 3.0 + 26.0 + 3.0;
        let chip_w = (width - 2.0 * cap - 4.0 * (n + 1) as f32) / n as f32;
        let mid = cy + SUB_TOP + SUB_H * 0.5;
        let mut m = Mesh::default();
        let mut runs = Vec::new();
        for (k, (name, _)) in GFX_SUBPAGES.iter().enumerate() {
            let x = left + cap + 4.0 + k as f32 * (chip_w + 4.0);
            let rect = (d.x(x), d.y(mid - 15.0), d.d(chip_w), d.d(30.0));
            menu_hits::hit(menu_hits::MenuAct::Chip(k), [rect.0, rect.1, rect.2, rect.3]);
            let on = k == self.gfx_page;
            if on {
                let r = vec::rounded_rect(rect.0, rect.1, rect.2, rect.3, d.d(8.0));
                m.halo(&r, d.d(10.0), hex(0x50aaff, 0.35));
                m.fill(&r, hex(G_S1, 0.14), d.px);
                m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_S1, 0.8), d.px);
            }
            runs.push((name.to_uppercase(), x + chip_w * 0.5, on));
        }
        let rule = cy + 58.0;
        m.dashed([d.x(cx + 24.0), d.y(rule)], [d.x(cx + 24.0 + 652.0), d.y(rule)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&m);
        for (name, centre, on) in &runs {
            let st = d.font(HudFont::Glass, 14.0, 1.0, hex(if *on { 0xffffff } else { G_DIM }, 1.0));
            let w = b.font_width(HudFont::Glass, name, &st) - st.tracking;
            b.font_text(HudFont::Glass, name, d.x(*centre) - w * 0.5, d.cap_top(HudFont::Glass, 14.0, d.y(mid - 15.0), Some(30.0)), &st);
        }
        // the caps: Z / C on the keyboard, LT / RT on a pad (`glyph_for` kinds 14 / 15)
        for (x, letter, kind, key) in [(left + 3.0 + 13.0, "Z", 14, KeyCode::F7), (left + width - 3.0 - 13.0, "C", 15, KeyCode::F8)] {
            menu_hits::hit(menu_hits::MenuAct::Key(key), [d.x(x - 16.0), d.y(mid - 15.0), d.d(32.0), d.d(30.0)]);
            self.glass_shoulder(b, d, [d.x(x), d.y(mid)], letter, kind);
        }
    }

    /// A rows card at `rect` (design px) listing `items` in a window `list_h` high and `rows_w` wide: the
    /// pause menu's, and the Personal screen's Driver card (#91).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn rows_card(&self, b: &mut Batch, d: Glass, rect: (f32, f32, f32, f32), rows_w: f32, list_h: f32, items: &[PauseItem], sel: usize, pulse: f32) {
        let (cx, cy, cw, ch) = rect;
        let mut m = Mesh::default();
        glass_panel(&mut m, d, (d.x(cx), d.y(cy), d.d(cw), d.d(ch)));
        b.mesh(&m);
        let (first, heights) = self.rows_in(b, d, (cx + 10.0, cy + 10.0), rows_w, list_h, items, sel, pulse);
        Self::scroll_bar(b, d, rect, list_h, first, &heights);
    }

    /// The scroll bar of a rows card: the window's share of the list is the thumb (none when everything fits).
    fn scroll_bar(b: &mut Batch, d: Glass, (cx, cy, cw, ch): (f32, f32, f32, f32), list_h: f32, first: usize, heights: &[f32]) {
        let total: f32 = heights.iter().sum();
        if total > list_h {
            let (bx, top, len) = (d.x(cx + cw - 12.0 + 1.5), d.y(cy + 14.0), d.d(ch - 28.0));
            let t0: f32 = heights[..first].iter().sum();
            let (a, z) = (t0 / total, ((t0 + list_h) / total).min(1.0));
            let mut m = Mesh::default();
            m.stroke(&[[bx, top], [bx, top + len]], false, d.w(3.0), Ends::Round, hex(G_LINE, 0.12), d.px);
            m.stroke(&[[bx, top + len * a], [bx, top + len * z]], false, d.w(3.0), Ends::Round, hex(G_LINE, 0.6), d.px);
            b.mesh(&m);
        }
    }

    /// The rows themselves, `rows_card` without its panel and scroll bar: the list window of `list_h` design px from
    /// the container's top left `(ox, oy)`, `rows_w` wide. Returns the first item shown and every item's height.
    /// The Multi page's requesters (#7) draw them on their own card.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn rows_in(&self, b: &mut Batch, d: Glass, (ox, oy): (f32, f32), rows_w: f32, list_h: f32, items: &[PauseItem], sel: usize, pulse: f32) -> (usize, Vec<f32>) {
        let heights: Vec<f32> = items.iter().map(|i| if matches!(i, PauseItem::Head(_)) { HEAD_H } else { ROW_H }).collect();
        let sel_item = row_item(items, sel);
        let first = rows_first(&heights, sel_item, list_h);
        let (rx, rw) = (d.x(ox), d.d(rows_w));
        let (left, right) = (rx + d.d(15.0), rx + rw - d.d(15.0));
        let mut y = 0.0;
        // the row number (`sel` counts rows, not captions) of the next row drawn, for its click region (#557)
        let mut row_no = items[..first].iter().filter(|i| matches!(i, PauseItem::Row(_))).count();
        for (i, item) in items.iter().enumerate().skip(first) {
            if y + heights[i] > list_h {
                break;
            }
            let top = d.y(oy + y);
            y += heights[i];
            let row = match item {
                PauseItem::Head(name) => {
                    // #760: a caption over rows that hang under a master hangs with them
                    let sub = matches!(items.get(i + 1), Some(PauseItem::Row(r)) if r.sub);
                    let left = if sub { left + d.d(SUB_INDENT) } else { left };
                    let st = d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0));
                    let name = name.to_uppercase();
                    let w = b.font_width(HudFont::GlassMed, &name, &st);
                    b.font_text(HudFont::GlassMed, &name, left, d.cap_top(HudFont::GlassMed, 11.0, top + d.d(8.0), Some(22.0)), &st);
                    let mut m = Mesh::default();
                    let ly = top + d.d(19.0);
                    m.dashed([left + w + d.d(10.0), ly], [right, ly], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.3), d.px);
                    if sub {
                        Self::sub_rail(&mut m, d, rx + d.d(SUB_INDENT), top, d.d(HEAD_H), false);
                    }
                    b.mesh(&m);
                    continue;
                }
                PauseItem::Row(row) => row,
            };
            // `usize::MAX` = no row has the cursor (a requester's cursor is on its buttons)
            let on = sel != usize::MAX && i == sel_item;
            let a = row.dim;
            let (rh, mid) = (d.d(ROW_H), top + d.d(ROW_H) * 0.5);
            // #760: a row under a master switch is indented, with the rail down its side
            let (rx, rw, left) = if row.sub { (rx + d.d(SUB_INDENT), rw - d.d(SUB_INDENT), left + d.d(SUB_INDENT)) } else { (rx, rw, left) };
            Self::row_hits(d, row_no, &row.val, (rx, top, rw, rh), (right - d.d(CTL_W), right));
            row_no += 1;
            let mut m = Mesh::default();
            if row.sub {
                Self::sub_rail(&mut m, d, rx, top, rh, on);
            }
            if on {
                // 19.4: the orange rim with its halo pulsing .3 to .5, never a filled bar
                let rr = vec::rounded_rect(rx, top, rw, rh, d.d(10.0));
                m.halo(&rr, d.d(10.0), hex(G_ORANGE, 0.3 + 0.2 * pulse));
                m.fill(&rr, hex(G_ORANGE, 0.06 + 0.06 * pulse), d.px);
                m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 1.0), d.px);
            } else if i > first && i - 1 != sel_item && matches!(items[i - 1], PauseItem::Row(_)) {
                m.stroke(&[[left, top], [right, top]], false, d.w(1.0), Ends::Butt, hex(G_LINE, 0.09), d.px);
            }
            b.mesh(&m);
            let label = row.label.to_uppercase();
            let col = hex(if on { G_ORANGE } else { G_TEXT }, a);
            b.font_text(HudFont::Glass, &label, left, d.cap_top(HudFont::Glass, 18.0, top, Some(ROW_H)), &d.font(HudFont::Glass, 18.0, 0.5, col));
            self.pause_control(b, d, &row.val, (right - d.d(CTL_W), right), mid, on, a);
        }
        (first, heights)
    }

    /// REMASTER (#760) `.row.sub::after`: the rail down the left of a row under a master switch, 17 design px left of the
    /// row, 2 wide and 1 over each end so the rows' rails run into one line: the "on" blue, orange with a glow beside the
    /// selected row. A dimmed row keeps it at full strength (its contents dim, not the rail).
    fn sub_rail(m: &mut Mesh, d: Glass, rx: f32, top: f32, h: f32, on: bool) {
        let r = vec::rounded_rect(rx - d.d(17.0), top - d.d(1.0), d.d(2.0), h + d.d(2.0), 0.0);
        if on {
            m.halo(&r, d.d(8.0), hex(G_ORANGE, 0.5));
            m.fill(&r, hex(G_ORANGE, 1.0), d.px);
        } else {
            m.fill(&r, hex(0x8fd0ff, 0.45), d.px);
        }
    }

    /// REMASTER (#557): where row `i` of a rows list takes a click (`rect`: the row, canvas px; `c0`..`c1`: its control
    /// column). A choice is selected by its body and stepped by its arrows' ends of the column; a slider is set along
    /// its track; anything else is selected and pressed (Enter).
    fn row_hits(d: Glass, i: usize, val: &PauseVal, (rx, top, rw, rh): (f32, f32, f32, f32), (c0, c1): (f32, f32)) {
        use menu_hits::{hit, MenuAct, RowAct};
        let choice = matches!(val, PauseVal::Choice(..) | PauseVal::Swatch { .. } | PauseVal::Device(_));
        let act = match val {
            _ if choice => RowAct::Select,
            PauseVal::Slider(..) => RowAct::Select,
            // a dropdown (#717): the row's first click selects it, the next opens the list; its field opens it at once
            PauseVal::Drop { .. } => RowAct::Open,
            _ => RowAct::Enter,
        };
        hit(MenuAct::Row { i, act }, [rx, top, rw, rh]);
        match val {
            PauseVal::Drop { .. } => hit(MenuAct::Row { i, act: RowAct::Enter }, [c0, top + (rh - d.d(28.0)) * 0.5, c1 - c0, d.d(28.0)]),
            _ if choice => {
                let c0 = if matches!(val, PauseVal::Device(_)) { c1 - d.d(sound_device::DEVICE_W) } else { c0 };
                hit(MenuAct::Row { i, act: RowAct::Key(KeyCode::ArrowLeft) }, [c0 - d.d(10.0), top, d.d(44.0), rh]);
                hit(MenuAct::Row { i, act: RowAct::Key(KeyCode::ArrowRight) }, [c1 - d.d(34.0), top, d.d(44.0), rh]);
            }
            PauseVal::Slider(f, _) => {
                let t1 = c1 - d.d(12.0 + 42.0);
                hit(MenuAct::Slider { i, f: f.clamp(0.0, 1.0), t0: c0, t1 }, [c0 - d.d(8.0), top, t1 - c0 + d.d(16.0), rh]);
            }
            _ => {}
        }
    }

    /// A row's control in its 210 design px column (`c0`..`c1`), centred on `mid`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pause_control(&self, b: &mut Batch, d: Glass, val: &PauseVal, (c0, c1): (f32, f32), mid: f32, on: bool, a: f32) {
        let cc = (c0 + c1) * 0.5;
        if let PauseVal::Device(v) = val {
            self.device_control(b, d, v, c1, mid, on, a);
            return;
        }
        let mut m = Mesh::default();
        match val {
            PauseVal::Choice(list, cur) => {
                // < VALUE >: the selector's glass triangles, dimmed at the ends (no wrap)
                Self::choice_arrows(&mut m, d, (c0, c1), mid, on, a, (*cur == 0, *cur + 1 >= list.len()));
                b.mesh(&m);
                let text = list[(*cur).min(list.len() - 1)].to_uppercase();
                let st = d.font(HudFont::GlassMed, 17.0, 0.5, hex(0xffffff, a));
                let w = b.font_width(HudFont::GlassMed, &text, &st) - st.tracking;
                b.font_text(HudFont::GlassMed, &text, cc - w * 0.5, d.cap_top(HudFont::GlassMed, 17.0, mid - d.d(10.0), Some(20.0)), &st);
            }
            PauseVal::Swatch { rgb, name, first, last } => {
                Self::choice_arrows(&mut m, d, (c0, c1), mid, on, a, (*first, *last));
                // `.chip`: 26 x 16 with a white ring, then the name, the pair centred
                let st = d.font(HudFont::GlassMed, 17.0, 0.5, hex(0xffffff, a));
                let text = name.to_uppercase();
                let tw = b.font_width(HudFont::GlassMed, &text, &st) - st.tracking;
                let (cw, ch) = (d.d(26.0), d.d(16.0));
                let x = cc - (cw + d.d(8.0) + tw) * 0.5;
                let chip = vec::rounded_rect(x, mid - ch * 0.5, cw, ch, d.d(4.0));
                m.halo(&chip, d.d(8.0), [0.0, 0.0, 0.0, 0.6 * a]);
                m.fill(&chip, [rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, a], d.px);
                m.stroke(&chip, true, d.w(1.0), Ends::Round, [1.0, 1.0, 1.0, 0.55 * a], d.px);
                b.mesh(&m);
                b.font_text(HudFont::GlassMed, &text, x + cw + d.d(8.0), d.cap_top(HudFont::GlassMed, 17.0, mid - d.d(10.0), Some(20.0)), &st);
            }
            PauseVal::Text { value, max, edit, hint } => {
                let editing = edit.is_some();
                // `.tfield`: a 26 px field, white value or `--`, the counter, the caret and the orange rim while typed into
                let (x, h) = (c0, d.d(26.0));
                let r = vec::rounded_rect(x, mid - h * 0.5, c1 - c0, h, d.d(7.0));
                if editing {
                    m.halo(&r, d.d(10.0), hex(G_ORANGE, 0.35 * a));
                    m.fill(&r, hex(G_ORANGE, 0.08 * a), d.px);
                } else {
                    m.fill(&r, [2.0 / 255.0, 8.0 / 255.0, 18.0 / 255.0, 0.35 * a], d.px);
                }
                m.stroke(&r, true, d.w(1.0), Ends::Round, if editing { hex(G_ORANGE, a) } else { hex(G_LINE, 0.18 * a) }, d.px);
                // the inset shadow along the top edge
                m.stroke(&[[x + d.d(6.0), mid - h * 0.5 + d.d(1.5)], [c1 - d.d(6.0), mid - h * 0.5 + d.d(1.5)]], false, d.w(2.0), Ends::Butt, [0.0, 0.0, 0.0, 0.3 * a], d.px);
                b.mesh(&m);
                let (pad, gap) = (d.d(10.0), d.d(8.0));
                let cnt = d.font(HudFont::GlassMed, 11.0, 1.0, hex(G_DIM, a));
                let count = if *max <= 15 { format!("{}/{}", value.chars().count(), max) } else { String::new() };
                let cw = if count.is_empty() { 0.0 } else { b.font_width(HudFont::GlassMed, &count, &cnt) - cnt.tracking };
                if !count.is_empty() {
                    b.font_text(HudFont::GlassMed, &count, c1 - pad - cw, d.cap_top(HudFont::GlassMed, 11.0, mid - h * 0.5, Some(26.0)), &cnt);
                }
                let room = c1 - c0 - 2.0 * pad - if count.is_empty() { 0.0 } else { cw + gap } - if editing { d.d(4.0) } else { 0.0 };
                let st = d.font(HudFont::GlassMed, 16.0, 1.0, hex(0xffffff, a));
                let ty = d.cap_top(HudFont::GlassMed, 16.0, mid - h * 0.5, Some(26.0));
                // #707: the run around the caret (the tail while it is at the end, as before)
                let view = edit.map(|e| line_edit::view(&value.to_uppercase(), e, room, |s| b.font_width(HudFont::GlassMed, s, &st) - st.tracking));
                let shown = match &view {
                    Some(v) => v.shown.clone(),
                    None if value.is_empty() => hint.map_or("--".to_string(), |h| h.to_uppercase()),
                    None => fit_text(b, HudFont::GlassMed, &st, &value.to_uppercase(), room, false),
                };
                let st = if value.is_empty() { FontStyle { color: [191.0 / 255.0, 227.0 / 255.0, 243.0 / 255.0, 0.35 * a], ..st } } else { st };
                // REMASTER #707: the selection, a sector-1 blue band behind its characters
                let at = |b: &Batch, i: usize, v: &line_edit::View| b.font_width(HudFont::GlassMed, v.head(i), &st);
                if let Some((v, (s0, s1))) = view.as_ref().and_then(|v| Some((v, v.sel?))) {
                    let (x0, x1) = (x + pad + at(b, s0, v), x + pad + at(b, s1, v) - st.tracking);
                    b.rect(x0, mid - d.d(9.5), x1 - x0, d.d(19.0), hex(G_S1, 0.35 * a));
                }
                let tw = b.font_text(HudFont::GlassMed, &shown, x + pad, ty, &st);
                // the placeholder of an empty field being typed into: dimmed, after the caret
                if let (true, true, Some(h)) = (editing, value.is_empty(), hint) {
                    b.font_text(HudFont::GlassMed, &h.to_uppercase(), x + pad + d.d(8.0), ty, &st);
                }
                if editing && ((self.t * 1.0).fract() < 0.5) {
                    // `.caret`: 2 x 17, orange with a glow, blinking once a second; after the text, or between two characters
                    let cx = match &view {
                        Some(v) if !v.caret_at_end => x + pad + at(b, v.caret, v) - d.d(1.0),
                        _ => x + pad + tw + d.d(2.0),
                    };
                    let caret = vec::rounded_rect(cx, mid - d.d(8.5), d.d(2.0), d.d(17.0), d.d(1.0));
                    let mut m = Mesh::default();
                    m.halo(&caret, d.d(6.0), hex(G_ORANGE, 0.9));
                    m.fill(&caret, hex(G_ORANGE, 1.0), d.px);
                    b.mesh(&m);
                }
            }
            PauseVal::Switch(lit) => {
                // 19.4: the check box, lit cyan when on; ON / OFF beside it
                let (bx, by) = (cc - d.d(11.0), mid - d.d(11.0));
                check_box(&mut m, d, (bx, by), (22.0, 6.0), *lit, a);
                b.mesh(&m);
                let st = d.font(HudFont::GlassMed, 15.0, 0.5, hex(G_DIM, a));
                b.font_text(HudFont::GlassMed, if *lit { "ON" } else { "OFF" }, bx - d.d(10.0 + 34.0), d.cap_top(HudFont::GlassMed, 15.0, mid - d.d(10.0), Some(20.0)), &st);
            }
            PauseVal::Slider(f, text) => {
                // blue fill with glow and a knob, orange on the selected row; the value after it
                let (t0, t1) = (c0, c1 - d.d(12.0 + 42.0));
                let kx = t0 + (t1 - t0) * f.clamp(0.0, 1.0);
                let track = vec::rounded_rect(t0, mid - d.d(2.0), t1 - t0, d.d(4.0), d.d(2.0));
                m.fill(&track, hex(G_LINE, 0.18 * a), d.px);
                if kx > t0 + d.d(1.0) {
                    let fill = vec::rounded_rect(t0, mid - d.d(2.0), kx - t0, d.d(4.0), d.d(2.0));
                    m.halo(&fill, d.d(6.0), hex(0x4aa8ff, 0.8 * a));
                    m.fill(&fill, hex(G_S1, a), d.px);
                }
                let knob = vec::arc([kx, mid], d.d(6.0), 0.0, TAU, 24);
                let ring = vec::arc([kx, mid], d.d(8.0), 0.0, TAU, 24);
                m.halo(&ring, d.d(8.0), if on { hex(G_ORANGE, 0.9 * a) } else { hex(0x6fcbff, 0.8 * a) });
                m.fill(&ring, hex(G_DARK, 0.8 * a), d.px);
                m.fill(&knob, if on { hex(G_ORANGE, a) } else { hex(0xf4fbff, a) }, d.px);
                b.mesh(&m);
                let st = d.font(HudFont::GlassMed, 15.0, 0.0, hex(0xffffff, a));
                let w = b.font_width(HudFont::GlassMed, text, &st) - st.tracking;
                b.font_text(HudFont::GlassMed, text, c1 - w, d.cap_top(HudFont::GlassMed, 15.0, mid - d.d(10.0), Some(20.0)), &st);
            }
            PauseVal::Device(_) => {}
            PauseVal::Drop { list, cur, .. } => {
                // `.drop`: a 28 px field over the column, the value in its middle, the chevron at its right end (turned over
                // while the list is open); the selected row's field and chevron are orange
                let h = d.d(28.0);
                let r = vec::rounded_rect(c0, mid - h * 0.5, c1 - c0, h, d.d(7.0));
                m.fill(&r, [2.0 / 255.0, 8.0 / 255.0, 18.0 / 255.0, 0.35 * a], d.px);
                m.stroke(&r, true, d.w(1.0), Ends::Round, if on { hex(G_ORANGE, a) } else { hex(G_LINE, 0.3 * a) }, d.px);
                b.mesh(&m);
                let text = list.get(*cur).map_or(String::new(), |t| t.to_uppercase());
                let st = d.font(HudFont::GlassMed, 17.0, 0.5, hex(0xffffff, a));
                let w = b.font_width(HudFont::GlassMed, &text, &st) - st.tracking;
                b.font_text(HudFont::GlassMed, &text, cc - w * 0.5, d.cap_top(HudFont::GlassMed, 17.0, mid - d.d(10.0), Some(20.0)), &st);
                let open = on && self.gfx.is_some_and(|e| e.drop.is_some());
                let icon = if open { ui_font::icon::CHEVRON_UP } else { ui_font::icon::CHEVRON_DOWN };
                Self::glass_icon(b, icon, c1 - d.d(8.0 + 18.0), mid - d.d(9.0), d.d(18.0), if on { hex(G_ORANGE, a) } else { hex(0xd8f2ff, a) });
            }
            PauseVal::Action(text) => {
                // the state, then the Enter key's glyph at the column's right end
                let (g, tint) = Self::glyph_for(self.controls.last, 2);
                let gs = FontStyle::new(d.d(17.0), with_a(tint, a));
                let gw = b.font_width(HudFont::Glyphs, &g.to_string(), &gs);
                b.font_text(HudFont::Glyphs, &g.to_string(), c1 - gw, mid - gs.size * 0.5, &gs);
                let st = d.font(HudFont::GlassMed, 17.0, 0.5, hex(0xffffff, a));
                let w = b.font_width(HudFont::GlassMed, text, &st) - st.tracking;
                b.font_text(HudFont::GlassMed, text, cc - w * 0.5, d.cap_top(HudFont::GlassMed, 17.0, mid - d.d(10.0), Some(20.0)), &st);
            }
            PauseVal::Bind(caps) => {
                let h = d.d(22.0);
                let (kw, pw) = (
                    if caps.show.0 { self.cap_width(b, d, &caps.key, h, caps.waiting) } else { 0.0 },
                    if caps.show.1 { self.cap_width(b, d, &caps.pad, h, caps.waiting) } else { 0.0 },
                );
                let gap = if caps.show.0 && caps.show.1 { d.d(10.0) } else { 0.0 };
                let x = cc - (kw + pw + gap) * 0.5;
                if caps.show.0 {
                    self.draw_cap(b, d, &caps.key, (x, mid, kw, h), false, caps.waiting, a, on);
                }
                if caps.show.1 {
                    self.draw_cap(b, d, &caps.pad, (x + kw + gap, mid, pw, h), true, caps.waiting, if caps.pad_dim { a * 0.35 } else { a }, on);
                }
            }
        }
    }

    /// The selector's glass triangles round a control column (`c0`..`c1`): `ends` = (first, last) dims
    /// the arrow that has nowhere to go (no wrap).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn choice_arrows(m: &mut Mesh, d: Glass, (c0, c1): (f32, f32), mid: f32, on: bool, a: f32, ends: (bool, bool)) {
        Self::glass_tri(m, d, c0, mid, true, on, a, ends.0);
        Self::glass_tri(m, d, c1 - d.d(9.0), mid, false, on, a, ends.1);
    }

    /// One of the selector's glass triangles (`.tri`, 9 x 11 design px) with its left edge at canvas `x`, centred on
    /// `mid`; `on` = the selected row's orange with a glow, `end` = dimmed to .2 (nowhere to go).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn glass_tri(m: &mut Mesh, d: Glass, x: f32, mid: f32, left: bool, on: bool, a: f32, end: bool) {
        let accent = hex(if on { G_ORANGE } else { 0xd8f2ff }, a);
        let th = d.d(11.0);
        let p = |u: f32, v: f32| [x + d.d(u), mid - th * 0.5 + d.d(v)];
        let tri = if left { vec![p(8.0, 1.0), p(1.5, 5.5), p(8.0, 10.0)] } else { vec![p(1.0, 1.0), p(7.5, 5.5), p(1.0, 10.0)] };
        let k = if end { 0.2 } else { 1.0 };
        if on && !end {
            m.halo(&tri, d.d(4.0), hex(G_ORANGE, 0.8 * a));
        }
        m.fill(&tri, [1.0, 1.0, 1.0, 0.14 * a * k], d.px);
        m.stroke(&tri, true, d.w(1.6), Ends::Round, with_a(accent, k), d.px);
    }

    /// The width of a cap: the glyph's, or the text's on a drawn cap (26 design px at least).
    fn cap_width(&self, b: &Batch, d: Glass, cap: &Cap, h: f32, waiting: bool) -> f32 {
        if waiting {
            return d.d(34.0).max(h);
        }
        match cap {
            Cap::Glyph(c, _) => b.font_width(HudFont::Glyphs, &c.to_string(), &FontStyle::new(h * 0.95, WHITE)).max(h),
            Cap::Text(t) => (b.font_width(HudFont::Glass, t, &d.font(HudFont::Glass, cap_font(d, h), 0.5, WHITE)) + d.d(14.0)).max(d.d(26.0)),
        }
    }

    /// One cap centred on `mid` at `x`: the glyph, or the name on a drawn cap, or three dots while
    /// the binding waits. `pill`: the pad's round cap.
    #[allow(clippy::too_many_arguments)]
    fn draw_cap(&self, b: &mut Batch, d: Glass, cap: &Cap, (x, mid, w, h): (f32, f32, f32, f32), pill: bool, waiting: bool, a: f32, on: bool) {
        let mut m = Mesh::default();
        if waiting || matches!(cap, Cap::Text(_)) {
            cap_body(&mut m, d, (x, mid - h * 0.5, w, h), pill, a);
            if on {
                m.stroke(&vec::rounded_rect(x, mid - h * 0.5, w, h, if pill { h * 0.5 } else { d.d(5.0) }), true, d.w(1.0), Ends::Round, hex(G_ORANGE, a), d.px);
            }
        }
        if waiting {
            for k in [-1.0, 0.0, 1.0] {
                m.fill(&vec::arc([x + w * 0.5 + k * h * 0.22, mid], h * 0.07, 0.0, TAU, 12), [1.0, 1.0, 1.0, a], d.px);
            }
            b.mesh(&m);
            return;
        }
        b.mesh(&m);
        match cap {
            Cap::Glyph(c, tint) => {
                let st = FontStyle::new(h * 0.95, with_a(*tint, a));
                let gw = b.font_width(HudFont::Glyphs, &c.to_string(), &st);
                b.font_text(HudFont::Glyphs, &c.to_string(), x + (w - gw) * 0.5, mid - st.size * 0.5, &st);
            }
            Cap::Text(t) => {
                let px = cap_font(d, h);
                let st = d.font(HudFont::Glass, px, 0.5, hex(0xffffff, a));
                let tw = b.font_width(HudFont::Glass, t, &st) - st.tracking;
                b.font_text(HudFont::Glass, t, x + (w - tw) * 0.5, d.cap_top(HudFont::Glass, px, mid - h * 0.5, Some(h / d.d(1.0))), &st);
            }
        }
    }

    /// The info card: the tab's icon, the row's name and its place in the list, the help text and
    /// the row's value.
    #[allow(clippy::too_many_arguments)]
    fn pause_info_card(&self, b: &mut Batch, d: Glass, items: &[PauseItem], sel: usize, tab: &str, icon: char, hud: Option<(&[usize], [bool; 16])>, why: Option<&str>, note: Option<String>, pulse: f32) {
        let (ix, iy, iw, ih) = INFO_CARD;
        let (x, y) = (d.x(ix), d.y(iy));
        let mut m = Mesh::default();
        glass_card(&mut m, d, (x, y, d.d(iw), d.d(ih)), d.d(12.0), (0.13, 0.04), 0.36, (10.0, 26.0, 0.45), 0.35, None);
        b.mesh(&m);
        let at = row_item(items, sel);
        let PauseItem::Row(row) = &items[at] else { return };
        let head = items[..at].iter().rev().find_map(|i| if let PauseItem::Head(n) = i { Some(n.as_str()) } else { None });
        let n_rows = items.iter().filter(|i| matches!(i, PauseItem::Row(_))).count();
        // the title block beside the icon, centred on each other
        Self::glass_icon(b, icon, x + d.d(20.0), y + d.d(22.5), d.d(30.0), WHITE);
        let title = row.label.to_uppercase();
        b.font_text(HudFont::Glass, &title, x + d.d(62.0), d.cap_top(HudFont::Glass, 25.0, y + d.d(18.0), Some(26.0)), &d.font(HudFont::Glass, 25.0, 0.5, WHITE));
        let caption = format!("{}{} · {} OF {}", tab.to_uppercase(), head.map_or(String::new(), |h| format!(" // {}", h.to_uppercase())), sel + 1, n_rows);
        let cap = d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0));
        b.font_text(HudFont::GlassMed, &caption, x + d.d(62.0), d.cap_top(HudFont::GlassMed, 11.0, y + d.d(44.0), None), &cap);
        // the help text, wrapped to 396 design px
        let st = d.font(HudFont::GlassMed, 15.0, 0.5, hex(G_TEXT, 1.0));
        let lines = wrap_text(b, HudFont::GlassMed, &st, &row.help, d.d(396.0));
        for (k, line) in lines.iter().enumerate() {
            b.font_text(HudFont::GlassMed, line, x + d.d(20.0), d.cap_top(HudFont::GlassMed, 15.0, y + d.d(78.0 + 20.0 * k as f32), Some(20.0)), &st);
        }
        // the rule under the help (further down when the help is long), then the value
        let device = matches!(row.val, PauseVal::Device(_));
        let rule = (78.0 + 20.0 * lines.len() as f32 + 6.0).max(if hud.is_some() { 124.0 } else if device { sound_device::RULE_MIN } else { 160.0 });
        let mut m = Mesh::default();
        m.dashed([x + d.d(20.0), y + d.d(rule)], [x + d.d(416.0), y + d.d(rule)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&m);
        // REMASTER (#717) `.whyoff`: a row that does nothing now says what it needs; what follows moves down under it
        let rule = match why {
            Some(text) => rule + self.why_box(b, d, (x, y + d.d(rule + 10.0)), text) + 10.0,
            None => rule,
        };
        // the value of a disabled row at .4
        let va = if why.is_some() { 0.4 } else { 1.0 };
        if let Some((lit, shown)) = hud {
            b.font_text(HudFont::GlassMed, "PREVIEW · LIT: THIS ROW · DASHED: HIDDEN", x + d.d(20.0), d.cap_top(HudFont::GlassMed, 11.0, y + d.d(rule + 8.0), None), &cap);
            // 16:9, 372 design px wide where it fits under a long help text (and a disabled row's reason)
            let top = rule + 26.0;
            let h = (ih - top - 13.0).min(209.0);
            let w = h * 16.0 / 9.0;
            self.pause_hud_preview(b, d, (x + d.d(32.0 + (372.0 - w) * 0.5), y + d.d(top), d.d(w)), lit, shown);
            return;
        }
        if let PauseVal::Device(v) = &row.val {
            self.device_info(b, d, v, rule);
            return;
        }
        let heading = if matches!(row.val, PauseVal::Bind(_)) { "BOUND TO" } else { "VALUE" };
        b.font_text(HudFont::GlassMed, heading, x + d.d(20.0), d.cap_top(HudFont::GlassMed, 11.0, y + d.d(rule + 10.0), None), &cap);
        let (vx, vy) = (x + d.d(20.0), y + d.d(rule + 32.0));
        match &row.val {
            PauseVal::Choice(list, cur) => {
                let (mut cx, mut cy) = (0.0, 0.0);
                for (k, text) in list.iter().enumerate() {
                    let w = self.chip_width(b, d, text);
                    if cx > 0.0 && cx + w > d.d(396.0) {
                        (cx, cy) = (0.0, cy + d.d(line_h(HudFont::Glass, 15.0) + 10.0 + 8.0));
                    }
                    self.draw_chip(b, d, text, (vx + cx, vy + cy), k == *cur, va);
                    cx += w + d.d(8.0);
                }
            }
            PauseVal::Switch(on) => {
                let w = self.chip_width(b, d, "OFF");
                self.draw_chip(b, d, "OFF", (vx, vy), !on, va);
                self.draw_chip(b, d, "ON", (vx + w + d.d(8.0), vy), *on, va);
                // #760 `note`: a caption line 14 design px under the chips
                if let Some(text) = &note {
                    let ny = vy + d.d(line_h(HudFont::Glass, 15.0) + 10.0 + 14.0);
                    b.font_text(HudFont::GlassMed, text, vx, d.cap_top(HudFont::GlassMed, 11.0, ny, None), &cap);
                }
            }
            PauseVal::Slider(_, text) => {
                b.font_text(HudFont::Glass, text, vx, d.cap_top(HudFont::Glass, 40.0, vy, Some(44.0)), &d.font(HudFont::Glass, 40.0, 1.0, with_a(WHITE, va)));
            }
            // a dropdown (#717): the value set, as large as a slider's; the list is in the field's
            PauseVal::Drop { list, cur, .. } => {
                let text = list.get(*cur).map_or(String::new(), |t| t.to_uppercase());
                b.font_text(HudFont::Glass, &text, vx, d.cap_top(HudFont::Glass, 40.0, vy, Some(44.0)), &d.font(HudFont::Glass, 40.0, 1.0, with_a(WHITE, va)));
            }
            PauseVal::Text { .. } | PauseVal::Swatch { .. } | PauseVal::Device(_) | PauseVal::Action(_) => {}
            PauseVal::Bind(caps) => {
                let h = d.d(30.0);
                let mid = vy + h * 0.5;
                let (kw, pw) = (self.cap_width(b, d, &caps.key, h, caps.waiting), self.cap_width(b, d, &caps.pad, h, caps.waiting));
                let mut cx = vx;
                let caps_shown = [("KEY", &caps.key, kw, false, 1.0), ("PAD", &caps.pad, pw, true, if caps.pad_dim { 0.35 } else { 1.0 })];
                for (label, cap, w, pill, a) in caps_shown.into_iter().zip([caps.show.0, caps.show.1]).filter(|x| x.1).map(|x| x.0) {
                    let lw = b.font_width(HudFont::GlassMed, label, &cap_style(d));
                    b.font_text(HudFont::GlassMed, label, cx, d.cap_top(HudFont::GlassMed, 11.0, mid - d.d(7.0), Some(14.0)), &cap_style(d));
                    cx += lw + d.d(12.0);
                    self.draw_cap(b, d, cap, (cx, mid, w, h), pill, caps.waiting, a, false);
                    cx += w + d.d(22.0);
                }
                if caps.waiting {
                    let st = d.font(HudFont::Glass, 15.0, 1.0, hex(G_ORANGE, 0.55 + 0.45 * pulse));
                    b.font_text(HudFont::Glass, caps.prompt, vx, d.cap_top(HudFont::Glass, 15.0, vy + d.d(46.0), None), &st);
                }
            }
        }
    }

    /// REMASTER (#717) `.whyoff` at `(x, top)` (the card's left, canvas px): an orange box across the card's text column
    /// with the alert icon, DISABLED and the reason under it. Returns its height in design px.
    fn why_box(&self, b: &mut Batch, d: Glass, (x, top): (f32, f32), why: &str) -> f32 {
        // 1 px border, 7 / 10 px padding, the 18 px icon, a 10 px gap, 18 px lines of 14 px text
        let st = d.font(HudFont::GlassMed, 14.0, 0.5, hex(G_TEXT, 1.0));
        let lines = wrap_text(b, HudFont::GlassMed, &st, why, d.d(396.0 - 2.0 - 20.0 - 18.0 - 10.0));
        let h = 2.0 + 14.0 + 18.0 * (1 + lines.len()) as f32;
        let r = vec::rounded_rect(x + d.d(20.0), top, d.d(396.0), d.d(h), d.d(8.0));
        let mut m = Mesh::default();
        m.fill(&r, hex(G_ORANGE, 0.10), d.px);
        m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 0.6), d.px);
        b.mesh(&m);
        let (ty, tx) = (top + d.d(8.0), x + d.d(59.0));
        Self::glass_icon(b, ui_font::icon::ALERT, x + d.d(31.0), ty, d.d(18.0), hex(G_ORANGE, 1.0));
        b.font_text(HudFont::Glass, "DISABLED", tx, d.cap_top(HudFont::Glass, 14.0, ty, Some(18.0)), &d.font(HudFont::Glass, 14.0, 1.5, hex(G_ORANGE, 1.0)));
        for (k, line) in lines.iter().enumerate() {
            b.font_text(HudFont::GlassMed, line, tx, d.cap_top(HudFont::GlassMed, 14.0, ty + d.d(18.0 * (k + 1) as f32), Some(18.0)), &st);
        }
        h
    }

    /// Which pieces of the race screen the HUD shows with these settings, in `THUMB` order.
    fn hud_pieces_shown(&self) -> [bool; 16] {
        let s = &self.settings;
        let h = s.hud.shown(s.info_detail);
        let on = |e| self.race.as_ref().is_none_or(|r| crate::hud::elem_shown(self, r, e)) && s.view.modern_hud();
        [h.cluster, h.clocks[0], h.clocks[1], h.clocks[2], h.lap, h.pos, map_row(s) > 0, h.proximity && s.view.modern_hud(), s.name_plates > 0, s.checkpoint_info > 0 && s.checkpoint_delay > 0 || s.hud.live_gaps && s.checkpoint_info > 0 && s.view.modern_hud(), s.hud.lap_delay > 0 && s.view.modern_hud(), on(HudElem::Countdown), on(HudElem::WrongWay), on(HudElem::ModeTags), on(HudElem::Chat), on(HudElem::Perf)]
    }

    /// `hudPreviewHTML`: a thumbnail of the race screen in the window's shape, at most `w` canvas px wide at (x, y), with
    /// a box per HUD piece where the player's layout puts it (#542 phase 3): orange when `lit` names it (the selected
    /// row changes it), solid when shown, dashed when hidden.
    fn pause_hud_preview(&self, b: &mut Batch, d: Glass, (x, y, w): (f32, f32, f32), lit: &[usize], shown: [bool; 16]) {
        let (slot_h, u) = (w * 9.0 / 16.0, w / 1280.0);
        // the window's shape (#703: `layout_boxes` puts a 16:9 HUD box in its middle)
        let cw = Canvas::hud(self.view_size).w;
        let aspect = (cw / 480.0).max(0.5);
        let (fw, fh) = if aspect >= 16.0 / 9.0 { (w, w / aspect) } else { (slot_h * aspect, slot_h) };
        let (fx, fy) = (x + (w - fw) * 0.5, y + (slot_h - fh) * 0.5);
        let mut m = Mesh::default();
        let frame = vec::rounded_rect(fx, fy, fw, fh, d.d(8.0));
        m.fill(&frame, [4.0 / 255.0, 9.0 / 255.0, 18.0 / 255.0, 0.55], d.px);
        m.stroke(&frame, true, d.w(1.0), Ends::Round, [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.3], d.px);
        b.mesh(&m);
        let Some(boxes) = self.race.as_ref().map(|r| crate::hud::layout_boxes(self, r, cw)) else { return };
        let (kx, ky) = (fw / cw, fh / 480.0);
        for (k, &(e, sub, label)) in THUMB.iter().enumerate() {
            let rc = boxes[e as usize];
            let rc = [rc[0] + rc[2] * sub[0], rc[1] + rc[3] * sub[1], rc[2] * sub[2], rc[3] * sub[3]];
            if rc[2] < 1.0 || rc[3] < 1.0 {
                continue;
            }
            let (hot, on) = (lit.contains(&k), shown[k]);
            let (rx, ry, rw, rh) = (fx + rc[0] * kx, fy + rc[1] * ky, rc[2] * kx, rc[3] * ky);
            let r = vec::rounded_rect(rx, ry, rw, rh, d.d(4.0));
            let mut m = Mesh::default();
            if hot {
                m.halo(&r, d.d(10.0), hex(0xff9a3c, 0.5));
                m.fill(&r, hex(0xff9a3c, 0.16), d.px);
            } else if on {
                m.fill(&r, [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.10], d.px);
            }
            let edge = if hot { hex(G_ORANGE, 1.0) } else { [190.0 / 255.0, 230.0 / 255.0, 1.0, if on { 0.55 } else { 0.25 }] };
            if on {
                m.stroke(&r, true, d.w(1.0), Ends::Round, edge, d.px);
            } else {
                let (dash, gap) = (d.d(3.0), d.d(2.0));
                for (a, z) in [([rx, ry], [rx + rw, ry]), ([rx + rw, ry], [rx + rw, ry + rh]), ([rx + rw, ry + rh], [rx, ry + rh]), ([rx, ry + rh], [rx, ry])] {
                    m.dashed(a, z, dash, gap, d.w(1.0), edge, d.px);
                }
            }
            b.mesh(&m);
            let size = (11.0 * u * 2.0 / d.d(1.0)).max(8.0);
            let col = if hot { hex(G_ORANGE, 1.0) } else if on { hex(G_TEXT, 1.0) } else { [191.0 / 255.0, 227.0 / 255.0, 243.0 / 255.0, 0.35] };
            let st = d.font(HudFont::Glass, size, 1.0, col);
            let tw = b.font_width(HudFont::Glass, label, &st) - st.tracking;
            b.font_text(HudFont::Glass, label, rx + (rw - tw) * 0.5, d.cap_top(HudFont::Glass, size, ry + (rh - d.d(size)) * 0.5, None), &st);
        }
    }

    /// `.vchip`'s width (canvas px): the text and the padding and border round it.
    fn chip_width(&self, b: &Batch, d: Glass, text: &str) -> f32 {
        b.font_width(HudFont::Glass, &text.to_uppercase(), &d.font(HudFont::Glass, 15.0, 1.0, WHITE)) + d.d(22.0)
    }

    /// A value chip at its top left; the current one lit sector-1 blue; all of it at opacity `a`.
    fn draw_chip(&self, b: &mut Batch, d: Glass, text: &str, (x, y): (f32, f32), on: bool, a: f32) {
        let (w, h) = (self.chip_width(b, d, text), d.d(line_h(HudFont::Glass, 15.0) + 10.0));
        let r = vec::rounded_rect(x, y, w, h, d.d(7.0));
        let mut m = Mesh::default();
        if on {
            m.halo(&r, d.d(10.0), hex(0x50aaff, 0.35 * a));
            m.fill(&r, hex(0x8fd0ff, 0.14 * a), d.px);
        }
        m.stroke(&r, true, d.w(1.0), Ends::Round, if on { hex(0x8fd0ff, 0.8 * a) } else { hex(G_LINE, 0.18 * a) }, d.px);
        b.mesh(&m);
        let st = d.font(HudFont::Glass, 15.0, 1.0, hex(if on { 0xffffff } else { G_DIM }, a));
        b.font_text(HudFont::Glass, &text.to_uppercase(), x + d.d(11.0), d.cap_top(HudFont::Glass, 15.0, y + d.d(5.0), None), &st);
    }

    /// `glass_hints` with each glyph's own device (a Cancel hint shows Esc and the pad's Start).
    pub(super) fn glass_hints_dev(b: &mut Batch, d: Glass, items: &[(&[(Device, usize)], &str)], top: f32) {
        let st = d.font(HudFont::Glass, 23.0, 1.0, hex(0xa9d3e6, 1.0));
        let ty = d.cap_top(HudFont::Glass, 23.0, d.y(top), None);
        let glyph = |(device, kind): (Device, usize)| {
            let (c, tint) = Self::glyph_for(device, kind);
            (c.to_string(), FontStyle::new(d.d(15.0), tint))
        };
        let widths: Vec<f32> = items
            .iter()
            .map(|(kinds, label)| {
                let g: f32 = kinds.iter().map(|&k| { let (c, gs) = glyph(k); b.font_width(HudFont::Glyphs, &c, &gs) + d.d(3.0) }).sum();
                g - d.d(3.0) + d.d(7.0) + b.font_width(HudFont::Glass, label, &st) - st.tracking
            })
            .collect();
        let total = widths.iter().sum::<f32>() + d.d(28.0) * (items.len() - 1) as f32;
        let mut x = d.x(640.0) - total * 0.5;
        for ((kinds, label), w) in items.iter().zip(widths) {
            let x0 = x;
            for (n, &k) in kinds.iter().enumerate() {
                let (c, gs) = glyph(k);
                if n > 0 {
                    x += d.d(3.0);
                }
                x += b.font_text(HudFont::Glyphs, &c, x, ty + st.size * 0.5 - gs.size * 0.5, &gs);
            }
            b.font_text(HudFont::Glass, label, x + d.d(7.0), ty, &st);
            x = x0 + w + d.d(28.0);
        }
    }
}

/// `text` cut to `max_w` canvas px: its head (with `..`) or, while typed into, its tail.
fn fit_text(b: &Batch, f: HudFont, st: &FontStyle, text: &str, max_w: f32, tail: bool) -> String {
    let width = |s: &str| b.font_width(f, s, st) - st.tracking;
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for n in (0..chars.len()).rev() {
        let s: String = if tail { chars[chars.len() - n..].iter().collect() } else { chars[..n].iter().chain(['.', '.'].iter()).collect() };
        if width(&s) <= max_w {
            return s;
        }
    }
    String::new()
}

/// The font px (design) of a drawn cap `h` canvas px high: 12 in a row (22), 15 in the info card (30).
fn cap_font(d: Glass, h: f32) -> f32 {
    if h > d.d(26.0) { 15.0 } else { 12.0 }
}

/// The pieces of the HUD tab's thumbnail, in the order `GfxRow::hud_lit` and `Game::hud_pieces_shown` use (LAP before
/// POS, though POSITION sits above LAP on screen): the Race line piece whose box it is (`hud::layout_boxes`), the part
/// of that box as fractions x, y, width, height, and the label. The stack's rows are parts of the stack's box [APPROX:
/// the fractions of the phase 3 table's old 236 x 248 area; the rows close up in the real HUD when one is hidden, the
/// thumbnail keeps their places]. The arrows and the names are 3D / world labels: their boxes are where they usually are.
const THUMB: [(HudElem, [f32; 4], &str); 16] = [
    (HudElem::Cluster, [0.0, 0.0, 1.0, 1.0], "SPEED"),
    (HudElem::Stack, [0.0, 0.0, 1.0, 38.0 / 248.0], "TOTAL"),
    (HudElem::Stack, [0.0, 42.0 / 248.0, 1.0, 38.0 / 248.0], "LAP TIME"),
    (HudElem::Stack, [0.0, 84.0 / 248.0, 1.0, 38.0 / 248.0], "BEST"),
    (HudElem::Stack, [116.0 / 236.0, 194.0 / 248.0, 120.0 / 236.0, 54.0 / 248.0], "LAP"),
    (HudElem::Stack, [116.0 / 236.0, 132.0 / 248.0, 120.0 / 236.0, 54.0 / 248.0], "POS"),
    (HudElem::Map, [0.0, 0.0, 1.0, 1.0], "MAP"),
    (HudElem::Proximity, [0.0, 0.0, 1.0, 1.0], "ARROWS"),
    (HudElem::Plates, [0.0, 0.0, 1.0, 1.0], "NAMES"),
    (HudElem::Splits, [0.0, 0.0, 1.0, 1.0], "SPLITS"),
    (HudElem::Messages, [0.0, 0.0, 1.0, 1.0], "LAP TIMES"),
    (HudElem::Countdown, [0.0, 0.0, 1.0, 1.0], "COUNTDOWN"),
    (HudElem::WrongWay, [0.0, 0.0, 1.0, 1.0], "WRONG WAY"),
    (HudElem::ModeTags, [0.0, 0.0, 1.0, 1.0], "TAGS"),
    (HudElem::Chat, [0.0, 0.0, 1.0, 1.0], "CHAT"),
    (HudElem::Perf, [0.0, 0.0, 1.0, 1.0], "FPS"),
];

/// The 11 px caption style (`.cap`).
fn cap_style(d: Glass) -> FontStyle {
    d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_list_starts_at_the_top() {
        assert_eq!(rows_first(&[ROW_H; 9], 8, LIST_H), 0);
    }

    #[test]
    fn long_list_centres_the_selection_and_ends_full() {
        let h = [ROW_H; 15];
        // the first rows need no scrolling
        assert_eq!(rows_first(&h, 0, LIST_H), 0);
        assert_eq!(rows_first(&h, 4, LIST_H), 0);
        // in the middle the selected row is about centred
        assert_eq!(rows_first(&h, 7, LIST_H), 3);
        // the end: 9 whole rows fit, so the window stops at row 6
        assert_eq!(rows_first(&h, 14, LIST_H), 6);
    }

    #[test]
    fn captions_count_in_the_window() {
        let mut h = vec![ROW_H; 11];
        h.extend([HEAD_H, ROW_H, HEAD_H, ROW_H, ROW_H, ROW_H]);
        let first = rows_first(&h, h.len() - 1, LIST_H);
        // the window from `first` reaches the end
        assert!(h[first..].iter().sum::<f32>() <= LIST_H);
        assert!(first > 0 && h[first - 1..].iter().sum::<f32>() > LIST_H);
    }

    #[test]
    fn selection_is_always_in_the_window() {
        let mut h = vec![HEAD_H];
        h.extend([ROW_H; 13]);
        h.push(HEAD_H);
        h.extend([ROW_H; 14]);
        for sel in 0..h.len() {
            let first = rows_first(&h, sel, LIST_H);
            assert!(first <= sel, "first {first} past the selection {sel}");
            assert!(h[first..=sel].iter().sum::<f32>() <= LIST_H, "selection {sel} below the window");
        }
    }
}
