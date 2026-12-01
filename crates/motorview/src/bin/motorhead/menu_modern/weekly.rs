//! REMASTER weekly challenge (#578 phase 6b), the logic: the pinned card of the Internet tab and the weekly room (THIS WEEK,
//! TODAY, LAST WEEK, REPUTATION, the chat, START RUN). `weekly_draw.rs` draws it; the mockup is
//! `reference_materials/ui-overhaul/multi-overhaul/` (`assets/weekly.js`).
//!
//! The weekly room has no `Room` (the server keeps it apart, `daily.rs`): it is a member of `DailyView::roster`, so the page
//! has its own predicate (`in_weekly`) and keys. The card comes from `DailyView::card`, which the server pushes while the
//! player merely browses. Esc leaves the room (`leave_session`), not the page.
//!
//! Deviations from the mockup [design choice]: the tab icons are the icon font's own (it holds a fixed set); the table's page
//! turns with Up / Down past its ends (Q / E and PageUp / PageDown are the tabs'); LAST WEEK does not say the track and car
//! of that week and REPUTATION does not list last season's top 3 (the wire carries neither; `TablePage` has the week number
//! only); the chat says who joined and left from the roster, not who set a time.

use super::multi::*;
use super::multi_room::RoomUi;
use super::*;
use motor_net::proto::{DailyCard, DailySpot, PlayerId, Reason, RosterRow, RunResult, TableKind, TablePage, Weather, TABLE_ROWS};
use motorview::netplay::DailyView;

pub(super) const W_WEEK: usize = 0;
pub(super) const W_TODAY: usize = 1;
pub(super) const W_LAST: usize = 2;
pub(super) const W_REP: usize = 3;
pub(super) const W_TABS: usize = 4;

/// The tab bar: the icon font holds a fixed set of glyphs, so the mockup's sun and calendar are a timer and a list.
pub(super) const W_TAB_NAMES: [(&str, char); W_TABS] = [
    ("THIS WEEK", ui_font::icon::FLAG),
    ("TODAY", ui_font::icon::TIMER),
    ("LAST WEEK", ui_font::icon::LIST_ORDERED),
    ("REPUTATION", ui_font::icon::TROPHY),
];

/// A refusal's wait: a table that was asked for and did not come is asked again after this long (the server drops a
/// request that comes too fast, silently).
const ASK_AGAIN_S: f32 = 1.5;

/// Where the cursor is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Focus {
    /// START RUN
    #[default]
    Start,
    /// LEAVE ROOM
    Leave,
    /// the table's rows
    Table,
    /// the chat card
    Chat,
}

#[derive(Default)]
pub(crate) struct WeeklyUi {
    pub tab: usize,
    pub focus: Focus,
    /// the selected row of the table's page
    pub row: usize,
    /// REPUTATION shows all time, not this season
    pub rep_all: bool,
    /// the page each table is on, by `TableKind as usize`
    pub page: [u16; 5],
    /// the biggest total on page 0 of SEASON and ALL-TIME: the bars' full length
    pub rep_max: [u32; 2],
    /// the leader's time on page 0 of THIS WEEK, TODAY and LAST WEEK: the gaps of the later pages are to it
    pub lead: [Option<u32>; 3],
    /// the table asked for last, and the clock then
    asked: Option<((TableKind, u16), f32)>,
    /// the card's `ends_in_ms` as last heard and the clock then (the time left counts down from it)
    seen: Option<(u32, f32)>,
    /// the members a frame ago, for the chat's JOINED / LEFT lines
    roster: Option<Vec<(PlayerId, String)>>,
    /// `--multi-state weekly*`: the room as a sample, with no connection behind it
    pub demo: Option<DailyView>,
    /// `--multi-state weekly-results`: the run the Results screen shows
    pub demo_run: Option<RunResult>,
    /// the Results screen of a run: THIS WEEK page 0 came (the leader's time is known), the TODAY page being looked through
    pub run_lead: bool,
    pub run_today: u16,
}

