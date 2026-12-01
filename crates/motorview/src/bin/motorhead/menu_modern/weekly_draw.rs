//! REMASTER weekly challenge (#578 phase 6b), the drawing: `weekly.js` (`wCardHTML`, `weeklyRoomHTML`) and `assets/multi.css`
//! of `reference_materials/ui-overhaul/multi-overhaul/`, from their inline styles in design px through `Glass`: the pinned
//! card above the Internet tab's sessions, and the room (tab bar, START RUN, a side card per tab, the table, the chat). The
//! logic is `weekly.rs`; the deviations from the mockup are listed there.

use super::multi::*;
use super::multi_draw::{cap, chip, note, panel, rect, GREEN, NOTE, RED};
use super::multi_room_draw::rgb;
use super::personal::sel_rim;
use super::results::{txt, txt_r};
use super::table::{tier_chip, Cell, GlassTable, TableCol, TableRow};
use super::weekly::*;
use super::*;
use motor_net::daily::calendar::{Day, DAY_MS};
use motor_net::daily::reputation::Tier;
use motor_net::proto::{DailySpot, RosterRow, TableKind, TablePage, TableRow as NetRow, MAX_PLAYERS};
use motorview::netplay::DailyView;

type R = (f32, f32, f32, f32);

/// The card on the Internet tab (the session panel is under it).
pub(super) const CARD: R = (352.0, 228.0, 866.0, 96.0);
const START: R = (62.0, 228.0, 270.0, 64.0);
const SIDE: R = (62.0, 305.0, 270.0, 220.0);
const LEAVE: R = (62.0, 536.0, 270.0, 64.0);
const CENTRE: R = (352.0, 228.0, 520.0, 372.0);
const CHAT: R = (892.0, 228.0, 326.0, 372.0);
/// The hint kind of the R key cap (`glyph_for` shows the R for any keyboard kind it does not know).
pub(super) const KIND_R: usize = 24;
/// Players in the room at most (`DailyMax`'s default).
const ROOM_MAX: usize = 32;
/// The room's rows of the roster card.
const SIDE_ROWS: usize = 7;
/// The stand-in colours of a name that is not in the room (the bars of the table's rows).
const BAR_COLOURS: [u32; 7] = [0xc79bff, 0x7cf0a8, 0xff5d8f, 0xc9a726, 0xffb35a, 0x5ad1ff, 0xa3fafa];
const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

/// The frost rectangles of the hologram in the weekly room (the tab bar is in the page's list already).
pub(super) fn weekly_rects() -> Vec<R> {
    vec![START, SIDE, LEAVE, CENTRE, CHAT]
}

/// A tier's chip colour by its number.
pub(super) fn tier_col(t: u8) -> u32 {
    TIER_COLOURS[tier_ix(t)]
}

pub(super) fn tier_name(t: u8) -> String {
    Tier::ALL[tier_ix(t)].name().to_uppercase()
}

impl Game {
    /// The card shows above the sessions: online, with a card from the server.
    pub(super) fn weekly_card_shown(&self) -> bool {
        self.multi_online() && self.weekly_card().is_some() && !self.in_room() && !self.in_weekly()
    }

    /// The player's id in the weekly room (the sample's own driver is Sin).
    fn weekly_me(&self) -> Option<u16> {
        if self.multi.weekly.demo.is_some() {
            return self.weekly_view()?.roster.iter().find(|r| r.name == "Sin").map(|r| r.id);
        }
        self.net.as_ref()?.player.client().player()
    }

    /// The header and the code under the title.
    pub(super) fn weekly_header(&self) -> (String, String) {
        let tab = W_TAB_NAMES[self.multi.weekly.tab.min(W_TABS - 1)].0;
        // #638: a wet week's weather follows the track
        let code = self.weekly_card().map_or_else(
            || "88-137:59".to_owned(),
            |c| {
                let wet = if c.weather.wet() { format!(" · {}", c.weather.caps()) } else { String::new() };
                format!("WEEK {} · {}{wet}", c.week, self.track_name(c.track))
            },
        );
        (format!("MULTIPLAYER // WEEKLY CHALLENGE // {tab}"), code)
    }

    // ------------------------------------------------------------ the card

