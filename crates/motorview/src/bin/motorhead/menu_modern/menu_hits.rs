//! REMASTER point-and-click in the Glass menus (#557). Each widget records where it can be clicked while it is drawn
//! (immediate-mode hit regions, as egui does): drawing is `&self` and many places are only known there (text-width
//! layouts), so the regions go into a per-thread list that the window-size render fills and a left click reads.
//! A click replays what the keyboard does (`Game::key`): the row's selection, then Enter or an arrow, a tab's
//! PageUp / PageDown, a hint's key. Sounds, saves and the screens' own rules stay the keys' [design choice].
//! Keyboard and pad input is untouched; the Classic menus keep a click as Enter (`menu_mouse`).

use super::*;
use std::cell::RefCell;

/// What a row does on a click (after it is selected).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RowAct {
    /// select only (a choice row's body: the arrows step it)
    Select,
    /// select, then Enter (a switch, a text field, a binding, a button)
    Enter,
    /// select, then this key (a choice row's arrows)
    Key(KeyCode),
    /// a card of a list: the first click selects it, a click on the selected one opens it (Enter)
    Open,
}

/// Row numbers from here on are a screen's second column: Multi's session list (`BASE + session`), the room's chat
/// (`BASE`), the Remove requester's buttons (`BASE + 1` REMOVE, `BASE + 2` CANCEL).
pub(super) const BASE: usize = 1000;

/// One clickable region's action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MenuAct {
    /// a hint or a shoulder cap: its key
    Key(KeyCode),
    /// a tab of the tab bar, as drawn (left to right)
    Tab(usize),
    /// row `i` of the screen's list (the field `Game::menu_focus` sets)
    Row { i: usize, act: RowAct },
    /// a slider's track of row `i`: `f` its value now (0..1) between canvas x `t0` and `t1`
    Slider { i: usize, f: f32, t0: f32, t1: f32 },
    /// chip `i` of the screen's chip row (a subtab, the palette's finish tabs, a mode chip): the keys step to it
    Chip(usize),
    /// cell `i` of the Livery palette's grid
    Cell(usize),
    /// key `i` of the pad keyboard sheet (a click types it)
    Osk(usize),
    /// requester button `i` while `sel` is the chosen one
    Button { i: usize, sel: usize },
    /// a requester's scrim: nothing under it takes the click
    Block,
    /// value `i` of the open dropdown's list (#717): picks it
    DropOpt(usize),
    /// the open dropdown's scrim over the whole screen: a click anywhere else closes the list
    DropClose,
}

#[derive(Default)]
struct Rec {
    on: bool,
    hits: Vec<(MenuAct, [f32; 4])>,
}

thread_local! {
    static REC: RefCell<Rec> = RefCell::default();
}

/// Start a render: `on` = the window's own picture of a Glass menu (a render at another size, a headless capture
/// or the race keeps the last window's regions).
pub(crate) fn begin(on: bool) {
    REC.with(|r| {
        let mut r = r.borrow_mut();
        if on {
            r.hits.clear();
        }
        r.on = on;
    });
}

/// Record a clickable region (canvas px: x, y, w, h); later regions lie over earlier ones.
pub(crate) fn hit(act: MenuAct, rect: [f32; 4]) {
    REC.with(|r| {
        let mut r = r.borrow_mut();
        if r.on && rect[2] > 0.0 && rect[3] > 0.0 {
            r.hits.push((act, rect));
        }
    });
}

/// One recorded region: its action and its rect (canvas px).
pub(crate) type Hit = (MenuAct, [f32; 4]);

/// Whether this render records regions (part of a cached run's key: `ui_runs`).
pub(crate) fn recording() -> bool {
    REC.with(|r| r.borrow().on)
}

/// Where the list stands now (`since` takes what was recorded after it).
pub(crate) fn mark() -> usize {
    REC.with(|r| r.borrow().hits.len())
}