impl WeeklyUi {
    /// The table the tab shows.
    pub(super) fn kind(&self) -> TableKind {
        match self.tab {
            W_WEEK => TableKind::Week,
            W_TODAY => TableKind::Today,
            W_LAST => TableKind::LastWeek,
            _ if self.rep_all => TableKind::AllTime,
            _ => TableKind::Season,
        }
    }

    /// The table `want` was asked for less than `ASK_AGAIN_S` ago.
    pub(super) fn asked_at(&self, want: (TableKind, u16), clock: f32) -> bool {
        self.asked.is_some_and(|(a, at)| a == want && clock - at < ASK_AGAIN_S)
    }

    pub(super) fn set_asked(&mut self, want: (TableKind, u16), clock: f32) {
        self.asked = Some((want, clock));
    }

    fn want(&self) -> (TableKind, u16) {
        let k = self.kind();
        (k, self.page[k as usize])
    }
}

/// The time left in the week as the card says it: `2D 9H`, `9H 48M`, `12M` (the mockup's `endsIn`).
pub(super) fn time_left(ms: u64) -> String {
    let m = ms / 60_000;
    let (d, h, mi) = (m / 1440, m / 60 % 24, m % 60);
    if d > 0 {
        format!("{d}D {h}H")
    } else if h > 0 {
        format!("{h}H {mi}M")
    } else if m > 0 {
        format!("{mi}M")
    } else {
        "<1M".to_owned()
    }
}

/// A lap time or its absence: `1:11.433` (`loading::lap_time`).
pub(super) fn lap(ms: Option<u32>) -> String {
    super::loading::lap_time(ms)
}

/// The gap to the leader: `+0.276`, `--` for the leader (or for a time that is not known).
pub(super) fn gap(ms: Option<u32>, lead: Option<u32>) -> String {
    match (ms, lead) {
        (Some(t), Some(l)) if t > l => format!("+{}.{:03}", (t - l) / 1000, (t - l) % 1000),
        _ => "--".to_owned(),
    }
}

/// The tier's number as an index into `TIER_COLOURS`.
pub(super) fn tier_ix(t: u8) -> usize {
    usize::from(t).min(TIER_COLOURS.len() - 1)
}

impl Game {
    /// What the weekly screens read: the sample of `--multi-state weekly*`, else the lobby connection's.
    pub(super) fn weekly_view(&self) -> Option<&DailyView> {
        if let Some(d) = &self.multi.weekly.demo {
            return Some(d);
        }
        self.net.as_ref().filter(|n| n.player.plan().manual).map(|n| n.player.daily())
    }

    /// The card, once the server sent one (no key, the weekly challenge off or no week rolled yet: none).
    pub(super) fn weekly_card(&self) -> Option<&DailyCard> {
        self.weekly_view().and_then(|v| v.card.as_ref())
    }

    /// The player is a member of the weekly room: the page shows it instead of the tab bar.
    pub(crate) fn in_weekly(&self) -> bool {
        self.weekly_view().is_some_and(|v| v.member)
    }

    /// The card's time left in ms now: what the server said, counted down.
    pub(super) fn weekly_ends_in_ms(&self) -> u64 {
        let Some(c) = self.weekly_card() else { return 0 };
        let spent = self.multi.weekly.seen.filter(|(ms, _)| *ms == c.ends_in_ms).map_or(0.0, |(_, at)| (self.clock - at).max(0.0));
        u64::from(c.ends_in_ms).saturating_sub((spent * 1000.0) as u64)
    }

    /// Once a frame on the page (`multi_tick`): the card's clock, the members' arrivals and departures in the chat, the table
    /// the tab shows asked for.
    pub(crate) fn weekly_tick(&mut self) {
        let ends = self.weekly_card().map(|c| c.ends_in_ms);
        let clock = self.clock;
        let ui = &mut self.multi.weekly;
        if let Some(ms) = ends {
            if ui.seen.is_none_or(|(old, _)| old != ms) {
                ui.seen = Some((ms, clock));
            }
        }
        if !self.in_weekly() {
            self.multi.weekly.roster = None;
            return;
        }
        if matches!(self.multi.modal, Modal::Busy(_)) {
            self.multi.modal = Modal::None;
        }
        self.weekly_watch();
        self.weekly_ask();
    }