    /// `wCardHTML`: 866 x 96 at (352, 228), the weekly challenge's state on one line: the track and car, the seats, the
    /// attempts, the best lap and the rank.
    pub(super) fn weekly_card_draw(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let Some(c) = self.weekly_card() else { return };
        let m = &self.multi;
        let sel = m.list_focus && m.card_focus;
        let (x, y, w, _) = CARD;
        menu_hits::hit(menu_hits::MenuAct::Row { i: CARD_ROW, act: menu_hits::RowAct::Open }, menu_hits::design(d, CARD));
        panel(b, d, CARD, 0.36);
        let mut mesh = Mesh::default();
        if sel {
            sel_rim(&mut mesh, d, rect(d, CARD), pulse, 1.0);
        }
        b.mesh(&mesh);
        let hot = hex(if sel { G_ORANGE } else { G_DIM }, 1.0);
        // the head: the trophy, the name, the week and the time left, the final day's chip
        Self::glass_icon(b, ui_font::icon::TROPHY, d.x(x + 20.0), d.y(y + 9.0), d.d(18.0), hex(G_ORANGE, 1.0));
        let mut hx = d.x(x + 20.0 + 18.0 + 10.0);
        hx += txt(b, d, HudFont::GlassMed, 12.0, 1.5, hex(G_ORANGE, 1.0), "WEEKLY CHALLENGE", hx, d.y(y + 9.0), Some(18.0)) + d.d(10.0);
        hx += txt(b, d, HudFont::GlassMed, 11.0, 1.5, hot, &format!("WEEK {} · ENDS IN {}", c.week, time_left(self.weekly_ends_in_ms())), hx, d.y(y + 9.0), Some(18.0)) + d.d(10.0);
        if c.blind {
            chip(b, d, "FINAL DAY · TIMES HIDDEN", hx, d.y(y + 18.0), false);
        }
        // the right end: the gap between the first two, the tier chip
        let right = d.x(x + w - 20.0);
        let tw = tier_chip_width(b, d, &tier_name(c.tier));
        let gap_text = match c.leader_gap_ms {
            Some(g) => format!("1ST LEADS 2ND BY {}.{:03} S", g / 1000, g % 1000),
            None => "GAP HIDDEN".to_owned(),
        };
        txt_r(b, d, HudFont::GlassMed, 11.0, 1.0, NOTE, &gap_text, right - tw - d.d(10.0), d.y(y + 9.0), Some(18.0));
        tier_chip(b, d, &tier_name(c.tier), right - tw, d.y(y + 18.0), tier_col(c.tier));
        let mut dash = Mesh::default();
        dash.dashed([d.x(x + 20.0), d.y(y + 28.0)], [d.x(x + 20.0 + 826.0), d.y(y + 28.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&dash);
        // the five blocks
        let block = |b: &mut Batch, bx: f32, caption: &str, val: &str, of: Option<&str>, sub: &str, sub_col: Option<u32>| {
            let left = d.x(x + bx);
            cap(b, d, caption, left, d.y(y + 36.0), hot);
            let vw = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, val, left, d.y(y + 51.0), Some(24.0));
            if let Some(of) = of {
                txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), of, left + vw + d.d(6.0), d.y(y + 51.0), Some(24.0));
            }
            let col = sub_col.map_or(NOTE, |c| hex(c, 1.0));
            txt(b, d, HudFont::GlassMed, 11.0, 1.0, col, sub, left, d.y(y + 77.0), Some(14.0));
        };
        let car = self.car_name_of(c.car);
        // #638: a wet week names its weather here
        let with = if c.weather.wet() { c.weather.caps() } else { "THE SAME FOR EVERYBODY" };
        block(b, 20.0, "THIS WEEK", &self.track_name(c.track), None, &format!("{car} · {with}"), None);
        block(b, 250.0, "ON TRACK", &format!("{}/{MAX_PLAYERS}", c.on_track), None, "DRIVING NOW", None);
        let none = c.available == 0;
        block(b, 366.0, "ATTEMPTS LEFT", &c.available.to_string(), None, &if none { format!("+{} AT 00:00 UTC", c.per_day) } else { format!("{} USED TODAY", c.used_today) }, none.then_some(0xff8a7a));
        let (best, best_sub, best_col) = match (c.best_ms, c.official) {
            (None, _) => ("--".to_owned(), "NO LAP YET", None),
            (Some(ms), true) => (lap(Some(ms)), "OFFICIAL", None),
            (Some(ms), false) => (lap(Some(ms)), "UNOFFICIAL", Some(0xff8a7a)),
        };
        block(b, 516.0, "YOUR BEST", &best, None, best_sub, best_col);
        // the rank: the change since the last visit with its triangle
        let rank = c.rank.map_or_else(|| "--".to_owned(), |r| r.to_string());
        let of = c.rank.map(|_| format!("OF {}", c.ranked));
        block(b, 656.0, "THIS WEEK RANK", &rank, of.as_deref(), "", None);
        let (sx, sy) = (d.x(x + 656.0), d.y(y + 77.0));
        let (text, col, tri) = match (c.rank, c.change) {
            (None, _) => ("SET A LAP TO BE RANKED".to_owned(), None, None),
            (Some(_), None) if c.blind => ("POSITION ONLY".to_owned(), None, None),
            (Some(_), None) => ("SAME AS LAST VISIT".to_owned(), None, None),
            (Some(_), Some(n)) if n < 0 => (format!("{} · BEATEN BY {}", -n, c.beaten_by.to_uppercase()), Some(0xff8a7a), Some(false)),
            (Some(_), Some(0)) => ("SAME AS LAST VISIT".to_owned(), None, None),
            (Some(_), Some(n)) => (format!("{n}"), Some(GREEN), Some(true)),
        };
        let mut off = 0.0;
        if let (Some(up), Some(col)) = (tri, col) {
            rank_triangle(b, d, (sx, sy), up, col);
            off = d.d(14.0);
        }
        txt(b, d, HudFont::GlassMed, 11.0, 1.0, col.map_or(NOTE, |c| hex(c, 1.0)), &text, sx + off, sy, Some(14.0));
    }

    // ------------------------------------------------------------ the room

    /// The weekly room: the tab bar, START RUN, the tab's side card, LEAVE ROOM, the table, the chat.
    pub(super) fn weekly_body(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let ui = &self.multi.weekly;
        let Some(v) = self.weekly_view() else { return };
        self.glass_tabbar(b, d, &W_TAB_NAMES, ui.tab.min(W_TABS - 1));
        let me = self.weekly_me();
        self.weekly_start_slot(b, d, v, me, pulse);
        self.weekly_side(b, d, v, me);
        self.slot_card(b, d, LEAVE, ui_font::icon::LOG_OUT, "LEAVE ROOM", "BACK TO THE SESSION LIST", (ui.focus == Focus::Leave, false), pulse);
        menu_hits::hit(menu_hits::MenuAct::Row { i: menu_hits::BASE + 2, act: menu_hits::RowAct::Enter }, menu_hits::design(d, LEAVE));
        self.weekly_centre(b, d, v, pulse);
        self.room_chat(b, d, pulse);
    }

    /// START RUN: the out lap and the attempts, the queue place, or no attempts left.
    fn weekly_start_slot(&self, b: &mut Batch, d: Glass, v: &DailyView, me: Option<u16>, pulse: f32) {
        let ui = &self.multi.weekly;
        let mine = v.roster.iter().find(|r| Some(r.id) == me);
        let available = v.card.as_ref().map_or(0, |c| c.available);
        let (icon, title, sub, dim) = match mine.map(|r| (r.spot, r.at)) {
            Some((DailySpot::Queued, at)) => (ui_font::icon::USERS, "QUEUED".to_owned(), format!("PLACE {} · THE RUN STARTS WHEN A SEAT IS FREE", at + 1), false),
            Some((DailySpot::Driving, _)) => (ui_font::icon::PLAY, "RUN IN PROGRESS".to_owned(), "BACK ON THE TRACK".to_owned(), true),
            _ if available == 0 => {
                let per = v.card.as_ref().map_or(10, |c| c.per_day);
                (ui_font::icon::TIMER, "NO ATTEMPTS LEFT".to_owned(), format!("NEXT {per} IN {} · 00:00 UTC", time_left(self.weekly_ends_in_ms() % DAY_MS)), true)
            }
            _ => (ui_font::icon::PLAY, "START RUN".to_owned(), format!("OUT LAP + {available} ATTEMPT{}", if available == 1 { "" } else { "S" }), false),
        };
        let sel = ui.focus == Focus::Start;
        menu_hits::hit(menu_hits::MenuAct::Row { i: menu_hits::BASE + 1, act: menu_hits::RowAct::Enter }, menu_hits::design(d, START));
        self.slot_card(b, d, START, icon, &title, &sub, (sel, dim), pulse);
        // the ready card: the blue rim (`.go` of the READY slot)
        if !sel && !dim {
            let r = rect(d, START);
            let mut m = Mesh::default();
            m.stroke(&vec::rounded_rect(r.0, r.1, r.2, r.3, d.d(12.0)), true, d.w(1.0), Ends::Round, hex(G_S1, 0.7), d.px);
            b.mesh(&m);
        }
    }

    // ------------------------------------------------------------ the side cards

    fn weekly_side(&self, b: &mut Batch, d: Glass, v: &DailyView, me: Option<u16>) {
        panel(b, d, SIDE, 0.36);
        let (x, y, _, _) = SIDE;
        let left = d.x(x + 18.0);
        let cap_at = |b: &mut Batch, s: &str, top: f32| {
            cap(b, d, s, left, d.y(y + top), hex(G_DIM, 1.0));
        };
        let dash = |b: &mut Batch, top: f32| {
            let mut m = Mesh::default();
            m.dashed([left, d.y(y + top)], [left + d.d(234.0), d.y(y + top)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
            b.mesh(&m);
        };
        let card = v.card.as_ref();
        match self.multi.weekly.tab {
            W_WEEK => {
                cap_at(b, "IN THE ROOM", 12.0);
                let on = v.roster.iter().filter(|r| r.spot == DailySpot::Driving).count();
                txt_r(b, d, HudFont::GlassMed, 11.0, 1.0, NOTE, &format!("{} OF {ROOM_MAX} · {on} ON TRACK", v.roster.len()), d.x(x + 252.0), d.y(y + 12.0), None);
                for (i, r) in v.roster.iter().take(SIDE_ROWS).enumerate() {
                    self.weekly_roster_row(b, d, r, Some(r.id) == me, (x + 18.0, y + 36.0 + 25.0 * i as f32));
                }
                if v.roster.len() > SIDE_ROWS {
                    note(b, d, &format!("+{} MORE", v.roster.len() - SIDE_ROWS), left, d.y(y + 36.0 + 25.0 * SIDE_ROWS as f32 - 6.0));
                }
            }
            W_TODAY => {
                let (avail, used, per) = card.map_or((0, 0, 10), |c| (c.available, c.used_today, c.per_day));
                cap_at(b, "YOUR ATTEMPTS", 12.0);
                let w = txt(b, d, HudFont::Glass, 44.0, 1.0, WHITE, &avail.to_string(), left, d.y(y + 34.0), Some(46.0));
                txt(b, d, HudFont::GlassMed, 11.0, 1.5, hex(G_TEXT, 1.0), "LEFT · BANK AT MOST 30", left + w + d.d(10.0), d.y(y + 58.0), None);
                // the bank: 30 pips
                let mut m = Mesh::default();
                let pip = (232.0 - 2.0 * 29.0) / 30.0;
                for k in 0..30usize {
                    let r = vec::rounded_rect(left + d.d((pip + 2.0) * k as f32), d.y(y + 92.0), d.d(pip), d.d(10.0), d.d(2.0));
                    if k < usize::from(avail.min(30)) {
                        m.halo(&r, d.d(4.0), hex(0x4aa8ff, 0.6));
                        m.fill(&r, hex(G_S1, 1.0), d.px);
                    } else {
                        m.fill(&r, hex(G_LINE, 0.14), d.px);
                    }
                }
                b.mesh(&m);
                dash(b, 112.0);
                cap_at(b, "USED TODAY", 122.0);
                let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &used.to_string(), left, d.y(y + 137.0), Some(24.0));
                txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), &format!("OF {per} NEW"), left + w + d.d(6.0), d.y(y + 137.0), Some(24.0));
                cap_at(b, &format!("NEXT {per} IN"), 162.0);
                let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &time_left(self.weekly_ends_in_ms() % DAY_MS), left, d.y(y + 177.0), Some(24.0));
                txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), "· 00:00 UTC", left + w + d.d(6.0), d.y(y + 177.0), Some(24.0));
                note(b, d, "AT MOST 70 A WEEK", left, d.y(y + 200.0));
            }
            W_LAST => {
                let page = v.table(TableKind::LastWeek);
                let week = page.and_then(|p| p.week).map_or(String::new(), |(_, w)| format!("WEEK {w} · "));
                cap_at(b, &format!("{week}FINAL"), 12.0);
                match page.and_then(|p| p.rows.first()) {
                    Some(win) => {
                        Self::glass_icon(b, ui_font::icon::CROWN, left, d.y(y + 36.0), d.d(20.0), hex(0xffd27a, 1.0));
                        let nx = left + d.d(28.0);
                        let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &win.name.to_uppercase(), nx, d.y(y + 36.0), Some(24.0));
                        tier_chip(b, d, &tier_name(win.tier), nx + w + d.d(8.0), d.y(y + 48.0), tier_col(win.tier));
                        note(b, d, &format!("WON WITH {} · +{} REPUTATION", lap(win.ms), win.points), left, d.y(y + 66.0));
                        dash(b, 92.0);
                        cap_at(b, "YOU", 104.0);
                        let place = page.and_then(|p| p.rows.iter().find(|r| r.me));
                        match place {
                            Some(r) => {
                                let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &ordinal(r.place), left, d.y(y + 119.0), Some(24.0));
                                txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), &format!("· +{} REPUTATION", r.points), left + w + d.d(6.0), d.y(y + 119.0), Some(24.0));
                            }
                            None => {
                                note(b, d, "NOT ON THIS PAGE · PAGE THROUGH THE TABLE", left, d.y(y + 122.0));
                            }
                        }
                    }
                    None => {
                        note(b, d, "NO WEEK HAS CLOSED YET", left, d.y(y + 40.0));
                    }
                }
            }
            _ => {
                let (tier, total, season) = card.map_or((0, 0, 0), |c| (c.tier, c.rep_total, c.rep_season));
                cap_at(b, "YOUR TIER", 12.0);
                tier_chip(b, d, &tier_name(tier), d.x(x + 252.0) - tier_chip_width(b, d, &tier_name(tier)), d.y(y + 18.0), tier_col(tier));
                // the ladder: five segments, lit up to the tier, and the points each starts at
                let mut m = Mesh::default();
                let seg = (234.0 - 4.0 * 4.0) / 5.0;
                for (i, col) in TIER_COLOURS.iter().enumerate() {
                    let r = vec::rounded_rect(left + d.d((seg + 4.0) * i as f32), d.y(y + 42.0), d.d(seg), d.d(8.0), d.d(3.0));
                    if i <= tier_ix(tier) {
                        m.halo(&r, d.d(6.0), hex(*col, 0.8));
                        m.fill(&r, hex(*col, 1.0), d.px);
                    } else {
                        m.fill(&r, hex(G_LINE, 0.14), d.px);
                    }
                }
                b.mesh(&m);
                for (i, t) in Tier::ALL.iter().enumerate() {
                    let on = i == tier_ix(tier);
                    let s = t.min_points().to_string();
                    let st = d.font(HudFont::GlassMed, 11.0, 1.0, hex(if on { 0xffffff } else { G_DIM }, 1.0));
                    let tw = b.font_width(HudFont::GlassMed, &s, &st) - st.tracking;
                    b.font_text(HudFont::GlassMed, &s, left + d.d((seg + 4.0) * i as f32 + seg * 0.5) - tw * 0.5, d.cap_top(HudFont::GlassMed, 11.0, d.y(y + 56.0), Some(14.0)), &st);
                }
                let line = match Tier::ALL.get(tier_ix(tier) + 1) {
                    Some(next) => {
                        let (from, to) = (Tier::ALL[tier_ix(tier)].min_points(), next.min_points());
                        format!("{total} TOTAL · {} TO {} ({}%)", to.saturating_sub(total), next.name().to_uppercase(), ((total.saturating_sub(from) * 100 + (to - from) / 2) / (to - from).max(1)).min(100))
                    }
                    None => format!("{total} TOTAL · THE TOP TIER"),
                };
                note(b, d, &line, left, d.y(y + 82.0));
                dash(b, 108.0);
                cap_at(b, "THIS SEASON", 118.0);
                let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &season.to_string(), left, d.y(y + 135.0), Some(24.0));
                txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), "REPUTATION", left + w + d.d(6.0), d.y(y + 135.0), Some(24.0));
                note(b, d, "THE TIER CHANGES NOTHING IN A RACE", left, d.y(y + 170.0));
            }
        }
    }

    /// `.wr`: one member on the roster card, 234 x 22 at (x, y) design px: the colour bar, the name, YOU, and where the member is.
    fn weekly_roster_row(&self, b: &mut Batch, d: Glass, r: &RosterRow, you: bool, (x, y): (f32, f32)) {
        let (rx, ry) = (d.x(x), d.y(y));
        let mid = ry + d.d(11.0);
        if you {
            let rr = vec::rounded_rect(rx, ry, d.d(234.0), d.d(22.0), d.d(6.0));
            let mut m = Mesh::default();
            m.fill(&rr, hex(G_S1, 0.10), d.px);
            m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_S1, 0.45), d.px);
            b.mesh(&m);
        }
        let col = rgb(r.colour);
        let bar = vec::rounded_rect(rx + d.d(6.0), mid - d.d(8.0), d.d(4.0), d.d(16.0), d.d(2.0));
        let mut m = Mesh::default();
        m.halo(&bar, d.d(6.0), hex(col, 0.7));
        m.fill(&bar, hex(col, 1.0), d.px);
        b.mesh(&m);
        let st = d.font(HudFont::Glass, 15.0, 0.5, hex(if you { 0xffffff } else { G_TEXT }, 1.0));
        let (state, driving) = Self::weekly_spot(r);
        let sst = d.font(HudFont::Glass, 12.0, 1.2, hex(if driving { 0xffffff } else if r.spot == DailySpot::Queued { G_ORANGE } else { G_DIM }, 1.0));
        let sw = b.font_width(HudFont::Glass, &state, &sst) - sst.tracking;
        let room = d.d(234.0 - 18.0 - 8.0 - 12.0 - if driving { 14.0 } else { 0.0 }) - sw - if you { d.d(34.0) } else { 0.0 };
        let name = cut(b, &st, &r.name.to_uppercase(), room);
        let mut nx = rx + d.d(18.0);
        nx += b.font_text(HudFont::Glass, &name, nx, d.cap_top(HudFont::Glass, 15.0, ry, Some(d.d(22.0) / d.d(1.0))), &st);
        if you {
            txt(b, d, HudFont::Glass, 10.0, 1.5, hex(G_S1, 1.0), "YOU", nx + d.d(8.0), ry + d.d(3.0), Some(16.0));
        }
        let right = rx + d.d(234.0 - 8.0);
        b.font_text(HudFont::Glass, &state, right - sw, d.cap_top(HudFont::Glass, 12.0, ry, Some(d.d(22.0) / d.d(1.0))), &sst);
        if driving {
            let mut m = Mesh::default();
            let c = [right - sw - d.d(10.0), mid];
            m.halo(&circle(c, d.d(4.0)), d.d(8.0), hex(GREEN, 0.8));
            m.fill(&circle(c, d.d(4.0)), hex(GREEN, 1.0), d.px);
            b.mesh(&m);
        }
    }

    // ------------------------------------------------------------ the centre

    /// The colour bar of a name in a table: the member's own colour, else a stable stand-in.
    pub(super) fn weekly_colour(v: &DailyView, name: &str) -> u32 {
        match v.roster.iter().find(|r| r.name.eq_ignore_ascii_case(name)) {
            Some(r) => rgb(r.colour),
            None => BAR_COLOURS[name.bytes().fold(7usize, |h, c| h.wrapping_mul(31).wrapping_add(usize::from(c))) % BAR_COLOURS.len()],
        }
    }

    fn weekly_player(v: &DailyView, r: &NetRow, room: f32) -> Cell {
        Cell::Player { name: r.name.to_uppercase(), colour: Self::weekly_colour(v, &r.name), tier: Some(r.tier), you: r.me, room }
    }

    /// The table panel of the tab, 520 x 372 at (352, 228).
    fn weekly_centre(&self, b: &mut Batch, d: Glass, v: &DailyView, pulse: f32) {
        let ui = &self.multi.weekly;
        let (px, py, _, ph) = CENTRE;
        let kind = ui.kind();
        let tab = ui.tab.min(W_TABS - 1);
        let Some(page) = v.table(kind).filter(|p| !p.rows.is_empty()) else {
            panel(b, d, CENTRE, 0.36);
            let (icon, title, text) = match (v.table(kind), tab) {
                (Some(_), W_WEEK) => (ui_font::icon::FLAG, "NO LAPS YET", "Nobody has set a lap this week. START RUN and be the first."),
                (Some(_), W_TODAY) => (ui_font::icon::TIMER, "NO LAPS TODAY", "Nobody has set a lap today. Every valid lap today is worth a reputation point."),
                (Some(_), W_LAST) => (ui_font::icon::LIST_ORDERED, "NO WEEK HAS CLOSED YET", "The standings of the finished week show here."),
                (Some(_), _) => (ui_font::icon::TROPHY, "NO REPUTATION YET", "The first closed week or day pays the first points."),
                (None, _) => (ui_font::icon::LOADER, "LOADING", "The server is sending the table."),
            };
            let cx = d.x(px + 260.0);
            Self::glass_icon(b, icon, cx - d.d(17.0), d.y(py + 140.0), d.d(34.0), hex(G_DIM, 1.0));
            let st = d.font(HudFont::Glass, 25.0, 0.5, WHITE);
            let tw = b.font_width(HudFont::Glass, title, &st) - st.tracking;
            b.font_text(HudFont::Glass, title, cx - tw * 0.5, d.cap_top(HudFont::Glass, 25.0, d.y(py + 186.0), None), &st);
            let sst = d.font(HudFont::GlassMed, 14.0, 0.5, hex(G_DIM, 1.0));
            for (k, l) in super::pause_settings::wrap_text(b, HudFont::GlassMed, &sst, text, d.d(380.0)).iter().enumerate() {
                let w = b.font_width(HudFont::GlassMed, l, &sst) - sst.tracking;
                b.font_text(HudFont::GlassMed, l, cx - w * 0.5, d.cap_top(HudFont::GlassMed, 14.0, d.y(py + 222.0 + 20.0 * k as f32), Some(20.0)), &sst);
            }
            return;
        };
        let lead = if page.page == 0 { page.rows.first().and_then(|r| r.ms) } else { ui.lead[(kind as usize).min(2)] };
        let blind = v.card.as_ref().is_some_and(|c| c.blind);
        let hid = |r: &NetRow| blind && r.ms.is_none() && matches!(kind, TableKind::Week | TableKind::Today);
        let time_cell = |r: &NetRow| if hid(r) { Cell::Chip("HIDDEN", G_ORANGE) } else { Cell::Tint(lap(r.ms), 0xffffff) };
        let place = |r: &NetRow| Cell::Tint(r.place.to_string(), G_DIM);
        let col = |x: f32| TableCol { title: "", x };
        let pt = |s: String| Cell::Tint(s, G_ORANGE);
        let head = |b: &mut Batch, items: &[(&str, f32)], y: f32| {
            for (s, x) in items {
                cap(b, d, s, d.x(px + x), d.y(py + y), hex(G_DIM, 1.0));
            }
        };
        let show = ui.focus == Focus::Table;
        let sel = ui.row.min(page.rows.len().saturating_sub(1));
        let foot = |b: &mut Batch, s: &str| {
            note(b, d, s, d.x(px + 22.0), d.y(py + 352.0));
        };
        let paging = format!("PAGE {} OF {}", page.page + 1, page.pages.max(1));
        match tab {
            W_WEEK => {
                let cols = [col(27.0), col(50.0), col(233.0), col(271.0), col(375.0), col(443.0)];
                let rows: Vec<TableRow> = page
                    .rows
                    .iter()
                    .map(|r| {
                        let driving = v.roster.iter().any(|m| m.spot == DailySpot::Driving && m.name.eq_ignore_ascii_case(&r.name));
                        TableRow {
                            cells: vec![
                                place(r),
                                Self::weekly_player(v, r, 179.0),
                                if driving { Cell::Dot(GREEN) } else { Cell::Empty },
                                time_cell(r),
                                Cell::Note(if hid(r) { "--".to_owned() } else { gap(r.ms, lead) }),
                                if r.official { Cell::Empty } else { Cell::Chip("UNOFFICIAL", RED) },
                            ],
                            none: false,
                        }
                    })
                    .collect();
                Self::glass_table(b, d, &GlassTable { rect: CENTRE, head_y: 14.0, rows_y: 34.0, row_h: 30.0, cols: &cols, rows: &rows, sel, show_sel: show }, pulse);
                head(b, &[("#", 22.0), ("DRIVER", 55.0), ("BEST LAP", 273.0), ("GAP", 377.0)], 14.0);
                foot(b, &format!("{paging} · {} RANKED{}", page.total, if blind { " · THE TOP 10 TIMES ARE HIDDEN TODAY" } else { "" }));
            }
            W_TODAY => {
                self.weekly_podium(b, d, v, page);
                let cols = [col(27.0), col(50.0), col(271.0), col(375.0), col(445.0)];
                let rows: Vec<TableRow> = page
                    .rows
                    .iter()
                    .map(|r| TableRow {
                        cells: vec![place(r), Self::weekly_player(v, r, 215.0), time_cell(r), Cell::Note(if hid(r) { "--".to_owned() } else { gap(r.ms, lead) }), if r.points > 0 { pt(format!("+{}", r.points)) } else { Cell::Note("--".to_owned()) }],
                        none: false,
                    })
                    .collect();
                Self::glass_table(b, d, &GlassTable { rect: CENTRE, head_y: 74.0, rows_y: 94.0, row_h: 30.0, cols: &cols, rows: &rows, sel, show_sel: show }, pulse);
                head(b, &[("#", 22.0), ("DRIVER", 55.0), ("BEST TODAY", 273.0), ("GAP", 377.0), ("PTS", 447.0)], 74.0);
                let day = page.day.map_or(String::new(), |n| {
                    let day = Day(i64::from(n));
                    let (_, m, dd) = day.civil();
                    format!("{} {dd} {} · ", WEEKDAYS[(day.weekday() as usize).min(6)], MONTHS[(m as usize).clamp(1, 12) - 1])
                });
                foot(b, &format!("{day}THE DAY CLOSES AT 00:00 UTC · TOP 3 GET 3-2-1 · EVERY LAP TODAY +1"));
            }
            W_LAST => {
                let cols = [col(27.0), col(50.0), col(271.0), col(375.0), col(445.0)];
                let rows: Vec<TableRow> = page
                    .rows
                    .iter()
                    .map(|r| TableRow {
                        cells: vec![place(r), Self::weekly_player(v, r, 215.0), time_cell(r), Cell::Note(gap(r.ms, lead)), if r.points > 0 { pt(format!("+{}", r.points)) } else { Cell::Note("--".to_owned()) }],
                        none: false,
                    })
                    .collect();
                Self::glass_table(b, d, &GlassTable { rect: CENTRE, head_y: 38.0, rows_y: 58.0, row_h: 28.0, cols: &cols, rows: &rows, sel, show_sel: show }, pulse);
                head(b, &[("#", 22.0), ("DRIVER", 55.0), ("BEST LAP", 273.0), ("GAP", 377.0), ("REP", 447.0)], 38.0);
                // the FINAL chip and the week
                let w = tier_chip(b, d, "FINAL", d.x(px + 20.0), d.y(py + 18.0), GREEN);
                let week = page.week.map_or(String::new(), |(_, w)| format!("WEEK {w}"));
                cap(b, d, &week, d.x(px + 20.0) + w + d.d(12.0), d.y(py + 11.0), hex(G_TEXT, 1.0));
                foot(b, &format!("{paging} · THE TOP 10 GOT 50-36-30-24-20-16-12-8-4-2"));
            }
            _ => {
                let max = if page.page == 0 { page.rows.first().map_or(0, |r| r.points) } else { ui.rep_max[usize::from(ui.rep_all)] }.max(1);
                let cols = [col(27.0), col(50.0), col(298.0), col(430.0)];
                let rows: Vec<TableRow> = page.rows.iter().map(|r| TableRow { cells: vec![place(r), Self::weekly_player(v, r, 245.0), Cell::Meter(r.points as f32 / max as f32), Cell::Right(r.points.to_string(), 70.0)], none: false }).collect();
                Self::glass_table(b, d, &GlassTable { rect: CENTRE, head_y: 42.0, rows_y: 62.0, row_h: 27.0, cols: &cols, rows: &rows, sel, show_sel: show }, pulse);
                head(b, &[("#", 22.0), ("DRIVER", 55.0), ("POINTS", 428.0)], 42.0);
                let season = match page.season {
                    Some((y, q)) if !ui.rep_all => format!("THIS SEASON · Q{q} {y}"),
                    _ => "THIS SEASON".to_owned(),
                };
                Self::glass_subtabs(b, d, (px + 19.0, py + 10.0), &[&season, "ALL-TIME"], usize::from(ui.rep_all));
                // the toggle is the R key: a click anywhere on the row steps it
                menu_hits::hit(menu_hits::MenuAct::Key(KeyCode::KeyR), [d.x(px + 10.0), d.y(py + 8.0), d.d(340.0), d.d(30.0)]);
                foot(b, &format!("{paging} · {}", if ui.rep_all { "ALL TIME" } else { "A SEASON IS 13 WEEKS" }));
            }
        }
        let _ = ph;
    }

    /// TODAY's podium: the first three places of the day as cards, 156 x 52 at (12 + 164 i, 12).
    fn weekly_podium(&self, b: &mut Batch, d: Glass, v: &DailyView, page: &TablePage) {
        let (px, py, _, _) = CENTRE;
        let lead = page.rows.first().and_then(|r| r.ms);
        for (i, r) in page.rows.iter().take(3).enumerate().filter(|_| page.page == 0) {
            let (x, y) = (px + 12.0 + 164.0 * i as f32, py + 12.0);
            let first = i == 0;
            let rr = vec::rounded_rect(d.x(x), d.y(y), d.d(156.0), d.d(52.0), d.d(9.0));
            let mut m = Mesh::default();
            if first {
                m.halo(&rr, d.d(12.0), hex(0xffbe5a, 0.16));
                m.fill(&rr, hex(0xffd27a, 0.08), d.px);
                m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(0xffd27a, 0.7), d.px);
            } else {
                m.fill(&rr, [1.0, 1.0, 1.0, 0.05], d.px);
                m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_LINE, 0.22), d.px);
            }
            b.mesh(&m);
            txt(b, d, HudFont::Glass, 26.0, 0.0, hex(if first { 0xffd27a } else { G_DIM }, 1.0), &(i + 1).to_string(), d.x(x + 10.0), d.y(y), Some(52.0));
            let col = Self::weekly_colour(v, &r.name);
            let bar = vec::rounded_rect(d.x(x + 36.0), d.y(y + 8.0), d.d(3.0), d.d(12.0), d.d(2.0));
            let mut m = Mesh::default();
            m.fill(&bar, hex(col, 1.0), d.px);
            b.mesh(&m);
            let st = d.font(HudFont::Glass, 14.0, 0.5, hex(G_TEXT, 1.0));
            let name = cut(b, &st, &r.name.to_uppercase(), d.d(156.0 - 36.0 - 9.0 - 6.0 - 30.0));
            b.font_text(HudFont::Glass, &name, d.x(x + 45.0), d.cap_top(HudFont::Glass, 14.0, d.y(y + 6.0), Some(17.0)), &st);
            if r.points > 0 {
                txt_r(b, d, HudFont::Glass, 14.0, 0.0, hex(G_ORANGE, 1.0), &format!("+{}", r.points), d.x(x + 156.0 - 9.0), d.y(y + 5.0), Some(17.0));
            }
            let time = if r.ms.is_none() { "HIDDEN".to_owned() } else { lap(r.ms) };
            txt(b, d, HudFont::Glass, 13.0, 0.5, WHITE, &time, d.x(x + 36.0), d.y(y + 27.0), Some(17.0));
            let _ = lead;
        }
    }

    // ------------------------------------------------------------ the hints

    /// The hints under the room.
    pub(super) fn weekly_hints(&self) -> Vec<(&'static [usize], &'static str)> {
        let ui = &self.multi.weekly;
        let kb = self.controls.last == Device::Keyboard;
        let mut h: Vec<(&'static [usize], &'static str)> = Vec::new();
        if ui.focus == Focus::Chat {
            h.extend([(&[2][..], "TYPE"), (&[0][..], "BACK")]);
        } else {
            h.extend([(&[4, 5][..], "TABS"), (&[9, 10][..], if ui.focus == Focus::Table { "DRIVER" } else { "MOVE" }), (&[0, 1][..], "ROOM / CHAT")]);
            if matches!(ui.focus, Focus::Start | Focus::Leave) {
                h.push((&[2], "SELECT"));
            }
            if kb {
                h.push((&[super::multi_room_draw::KIND_T], "CHAT"));
                if ui.tab == W_REP {
                    h.push((&[KIND_R], "SEASON / ALL-TIME"));
                }
            }
        }
        h.push((&[3], "LEAVE"));
        h
    }
}