/// The regions recorded since `mark` (a cached run keeps them, #571 phase 4).
pub(crate) fn since(mark: usize) -> Vec<Hit> {
    REC.with(|r| r.borrow().hits.get(mark..).map_or_else(Vec::new, <[Hit]>::to_vec))
}

/// Record regions kept by a cached run again, at the point the run is drawn (the order decides which lies on top).
pub(crate) fn replay(hits: &[Hit]) {
    REC.with(|r| {
        let mut r = r.borrow_mut();
        if r.on {
            r.hits.extend_from_slice(hits);
        }
    });
}

/// Every region of the last recorded render (the UI check, `--ui-check`).
pub(crate) fn snapshot() -> Vec<Hit> {
    REC.with(|r| r.borrow().hits.clone())
}

fn inside(r: &[f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// The top region under `p` (canvas px).
pub(crate) fn find(p: [f32; 2]) -> Option<MenuAct> {
    REC.with(|r| r.borrow().hits.iter().rev().find(|(_, rect)| inside(rect, p)).map(|(a, _)| *a))
}

/// The slider of row `i` as last drawn.
fn slider(i: usize) -> Option<(f32, f32, f32)> {
    REC.with(|r| {
        r.borrow().hits.iter().rev().find_map(|(a, _)| match *a {
            MenuAct::Slider { i: j, f, t0, t1 } if j == i => Some((f, t0, t1)),
            _ => None,
        })
    })
}

/// The key of a hint glyph (`glyph_for` kinds); `None` for a glyph that is no single key (typing hints).
pub(crate) fn hint_key(kind: usize) -> Option<KeyCode> {
    Some(match kind {
        0 => KeyCode::ArrowLeft,
        1 => KeyCode::ArrowRight,
        2 => KeyCode::Enter,
        3 | 8 => KeyCode::Escape,
        4 => KeyCode::PageUp,
        5 => KeyCode::PageDown,
        6 => KeyCode::F5,
        7 => KeyCode::F6,
        9 => KeyCode::ArrowUp,
        10 => KeyCode::ArrowDown,
        13 => KeyCode::KeyX,
        14 => KeyCode::F7,
        15 => KeyCode::F8,
        16 => KeyCode::Delete,
        17 => KeyCode::KeyF,
        multi_room_draw::KIND_T => KeyCode::KeyT,
        multi_room_draw::KIND_K => KeyCode::KeyK,
        weekly_draw::KIND_R => KeyCode::KeyR,
        _ => return None,
    })
}

/// A slider being set by the mouse: the row, where it goes (0..1: the pointer while the button is held, then where it
/// was let go), the value before the last key and its direction, the value one key step moves it (learnt from the
/// first step) and the direction that hit an end of the scale.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slide {
    i: usize,
    target: f32,
    last: Option<(f32, bool)>,
    step: Option<f32>,
    stuck: Option<bool>,
}

/// A design-px rect (x, y, w, h) on the canvas.
pub(super) fn design(d: Glass, (x, y, w, h): (f32, f32, f32, f32)) -> [f32; 4] {
    [d.x(x), d.y(y), d.d(w), d.d(h)]
}

/// The rect of a tab cell of `glass_tabbar_with` with `n` tabs (canvas px): equal cells over the 1044 design px
/// between the shoulder caps, the bar's full height.
pub(super) fn tab_cell(d: Glass, n: usize, i: usize) -> [f32; 4] {
    let (x0, cell) = (d.x(62.0 + 56.0), d.d(1044.0 / n.max(1) as f32));
    [x0 + cell * i as f32, d.y(160.0), cell, d.d(52.0)]
}

impl Game {
    /// Whether a left click is a point-and-click on this screen (the Glass menus, the Glass pause menu).
    pub(crate) fn pointer_menu(&self) -> bool {
        self.settings.view.modern_menu() && !matches!(self.screen, Screen::Race | Screen::Loading | Screen::HudEdit | Screen::Intro | Screen::LeagueMovie)
    }

    /// Whether every widget of the screen (or the requester over it) takes a click, so a click on nothing does nothing.
    fn menu_full(&self) -> bool {
        if self.asking() {
            return true;
        }
        match self.screen {
            s if PAUSE_TAB_SCREENS.contains(&s) => true,
            Screen::Graphics | Screen::Controls | Screen::AiOptions | Screen::Sound | Screen::Personal | Screen::Multi => true,
            Screen::Replays | Screen::Rankings | Screen::LeagueLoad | Screen::Results | Screen::LeagueResults | Screen::Analysis => true,
            // the dials, Track, Car and the League standings (#557 phase 3); Credits and Statistics are one page that a click closes
            Screen::Main | Screen::Single | Screen::Options | Screen::League | Screen::LeagueTable | Screen::Track | Screen::Car => true,
            _ => false,
        }
    }

    /// The tab of the screen's tab bar as drawn (left to right), when it has one.
    fn menu_tab(&self) -> Option<usize> {
        Some(match self.screen {
            s if PAUSE_TAB_SCREENS.contains(&s) => PAUSE_TAB_SCREENS.iter().position(|t| *t == s)?,
            Screen::Personal => self.personal_tab,
            Screen::Multi if self.in_weekly() => self.multi.weekly.tab,
            Screen::Multi => self.multi.tab,
            Screen::Sound => self.sound_page,
            Screen::Rankings => self.rank.kind,
            Screen::Results => self.results_tab_index(),
            Screen::LeagueTable => 3usize.checked_sub(self.league_div)?,
            _ => return None,
        })
    }

    /// The window's left button went down over a Glass menu: act on the region under the pointer.
    pub(crate) fn menu_click(&mut self) {
        // no click while a screen slides out, as for the keys (0x46284c)
        if self.leave.is_some() {
            return;
        }
        let act = self.pointer.and_then(|(p, _)| find(p));
        // the pad keyboard sheet: a key types itself; the scrim under it takes the rest
        if self.osk.is_some() {
            if let Some(MenuAct::Osk(k)) = act {
                self.osk_click(k);
            }
            return;
        }
        if self.editing.is_some() {
            match act {
                Some(MenuAct::Key(k)) => self.key(k),
                Some(MenuAct::Block) => {}
                // a click in the field being typed into does nothing; anywhere else keeps the text, as in any form
                Some(MenuAct::Row { i, act: RowAct::Enter }) if self.menu_row() == Some(i) => {}
                _ => self.key(KeyCode::Enter),
            }
            return;
        }
        let Some(act) = act.filter(|a| *a != MenuAct::Block) else {
            // nothing there: an open palette keeps its colour (as a click outside a pop-up closes it); Credits and Statistics
            // (a page with nothing to point at) keep a click as Enter, which leaves them
            if !self.menu_full() || (self.screen == Screen::Personal && self.paint_pick.is_some()) {
                self.key(KeyCode::Enter);
            }
            return;
        };
        match act {
            MenuAct::Key(k) => self.key(k),
            MenuAct::Tab(i) => self.menu_tab_to(i),
            MenuAct::Row { i, act } => {
                let was = self.menu_row() == Some(i);
                self.menu_focus(i);
                match act {
                    RowAct::Select => {}
                    RowAct::Enter => self.key(KeyCode::Enter),
                    RowAct::Key(k) => self.key(k),
                    RowAct::Open if was => self.key(KeyCode::Enter),
                    RowAct::Open => {}
                }
            }
            MenuAct::Chip(i) => self.menu_chip_to(i),
            // the open dropdown (#717): its keys move the cursor to the value, Enter picks it; Esc closes it
            MenuAct::DropOpt(i) => {
                if let Some(e) = &mut self.gfx {
                    e.drop = Some(i);
                }
                self.key(KeyCode::Enter);
            }
            MenuAct::DropClose => self.key(KeyCode::Escape),
            MenuAct::Cell(i) => self.palette_click(i),
            MenuAct::Slider { i, t0, t1, .. } => {
                self.menu_focus(i);
                // `update` steps it from the next frame on (the regions hold the value the last render drew)
                let target = self.pointer.map_or(0.0, |(p, _)| ((p[0] - t0) / (t1 - t0).max(1e-3)).clamp(0.0, 1.0));
                self.mouse_slide = Some(Slide { i, target, last: None, step: None, stuck: None });
            }
            MenuAct::Button { i, sel } => {
                // the requesters' arrows move the chosen button (two buttons: either arrow swaps them)
                let k = if i > sel { KeyCode::ArrowRight } else { KeyCode::ArrowLeft };
                for _ in 0..i.abs_diff(sel) {
                    self.key(k);
                }
                self.key(KeyCode::Enter);
            }
            MenuAct::Block | MenuAct::Osk(_) => {}
        }
    }

    /// Step the tab bar to tab `i` with the screen's own PageUp / PageDown, one sound for the whole move.
    fn menu_tab_to(&mut self, i: usize) {
        // Personal's open palette holds PageUp / PageDown (the finish): keep the colour first, as Enter does
        if self.screen == Screen::Personal && self.paint_pick.is_some() && self.menu_tab() != Some(i) {
            self.key(KeyCode::Enter);
        }
        self.menu_step_to(i, &Self::menu_tab, (KeyCode::PageUp, KeyCode::PageDown));
    }

    /// The chip row of the screen as drawn (a subtab list, the palette's finish tabs, the mode chips): the lit chip and
    /// the keys that step to a lower / a higher one.
    fn menu_chip(&self) -> Option<(usize, KeyCode, KeyCode)> {
        match self.screen {
            Screen::Personal if self.paint_pick.is_some() => Some((self.palette_finish()?, KeyCode::PageUp, KeyCode::PageDown)),
            Screen::Personal if self.personal_tab == 4 => Some((usize::from(self.records_cars), KeyCode::ArrowLeft, KeyCode::ArrowRight)),
            Screen::Replays => Some((self.ghost_mode, KeyCode::ArrowLeft, KeyCode::ArrowRight)),
            // the Graphics sub-page bar (#717), the main menu's screen and the pause tab
            Screen::Graphics | Screen::PauseGfx => Some((self.gfx_page, KeyCode::F7, KeyCode::F8)),
            // the Sound device row's list of outputs
            Screen::Sound if self.sound_page == SOUND_VOLUME && self.sel == SOUND_DEVICE_ROW => Some((self.sound_device_choice()?, KeyCode::ArrowLeft, KeyCode::ArrowRight)),
            _ => None,
        }
    }

    /// Step the chip row to chip `i` with the screen's own keys.
    fn menu_chip_to(&mut self, i: usize) {
        let Some((_, back, fwd)) = self.menu_chip() else { return };
        self.menu_step_to(i, &|g: &Game| g.menu_chip().map(|c| c.0), (back, fwd));
    }

    /// Press `back` / `fwd` until `at` reads `i`, one sound for the whole move. Up to the widest bar (6 tabs) in either
    /// direction; a list drawn backwards (the League standings) turns the keys round when a step moves the wrong way.
    fn menu_step_to(&mut self, i: usize, at: &dyn Fn(&Game) -> Option<usize>, (back, fwd): (KeyCode, KeyCode)) {
        let sounds = self.sfx.len();
        let mut keys = (fwd, back);
        for _ in 0..12 {
            let Some(now) = at(self) else { break };
            if now == i {
                break;
            }
            self.key(if i > now { keys.0 } else { keys.1 });
            match at(self) {
                Some(t) if t == now => break,
                Some(t) if (t > now) != (i > now) => keys = (keys.1, keys.0),
                _ => {}
            }
        }
        self.sfx.truncate(sounds + 1);
    }

    /// The selected row of the list the screen shows (the field `menu_focus` sets); rows from `BASE` on are the screen's
    /// second column.
    fn menu_row(&self) -> Option<usize> {
        let m = &self.multi;
        Some(match self.screen {
            Screen::Multi => match &m.modal {
                multi::Modal::Create(s) => *s,
                // #621: the saved servers' requesters
                multi::Modal::Server { sel, .. } | multi::Modal::Forget { sel, .. } => *sel,
                multi::Modal::Remove { sel, button } => if *button == 0 { *sel } else { BASE + button },
                multi::Modal::None if self.in_weekly() => self.weekly_row_of(),
                multi::Modal::None if self.in_room() => if m.room.chat_focus { BASE } else { m.room.sel },
                multi::Modal::None if m.tab == multi::HOST => m.hsel,
                multi::Modal::None if m.tab == multi::DIRECT => m.dsel,
                multi::Modal::None if m.tab == multi::INTERNET => if m.list_focus && m.card_focus { multi::CARD_ROW } else if m.list_focus { BASE + m.list } else { m.isel },
                _ => return None,
            },
            Screen::Sound if self.sound_page == SOUND_SONGS => self.sound_list,
            Screen::Rankings => if self.rank.kind == RANK_LEAGUE { self.rank.division } else { self.rank.track },
            Screen::Analysis => self.analysis.picker.unwrap_or(self.analysis.side.min(1)),
            _ => self.sel,
        })
    }

    /// Select row `i` of the screen's list without acting on it; the cursor sound when it moves.
    pub(crate) fn menu_focus(&mut self, i: usize) {
        let Some(now) = self.menu_row() else { return };
        if now == i {
            return;
        }
        match self.screen {
            Screen::Multi if self.in_weekly() && matches!(self.multi.modal, multi::Modal::None) => self.weekly_focus_row(i),
            Screen::Multi => {
                let (room, tab) = (self.in_room(), self.multi.tab);
                let m = &mut self.multi;
                match &mut m.modal {
                    multi::Modal::Create(s) => *s = i,
                    multi::Modal::Server { sel, .. } | multi::Modal::Forget { sel, .. } => *sel = i,
                    multi::Modal::Remove { sel, button } => (*sel, *button) = if i < BASE { (i, 0) } else { (*sel, i - BASE) },
                    multi::Modal::None if room => (m.room.chat_focus, m.room.sel) = (i >= BASE, if i >= BASE { m.room.sel } else { i }),
                    multi::Modal::None if tab == multi::HOST => m.hsel = i,
                    multi::Modal::None if tab == multi::DIRECT => m.dsel = i,
                    multi::Modal::None if tab == multi::INTERNET => if i == multi::CARD_ROW { (m.list_focus, m.card_focus) = (true, true) } else if i >= BASE { (m.list_focus, m.card_focus, m.list) = (true, false, i - BASE) } else { (m.list_focus, m.card_focus, m.isel) = (false, false, i) },
                    _ => {}
                }
            }
            // another row than the car's selector drops the previous car's gauges, as any key but Left / Right does
            Screen::Car => {
                self.sel = i;
                self.prev_car = None;
            }
            // moving off a held Restart / Exit drops the hold, as the arrows do
            Screen::Pause => {
                self.sel = i;
                self.pause_hold.clear();
            }
            // another song stops the preview
            Screen::Sound if self.sound_page == SOUND_SONGS => {
                self.sound_list = i;
                self.sound_stop_preview();
            }
            Screen::Rankings => {
                if self.rank.kind == RANK_LEAGUE {
                    self.rank.division = i;
                } else {
                    self.rank.track = i;
                }
                self.load_rank_table();
            }
            Screen::Analysis => match &mut self.analysis.picker {
                Some(p) => *p = i,
                None => self.analysis.side = i.min(1),
            },
            _ => self.sel = i,
        }
        self.sfx.push(Sfx::Menu(if i > now { ev::CURSOR_DOWN } else { ev::CURSOR_UP }));
    }

    /// Each frame after a click on a slider: step it with the arrows towards the pointer (where the button was let go,
    /// once it is), one key a frame, until it is within half a step (the step is learnt from the value's first move) or
    /// at the end of its scale.
    pub(crate) fn menu_slide(&mut self) {
        let Some(mut s) = self.mouse_slide else { return };
        let ok = self.pointer_menu() && self.editing.is_none() && self.capture.is_none() && self.menu_row() == Some(s.i);
        let Some((f, t0, t1)) = slider(s.i).filter(|_| ok) else {
            self.mouse_slide = None;
            return;
        };
        if let (true, Some((p, _))) = (self.controls.mouse_down(0), self.pointer) {
            s.target = ((p[0] - t0) / (t1 - t0).max(1e-3)).clamp(0.0, 1.0);
        }
        if let Some((last, dir)) = s.last.take() {
            // the value the last key left (drawn since): its move is the step; no move = the end of the scale
            if (f - last).abs() > 1e-4 {
                s.step.get_or_insert((f - last).abs());
                s.stuck = None;
            } else {
                s.stuck = Some(dir);
            }
        }
        let half = s.step.map_or(1e-3, |st| st * 0.5);
        let right = s.target > f;
        if (s.target - f).abs() > half && s.stuck != Some(right) {
            self.key(if right { KeyCode::ArrowRight } else { KeyCode::ArrowLeft });
            s.last = Some((f, right));
        } else if !self.controls.mouse_down(0) {
            // let go and there: done
            self.mouse_slide = None;
            return;
        }
        self.mouse_slide = Some(s);
    }

    /// Whether a mouse-set slider is still on its way (headless shots run frames until it is not).
    pub fn menu_sliding(&self) -> bool {
        self.mouse_slide.is_some()
    }

    /// Whether the pointer is over a row of a Glass menu's list (a card, a settings row): the wheel then scrolls the list.
    /// Not the selector of Track / Car (item 0): that one is spun, the wheel steps the track or car as before.
    pub(crate) fn menu_wheel_on_row(&self) -> bool {
        let over = self.pointer.filter(|_| self.pointer_menu()).and_then(|(p, _)| find(p));
        matches!(over, Some(MenuAct::Row { i, .. }) if !(i == 0 && matches!(self.screen, Screen::Track | Screen::Car)))
    }

    /// The pointer's shape over a Glass menu: a hand over something that takes a click.
    pub(crate) fn menu_cursor(&self) -> bool {
        self.pointer_menu() && self.pointer.and_then(|(p, _)| find(p)).is_some_and(|a| a != MenuAct::Block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_regions_win_and_off_records_nothing() {
        begin(true);
        hit(MenuAct::Row { i: 0, act: RowAct::Select }, [0.0, 0.0, 100.0, 40.0]);
        hit(MenuAct::Key(KeyCode::ArrowLeft), [0.0, 0.0, 20.0, 40.0]);
        assert_eq!(find([10.0, 10.0]), Some(MenuAct::Key(KeyCode::ArrowLeft)));
        assert_eq!(find([50.0, 10.0]), Some(MenuAct::Row { i: 0, act: RowAct::Select }));
        assert_eq!(find([150.0, 10.0]), None);
        // a render at another size keeps the window's regions
        begin(false);
        hit(MenuAct::Block, [0.0, 0.0, 1000.0, 1000.0]);
        assert_eq!(find([50.0, 10.0]), Some(MenuAct::Row { i: 0, act: RowAct::Select }));
        begin(true);
        assert_eq!(find([50.0, 10.0]), None);
    }

    #[test]
    fn tab_cells_tile_the_bar() {
        let d = Glass::new(&Canvas::hud((1280, 720)), 1.0);
        for n in 2..=6 {
            let a = tab_cell(d, n, 0);
            let z = tab_cell(d, n, n - 1);
            assert!((a[0] - d.x(118.0)).abs() < 1e-3);
            assert!((z[0] + z[2] - d.x(118.0 + 1044.0)).abs() < 1e-3);
        }
    }

    #[test]
    fn hint_keys() {
        assert_eq!(hint_key(3), Some(KeyCode::Escape));
        assert_eq!(hint_key(4), Some(KeyCode::PageUp));
        assert_eq!(hint_key(11), None);
    }
}