    /// The chat says who came and who left the room (the first sight of the roster says nothing).
    fn weekly_watch(&mut self) {
        let Some(v) = self.weekly_view() else { return };
        let me = self.net.as_ref().and_then(|n| n.player.client().player());
        let now: Vec<(PlayerId, String)> = v.roster.iter().map(|r| (r.id, r.name.clone())).collect();
        let Some(before) = self.multi.weekly.roster.replace(now.clone()) else { return };
        let mut lines = Vec::new();
        for (id, name) in &now {
            if Some(*id) != me && !before.iter().any(|(b, _)| b == id) {
                lines.push(format!("{} JOINED", name.to_uppercase()));
            }
        }
        for (id, name) in &before {
            if Some(*id) != me && !now.iter().any(|(n, _)| n == id) {
                lines.push(format!("{} LEFT", name.to_uppercase()));
            }
        }
        for l in lines {
            self.room_say(None, l);
        }
    }

    /// The table the tab shows is on the wire: asked for when it is not the page that came, again when the answer is late.
    fn weekly_ask(&mut self) {
        let clock = self.clock;
        let (kind, page) = self.multi.weekly.want();
        let Some(v) = self.weekly_view() else { return };
        let got = v.table(kind).map(|t| (t.page, t.rows.first().map_or(0, |r| r.points)));
        let lead = v.table(kind).and_then(|t| t.rows.first()).and_then(|r| r.ms);
        let ui = &mut self.multi.weekly;
        // what the bars and the gaps of the later pages are measured against: the first page's top row
        if let (Some((0, top)), Some(i)) = (got, [TableKind::Season, TableKind::AllTime].iter().position(|k| *k == kind)) {
            ui.rep_max[i] = top;
        }
        if let (Some((0, _)), true) = (got, (kind as usize) < 3) {
            ui.lead[kind as usize] = lead;
        }
        if ui.demo.is_some() || got.is_some_and(|g| g.0 == page) {
            return;
        }
        if ui.asked.is_some_and(|(a, at)| a == (kind, page) && clock - at < ASK_AGAIN_S) {
            return;
        }
        ui.asked = Some(((kind, page), clock));
        if let Some(n) = &mut self.net {
            n.player.ask_table(kind, page);
        }
    }

    /// The table page on screen, and its rows.
    pub(super) fn weekly_page(&self) -> Option<&TablePage> {
        let ui = &self.multi.weekly;
        self.weekly_view()?.table(ui.kind())
    }

    // ------------------------------------------------------------ entering and leaving

    /// Enter on the card: the weekly room (the roster comes back, or a refusal).
    pub(super) fn weekly_join(&mut self) {
        let Some(n) = &mut self.net else { return };
        n.player.join_daily();
        self.multi.weekly = WeeklyUi { demo: None, ..Default::default() };
        self.multi.room = RoomUi::default();
        self.multi.modal = Modal::Busy(Busy::Joining("WEEKLY CHALLENGE".to_owned()));
    }

    /// Esc, or LEAVE ROOM, once the question (#709, `room_leave_ask`) was answered Yes: back to the session list (`Left` comes back, `room_left` clears the page's state).
    pub(crate) fn weekly_leave(&mut self) {
        if self.multi.weekly.demo.is_some() {
            return;
        }
        if let Some(n) = &mut self.net {
            n.player.leave_session();
        }
        self.ev_override = Some(ev::ESCAPE);
    }