/// The little triangle before a rank change (up: green, down: red) in the line whose box starts at canvas `(sx, sy)`.
pub(super) fn rank_triangle(b: &mut Batch, d: Glass, (sx, sy): (f32, f32), up: bool, col: u32) {
    let (cx, cy) = (sx + d.d(4.0), sy + d.d(7.0));
    let s = d.d(4.0);
    let path = if up { [[cx - s, cy + s * 0.7], [cx + s, cy + s * 0.7], [cx, cy - s * 0.8]] } else { [[cx - s, cy - s * 0.7], [cx + s, cy - s * 0.7], [cx, cy + s * 0.8]] };
    let mut tm = Mesh::default();
    tm.fill(&path, hex(col, 1.0), d.px);
    b.mesh(&tm);
}

/// The width of a tier chip for `text` (canvas px; `tier_chip`'s).
pub(super) fn tier_chip_width(b: &Batch, d: Glass, text: &str) -> f32 {
    let st = d.font(HudFont::Glass, 10.0, 1.0, hex(G_DIM, 1.0));
    b.font_width(HudFont::Glass, text, &st) - st.tracking + d.d(14.0)
}

/// `text` cut with an ellipsis to fit `room` canvas px in the Glass face.
pub(super) fn cut(b: &Batch, st: &FontStyle, text: &str, room: f32) -> String {
    if b.font_width(HudFont::Glass, text, st) <= room {
        return text.to_owned();
    }
    let mut s = text.to_owned();
    while !s.is_empty() && b.font_width(HudFont::Glass, &format!("{s}…"), st) > room {
        s.pop();
    }
    format!("{s}…")
}

/// `4TH`.
pub(super) fn ordinal(n: u32) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "TH",
        (_, 1) => "ST",
        (_, 2) => "ND",
        (_, 3) => "RD",
        _ => "TH",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_ordinals() {
        assert_eq!([1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111].map(ordinal), ["1ST", "2ND", "3RD", "4TH", "11TH", "12TH", "13TH", "21ST", "22ND", "101ST", "111TH"]);
    }
}