    /// START RUN: the out lap and the attempts, or a place in the queue; refusals come back as requesters.
    fn weekly_start(&mut self) {
        let Some(v) = self.weekly_view() else { return };
        let queued = v.roster.iter().any(|r| r.spot != DailySpot::Idle && Some(r.id) == self.net.as_ref().and_then(|n| n.player.client().player()));
        let none = v.card.as_ref().is_some_and(|c| c.available == 0);
        if self.multi.weekly.demo.is_some() {
            return;
        }
        if none {
            let e = self.multi_err_of(Reason::NoAttempts, false);
            self.multi.modal = Modal::Error(e, 0);
            self.ev_override = Some(ev::SELECT_ERROR);
        } else if queued {
            self.ev_override = Some(ev::SELECT_ERROR);
        } else if let Some(n) = &mut self.net {
            n.player.start_run();
            self.ev_override = Some(ev::SELECT);
        }
    }

    /// A refusal of the room's requests (START RUN, a table): the ones with something to read are requesters.
    pub(super) fn weekly_refused(&mut self, why: Reason) {
        match why {
            Reason::NoAttempts | Reason::NameTaken | Reason::DailyOff => {
                let e = self.multi_err_of(why, false);
                self.multi.modal = Modal::Error(e, 0);
                self.ev_override = Some(ev::SELECT_ERROR);
            }
            Reason::TooFast => {
                self.room_say(None, "TOO FAST · WAIT A MOMENT".to_owned());
                self.ev_override = Some(ev::SELECT_ERROR);
            }
            _ => self.ev_override = Some(ev::SELECT_ERROR),
        }
    }

    // ------------------------------------------------------------ the keys

    fn weekly_focus(&mut self, to: Focus) {
        self.multi.weekly.focus = to;
        self.multi.room.chat_focus = to == Focus::Chat;
    }

    /// The rows the shown table page has.
    fn weekly_rows(&self) -> usize {
        self.weekly_page().map_or(0, |p| p.rows.len())
    }

    /// Q / E: the next tab; the table it shows starts on its first page.
    pub(crate) fn weekly_tab_step(&mut self, next: bool) {
        let at = self.multi.weekly.tab;
        let to = if next { (at + 1).min(W_TABS - 1) } else { at.saturating_sub(1) };
        if to == at {
            return;
        }
        let ui = &mut self.multi.weekly;
        ui.tab = to;
        ui.row = 0;
        let k = ui.kind();
        ui.page[k as usize] = 0;
        self.t = 0.0;
        self.ev_override = Some(ev::SELECT);
    }

    /// R, on REPUTATION: this season or all time.
    pub(crate) fn weekly_rep_toggle(&mut self) {
        let ui = &mut self.multi.weekly;
        if ui.tab != W_REP {
            return;
        }
        ui.rep_all = !ui.rep_all;
        ui.row = 0;
        let k = ui.kind();
        ui.page[k as usize] = 0;
        self.ev_override = Some(ev::SELECT);
    }

    /// The keys of the weekly room (not typing, not a requester).
    pub(crate) fn weekly_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        if back {
            return self.room_leave_ask();
        }
        // T (or a click) took the chat: the cursor follows
        if self.multi.room.chat_focus {
            self.multi.weekly.focus = Focus::Chat;
        }
        let mut e = None;
        match self.multi.weekly.focus {
            Focus::Chat => {
                if left {
                    self.weekly_focus(Focus::Table);
                } else if enter {
                    self.room_type();
                }
            }
            Focus::Start | Focus::Leave => {
                if up || down {
                    let to = if down { Focus::Leave } else { Focus::Start };
                    if to == self.multi.weekly.focus {
                        e = Some(ev::CURSOR_END);
                    } else {
                        self.weekly_focus(to);
                        e = Some(if down { ev::CURSOR_DOWN } else { ev::CURSOR_UP });
                    }
                } else if right {
                    self.weekly_focus(Focus::Table);
                } else if enter {
                    if self.multi.weekly.focus == Focus::Start {
                        self.weekly_start();
                    } else {
                        self.room_leave_ask();
                    }
                }
            }
            Focus::Table => {
                if left {
                    self.weekly_focus(Focus::Start);
                } else if right {
                    self.weekly_focus(Focus::Chat);
                } else if up || down {
                    e = self.weekly_row_step(down);
                }
            }
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    /// Up / Down in the table: the next row, and past an end the next page (the rows of it come with the answer).
    fn weekly_row_step(&mut self, down: bool) -> Option<u32> {
        let n = self.weekly_rows();
        let pages = self.weekly_page().map_or(1, |p| p.pages.max(1));
        let ui = &mut self.multi.weekly;
        let k = ui.kind() as usize;
        let row = ui.row.min(n.saturating_sub(1));
        if down && row + 1 < n {
            ui.row = row + 1;
        } else if !down && row > 0 {
            ui.row = row - 1;
        } else if down && ui.page[k] + 1 < pages {
            ui.page[k] += 1;
            ui.row = 0;
        } else if !down && ui.page[k] > 0 {
            ui.page[k] -= 1;
            ui.row = TABLE_ROWS - 1;
        } else {
            return Some(ev::CURSOR_END);
        }
        Some(if down { ev::CURSOR_DOWN } else { ev::CURSOR_UP })
    }

    /// The mouse (`menu_hits`): the row the page shows as selected, `BASE` the chat (as the room's), + 1 START RUN, + 2 LEAVE ROOM.
    pub(super) fn weekly_row_of(&self) -> usize {
        use menu_hits::BASE;
        let ui = &self.multi.weekly;
        match ui.focus {
            Focus::Table => ui.row,
            Focus::Chat => BASE,
            Focus::Start => BASE + 1,
            Focus::Leave => BASE + 2,
        }
    }

    /// A click on a row or a card (`menu_focus`).
    pub(super) fn weekly_focus_row(&mut self, i: usize) {
        use menu_hits::BASE;
        match i {
            _ if i < BASE => {
                self.weekly_focus(Focus::Table);
                self.multi.weekly.row = i;
            }
            _ if i == BASE => self.weekly_focus(Focus::Chat),
            _ if i == BASE + 1 => self.weekly_focus(Focus::Start),
            _ => self.weekly_focus(Focus::Leave),
        }
    }

    /// The text field of the chat is the room's (`E_CHAT`); a line goes to the weekly room.
    pub(super) fn weekly_say(&mut self, text: &str) {
        if let Some(d) = &self.multi.weekly.demo {
            let (name, colour) = d.roster.iter().find(|r| r.name == "Sin").map_or(("YOU".to_owned(), [255; 3]), |r| (r.name.clone(), r.colour));
            return self.room_say(Some((name, colour)), text.to_owned());
        }
        if let Some(n) = &mut self.net {
            n.player.say(text);
        }
    }

    /// The member's seat, queue place or idle, as the roster card says it.
    pub(super) fn weekly_spot(r: &RosterRow) -> (String, bool) {
        match r.spot {
            DailySpot::Driving => (format!("SEAT {}", r.at + 1), true),
            DailySpot::Queued => (format!("QUEUE {}", r.at + 1), false),
            DailySpot::Idle => ("IDLE".to_owned(), false),
        }
    }
}

// ------------------------------------------------------------ `--multi-state weekly*`

/// The drivers of the sample: name, id, colour, tier, where.
type SampleDriver = (&'static str, u16, [u8; 3], u8, DailySpot, u8);
const SAMPLE_ROOM: [SampleDriver; 7] = [
    ("Danne", 2, [0xc7, 0x9b, 0xff], 4, DailySpot::Driving, 1),
    ("Abe", 5, [0xc9, 0xa7, 0x26], 3, DailySpot::Driving, 4),
    ("Nova", 6, [0x7c, 0xf0, 0xa8], 1, DailySpot::Driving, 5),
    ("Axl", 7, [0xa3, 0xfa, 0xfa], 3, DailySpot::Queued, 0),
    ("Fredrik", 3, [0x7c, 0xf0, 0xa8], 4, DailySpot::Idle, 0),
    ("Mei", 8, [0xe8, 0xf6, 0xff], 0, DailySpot::Idle, 0),
    ("Sin", 1, [0x3a, 0x5c, 0xff], 3, DailySpot::Idle, 0),
];

/// A table page of the sample: `rows` = (name, ms, points, tier, official).
fn sample_page(kind: TableKind, rows: &[(&str, Option<u32>, u32, u8, bool)], total: u32, pages: u16) -> TablePage {
    let day = motor_net::daily::calendar::Day::parse("2026-11-20").map(|d| d.0 as u32);
    TablePage {
        kind,
        week: match kind {
            TableKind::LastWeek => Some((2026, 46)),
            TableKind::Week => Some((2026, 47)),
            _ => None,
        },
        day: (kind == TableKind::Today).then_some(day).flatten(),
        season: matches!(kind, TableKind::Season).then_some((2026, 4)),
        closed: kind == TableKind::LastWeek,
        page: 0,
        pages,
        total,
        rows: rows.iter().enumerate().map(|(i, (name, ms, points, tier, official))| motor_net::proto::TableRow { place: i as u32 + 1, name: (*name).to_owned(), ms: *ms, official: *official, points: *points, tier: *tier, me: *name == "Sin" }).collect(),
    }
}

impl Game {
    /// `--multi-state weekly-NAME`: the card (`card`, `card-new`, `card-blind`, `card-none`, `card-wet`) or the room
    /// (`this-week`, `wet`, `blind`, `queued`, `none`, `today`, `last-week`, `reputation`, `all-time`, `chat`), or a refusal (`err-name-taken`,
    /// `err-no-attempts`, `err-no-weekly`), with sample data from the mockup.
    pub(super) fn preview_weekly(&mut self, state: &str) -> Result<(), String> {
        let name = state.strip_prefix("weekly-").unwrap_or("");
        let blind = matches!(name, "blind" | "card-blind");
        let mut card = DailyCard {
            year: 2026,
            week: 47,
            track: 2,
            car: 9,
            weather: if matches!(name, "card-wet" | "wet" | "results-wet") { Weather::Heavy } else { Weather::Dry },
            per_day: 10,
            available: 23,
            used_today: 3,
            best_ms: Some(71_433),
            official: true,
            rank: Some(6),
            ranked: 143,
            change: Some(-3),
            beaten_by: "Abe".into(),
            leader_gap_ms: Some(276),
            ends_in_ms: (2 * 24 + 9) * 3_600_000 + 30 * 60_000,
            blind,
            on_track: 3,
            rep_season: 64,
            rep_total: 212,
            tier: 3,
        };
        match name {
            "card-new" => (card.best_ms, card.rank, card.change, card.used_today, card.rep_season, card.rep_total, card.tier) = (None, None, None, 0, 0, 0, 0),
            "card-blind" | "blind" => (card.leader_gap_ms, card.change) = (None, None),
            "card-none" | "none" => card.available = 0,
            _ => {}
        }
        let mut v = DailyView::default();
        v.card = Some(card);
        let room = !name.starts_with("card") && !name.starts_with("err");
        v.member = room;
        v.roster = SAMPLE_ROOM
            .iter()
            .map(|(n, id, colour, tier, spot, at)| {
                let queued = name == "queued" && *n == "Sin";
                RosterRow { id: *id, name: (*n).to_owned(), colour: *colour, tier: *tier, spot: if queued { DailySpot::Queued } else { *spot }, at: if queued { 1 } else { *at } }
            })
            .collect();
        let hide = |i: usize, ms: u32| (!(blind && matches!(i, 1 | 2 | 4))).then_some(ms);
        let week: Vec<_> = [("Fredrik", 70_642, 4), ("Danne", 70_918, 4), ("Abe", 71_104, 3), ("Bonnie", 71_215, 3), ("EQ", 71_290, 2), ("Sin", 71_433, 3), ("Axl", 71_560, 3), ("Arnold", 71_702, 1), ("Nova", 71_866, 1), ("Rikku", 72_040, 0)]
            .iter()
            .enumerate()
            .map(|(i, (n, ms, t))| (*n, hide(i, *ms), 0, *t, *n != "Axl"))
            .collect();
        let today = [("Danne", 71_020, 3, 4), ("Sin", 71_433, 2, 3), ("Bonnie", 71_601, 1, 3), ("Abe", 71_744, 0, 3), ("Fredrik", 71_810, 0, 4), ("Nova", 71_990, 0, 1), ("EQ", 72_105, 0, 2), ("Mei", 72_260, 0, 0)].map(|(n, ms, p, t)| (n, Some(ms), p, t, true));
        let last = [("Danne", 91_847, 50, 4), ("Fredrik", 92_016, 36, 4), ("Bonnie", 92_310, 30, 3), ("Sin", 92_588, 24, 3), ("Abe", 92_774, 20, 3), ("EQ", 93_120, 16, 2), ("Axl", 93_402, 12, 3), ("Arnold", 93_880, 8, 1), ("Nova", 94_215, 4, 1), ("Rikku", 94_790, 2, 0)].map(|(n, ms, p, t)| (n, Some(ms), p, t, true));
        let rep = |pts: [u32; 10]| {
            ["Danne", "Fredrik", "Bonnie", "Abe", "Sin", "EQ", "Axl", "Nova", "Arnold", "Rikku"].iter().zip(pts).zip([4u8, 4, 3, 3, 3, 2, 3, 1, 1, 0]).map(|((n, p), t)| (*n, None, p, t, true)).collect::<Vec<_>>()
        };
        v.tables = vec![
            sample_page(TableKind::Week, &week, 143, 15),
            sample_page(TableKind::Today, &today, 8, 1),
            sample_page(TableKind::LastWeek, &last, 143, 15),
            sample_page(TableKind::Season, &rep([188, 171, 140, 122, 64, 52, 41, 33, 28, 12]), 143, 15),
            sample_page(TableKind::AllTime, &rep([612, 540, 330, 290, 212, 150, 140, 110, 76, 40]), 143, 15),
        ];
        let ui = &mut self.multi.weekly;
        ui.seen = Some((v.card.as_ref().map_or(0, |c| c.ends_in_ms), self.clock));
        ui.demo = Some(v);
        (ui.tab, ui.focus, ui.row) = match name {
            "today" => (W_TODAY, Focus::Table, 1),
            "last-week" => (W_LAST, Focus::Table, 3),
            "reputation" | "all-time" => (W_REP, Focus::Table, 4),
            "chat" => (W_WEEK, Focus::Chat, 5),
            "this-week" => (W_WEEK, Focus::Table, 5),
            _ => (W_WEEK, Focus::Start, 5),
        };
        ui.rep_all = name == "all-time";
        self.multi.room.chat_focus = ui.focus == Focus::Chat;
        let m = &mut self.multi;
        (m.status, m.goal, m.demo_ping) = (Status::Online("Sin's garage".into()), Goal::Browse, Some(38));
        if name.starts_with("card") {
            (m.list_focus, m.card_focus) = (true, true);
        }
        let refusal = match name {
            "err-name-taken" => Some(Reason::NameTaken),
            "err-no-attempts" => Some(Reason::NoAttempts),
            "err-no-weekly" => Some(Reason::DailyOff),
            _ => None,
        };
        if let Some(why) = refusal {
            let e = self.multi_err_of(why, false);
            self.multi.modal = Modal::Error(e, 0);
        }
        if room {
            for (from, text) in [
                (None, "MEI JOINED"),
                (Some(("Fredrik", [0x7c, 0xf0, 0xa8])), "1:10.6 and a wall on the last corner, argh"),
                (None, "DANNE SET 1:10.918 · 2ND"),
                (Some(("Danne", [0xc7, 0x9b, 0xff])), "the jump on lap 2 is free time"),
                (Some(("Abe", [0xc9, 0xa7, 0x26])), "anybody queued? my attempts run out"),
                (None, "NOVA JOINED"),
                (Some(("Axl", [0xa3, 0xfa, 0xfa])), "in the queue, one seat opens soon"),
                (Some(("Bonnie", [0xff, 0x5d, 0x8f])), "gl all"),
            ] {
                self.room_say(from.map(|(n, c)| (n.to_owned(), c)), text.to_owned());
            }
        }
        if matches!(name, "results" | "results-wet") {
            self.preview_weekly_results()?;
        }
        if !matches!(name, "card" | "card-new" | "card-blind" | "card-none" | "card-wet" | "wet" | "this-week" | "blind" | "queued" | "none" | "today" | "last-week" | "reputation" | "all-time" | "chat" | "results" | "results-wet" | "err-name-taken" | "err-no-attempts" | "err-no-weekly") {
            return Err(format!("--multi-state {state}: not a weekly state"));
        }
        Ok(())
    }
}

impl Game {
    /// `--multi-state weekly-results` (`weekly-results-wet`: a heavy-rain week, #733) over `--shot race`: the Results screen of a run as the mockup's sample (the out lap, six
    /// attempts, the fourth voided by a respawn; sixth of 143 and up two places).
    fn preview_weekly_results(&mut self) -> Result<(), String> {
        use motor_net::proto::{Attempt, RunEnd, Void};
        let Some(r) = &self.race else { return Err("--multi-state weekly-results needs a race: use it with --shot race".to_owned()) };
        let me = r.sess.race.racers.iter().position(|x| x.human).unwrap_or(0);
        let attempts: Vec<Attempt> = [(71_433, None), (73_333, None), (72_087, None), (70_000, Some(Void::Respawn)), (71_980, None), (72_455, None)]
            .iter()
            .enumerate()
            .map(|(i, &(ms, void))| Attempt { n: i as u8 + 1, ms, void })
            .collect();
        let mut sheet = motor_sim::sheet::RaceSheet::build(&r.sess.race);
        if let Some(c) = sheet.cars.get_mut(me) {
            c.lap_ms = std::iter::once(76_002).chain(attempts.iter().map(|a| a.ms)).collect();
        }
        self.results_sheet = Some(sheet);
        self.results = vec![(me, 0, None, Some(71_433))];
        self.game_type = GameType::Multi;
        let ui = &mut self.multi.weekly;
        ui.demo_run = Some(RunResult { why: RunEnd::Done, laps: 7, laps_done: 7, attempts });
        ui.lead[0] = Some(70_642);
        if let Some(v) = &mut ui.demo {
            if let Some(c) = &mut v.card {
                (c.change, c.available) = (Some(2), 17);
            }
            if let Some(t) = v.tables.iter_mut().find(|t| t.kind == TableKind::Week) {
                for (row, pay) in t.rows.iter_mut().zip([50, 36, 30, 24, 20, 16, 12, 8, 4, 2]) {
                    row.points = pay;
                }
            }
        }
        self.screen = Screen::Results;
        self.run_results_reset();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_is_days_and_hours_then_hours_and_minutes() {
        assert_eq!(time_left(2 * 86_400_000 + 9 * 3_600_000 + 30 * 60_000), "2D 9H");
        assert_eq!(time_left(9 * 3_600_000 + 48 * 60_000), "9H 48M");
        assert_eq!(time_left(12 * 60_000), "12M");
        assert_eq!(time_left(20_000), "<1M");
    }

    #[test]
    fn the_gap_is_to_the_leader() {
        assert_eq!(gap(Some(71_104), Some(70_642)), "+0.462");
        assert_eq!(gap(Some(70_642), Some(70_642)), "--");
        assert_eq!(gap(None, Some(70_642)), "--");
    }

    #[test]
    fn a_table_is_the_tab_and_the_season_toggle() {
        let mut ui = WeeklyUi::default();
        assert_eq!(ui.kind(), TableKind::Week);
        ui.tab = W_REP;
        assert_eq!(ui.kind(), TableKind::Season);
        ui.rep_all = true;
        assert_eq!(ui.kind(), TableKind::AllTime);
        ui.tab = W_LAST;
        assert_eq!(ui.kind(), TableKind::LastWeek);
    }
}
