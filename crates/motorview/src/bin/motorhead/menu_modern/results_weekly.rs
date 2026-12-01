//! REMASTER Results of a weekly run (#578 phase 6c): `weeklyResultsHTML` of `reference_materials/ui-overhaul/multi-overhaul/
//! assets/weekly.js`, from its inline styles in design px through `Glass`. The tab of `results.rs` that a run has instead of
//! the classification: the run's laps (the out lap, then one row per attempt with its VOID reason) and where the player
//! stands (week rank and its change, best lap, the gap to the leader, today's place, what the week pays now, the five
//! rows around the player).
//!
//! Data: the run's own laps are `RunResult` (`NetGame::run_over`, the sample of `--multi-state weekly-results` in
//! `WeeklyUi::demo_run`), the out lap's time the race's own sheet (the wire has the attempts only), the standing the new
//! `DailyCard` the server sends just after `RunOver` and the table pages it is asked for here (`run_results_tick`: THIS WEEK
//! page 0 for the leader's time, the page the player is on, TODAY until the player's row shows).
//!
//! Deviations from the mockup [design choice]: "NEW WEEK BEST" says WEEK BEST for the attempt that is the card's best (the
//! wire does not say what the best was before the run) and RUN BEST for the run's fastest otherwise; the number a lap's rule
//! line gives ends with the run's reason when it did not end on its own count.

use super::multi_draw::{cap, note, GREEN, NOTE};
use super::pause_settings::{glass_panel, line_h};
use super::results::{txt, txt_r, CARD, TABBAR, TABLE};
use super::weekly::*;
use super::weekly_draw::{ordinal, rank_triangle, tier_chip_width, tier_col, tier_name};
use super::table::tier_chip;
use super::*;
use motor_net::proto::{DailyCard, RunEnd, RunResult, TableKind, Void};

/// The rows the lap table shows at once (the mockup's seven).
pub(super) const RUN_ROWS: usize = 7;
/// `.c-bad` and the rank going down: the mockup's red
const RED: u32 = 0xff8a7a;
/// The standing rows under "around you".
const AROUND: usize = 5;
/// How far down TODAY is paged to find the player's row (pages of `TABLE_ROWS`).
const TODAY_PAGES: u16 = 5;

/// One line of the lap table: the out lap, or an attempt.
pub(super) struct RunRow {
    pub out: bool,
    pub n: u8,
    pub ms: Option<u32>,
    pub void: Option<Void>,
}

fn void_text(v: Void) -> &'static str {
    match v {
        Void::Respawn => "VOID \u{b7} RESPAWN",
        Void::TooShort => "VOID \u{b7} TOO SHORT",
        Void::Clock => "VOID \u{b7} CLOCK",
    }
}

/// Why a run ended when it did not run out of laps or end on the player's word: the line before the counts.
fn end_text(why: RunEnd) -> &'static str {
    match why {
        RunEnd::Done | RunEnd::Quit => "",
        RunEnd::Left => "YOU LEFT THE ROOM",
        RunEnd::LoadTimeout => "THE TRACK DID NOT LOAD IN TIME \u{b7} NO ATTEMPT USED",
        RunEnd::LapTimeout => "NO LAP FOR TOO LONG, THE RUN ENDED",
        RunEnd::WeekOver => "THE WEEK ENDED",
    }
}

/// The fastest attempt that counts.
fn run_best(rows: &[RunRow]) -> Option<u32> {
    rows.iter().filter(|r| !r.out && r.void.is_none()).filter_map(|r| r.ms).min()
}

/// The first row of the window that shows `sel` (the window moves by the least).
pub(super) fn run_window(first: usize, sel: usize) -> usize {
    if sel < first {
        sel
    } else if sel >= first + RUN_ROWS {
        sel + 1 - RUN_ROWS
    } else {
        first
    }
}

impl Game {
    /// The run this Results screen is about: the sample's, else the one `RunOver` brought.
    pub(super) fn run_result(&self) -> Option<&RunResult> {
        self.multi.weekly.demo_run.as_ref().or_else(|| self.net.as_ref().and_then(|n| n.run_over.as_ref()))
    }

    /// What the screen reads of the room: the sample's, else the connection's, whoever drives it (the lobby's player, or the
    /// flags' player of `--net-daily`).
    fn run_view(&self) -> Option<&motorview::netplay::DailyView> {
        self.multi.weekly.demo.as_ref().or_else(|| self.net.as_ref().map(|n| n.player.daily()))
    }

    fn run_card(&self) -> Option<&DailyCard> {
        self.run_view().and_then(|v| v.card.as_ref())
    }

    /// The race that ended was a weekly run (so the Results screen is this tab's).
    pub(crate) fn run_results(&self) -> bool {
        self.game_type == GameType::Multi && (self.multi.weekly.demo_run.is_some() || self.net.as_ref().is_some_and(|n| n.player.run()))
    }

    /// The lap table's lines: the out lap, then the attempts as the server counted them (until `RunOver` comes, the laps the
    /// game timed itself).
    pub(super) fn run_rows(&self) -> Vec<RunRow> {
        let local: Vec<u32> = self.results.first().and_then(|r| self.results_sheet.as_ref()?.cars.get(r.0)).map(|c| c.lap_ms.clone()).unwrap_or_default();
        let mut rows = vec![RunRow { out: true, n: 0, ms: local.first().copied(), void: None }];
        match self.run_result() {
            Some(run) => rows.extend(run.attempts.iter().map(|a| RunRow { out: false, n: a.n, ms: Some(a.ms), void: a.void })),
            None => rows.extend(local.iter().skip(1).enumerate().map(|(i, &ms)| RunRow { out: false, n: i as u8 + 1, ms: Some(ms), void: None })),
        }
        rows
    }

    /// The row the selection starts on: the run's best attempt.
    pub(super) fn run_best_row(&self) -> usize {
        let rows = self.run_rows();
        let best = run_best(&rows);
        rows.iter().position(|r| !r.out && r.void.is_none() && r.ms == best && best.is_some()).unwrap_or(0)
    }

    /// A run's results (again): the selection on the best attempt, the standing's tables asked for afresh.
    pub(crate) fn run_results_reset(&mut self) {
        self.sel = self.run_best_row();
        self.results_scroll = run_window(0, self.sel);
        (self.multi.weekly.run_lead, self.multi.weekly.run_today) = (false, 0);
    }

    /// Up / Down on the lap table: the row, the window follows.
    pub(super) fn run_step(&mut self, down: bool) {
        let n = self.run_rows().len();
        let to = if down { (self.sel + 1).min(n - 1) } else { self.sel.saturating_sub(1) };
        if to != self.sel {
            self.sel = to;
            self.results_scroll = run_window(self.results_scroll, to);
            self.ev_override = Some(ev::SELECT);
        }
    }

    // ------------------------------------------------------------ the tables

    /// Once a frame on the Results screen of a run: the tables the standing needs are asked for (the answers land in the
    /// lobby's `DailyView`, the screen reads them). One request at a time, again when it was not answered.
    pub(crate) fn run_results_tick(&mut self) {
        if self.screen != Screen::Results || !self.run_results() || self.multi.weekly.demo.is_some() {
            return;
        }
        let Some(v) = self.run_view() else { return };
        let Some(rank) = v.card.as_ref().and_then(|c| c.rank) else { return };
        let (week, today) = (v.table(TableKind::Week).map(|t| (t.page, t.rows.first().and_then(|r| r.ms))), v.table(TableKind::Today).map(|t| (t.page, t.pages, t.rows.iter().any(|r| r.me))));
        let mine = ((rank.max(1) - 1) / motor_net::proto::TABLE_ROWS as u32) as u16;
        let ui = &mut self.multi.weekly;
        if let Some((0, lead)) = week {
            ui.lead[0] = lead;
            ui.run_lead = true;
        }
        let want = if !ui.run_lead && mine > 0 {
            (TableKind::Week, 0)
        } else if week.is_none_or(|w| w.0 != mine) {
            (TableKind::Week, mine)
        } else {
            // TODAY from the top, a page further while the player's row is not on it
            if let Some((page, pages, found)) = today {
                if page == ui.run_today && !found && page + 1 < pages && page + 1 < TODAY_PAGES {
                    ui.run_today += 1;
                }
            }
            (TableKind::Today, ui.run_today)
        };
        let got = v_page(&self.run_view(), want.0);
        if got == Some(want.1) {
            return;
        }
        let clock = self.clock;
        let ui = &mut self.multi.weekly;
        if ui.asked_at(want, clock) {
            return;
        }
        ui.set_asked(want, clock);
        if let Some(n) = &mut self.net {
            n.player.ask_table(want.0, want.1);
        }
    }

    // ------------------------------------------------------------ the screen

    /// The text under the title.
    pub(super) fn run_code(&self) -> String {
        match self.run_card() {
            Some(c) => format!("WEEK {} \u{b7} {} \u{b7} WEEKLY RUN", c.week, self.track_name(c.track).to_uppercase()),
            None => "WEEKLY RUN".to_owned(),
        }
    }

    /// The tab of a run: the bar, the lap table, the standing.
    pub(super) fn run_results_tab(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let card = self.run_card();
        self.run_bar(b, d, card);
        self.run_laps(b, d, card, pulse);
        self.run_standing(b, d, card);
    }

    /// `YOUR RUN` and the challenge's line, centred in the bar (no tabs to switch).
    fn run_bar(&self, b: &mut Batch, d: Glass, card: Option<&DailyCard>) {
        let (x, y, w, h) = TABBAR;
        let mut m = Mesh::default();
        glass_card(&mut m, d, (d.x(x), d.y(y), d.d(w), d.d(h)), d.d(12.0), (0.13, 0.04), 0.36, (10.0, 26.0, 0.45), 0.35, None);
        b.mesh(&m);
        let sub = card.map_or_else(String::new, |c| {
            // #733: a wet week's weather ends the line, as in the weekly room's header
            let wet = if c.weather.wet() { format!(" \u{b7} {}", c.weather.caps()) } else { String::new() };
            format!("WEEKLY CHALLENGE \u{b7} WEEK {} \u{b7} {} \u{b7} {}{wet}", c.week, self.track_name(c.track).to_uppercase(), self.car_name_of(c.car).to_uppercase())
        });
        let st = d.font(HudFont::Glass, 19.0, 1.5, hex(G_ORANGE, 1.0));
        let tw = b.font_width(HudFont::Glass, "YOUR RUN", &st) - st.tracking;
        let sst = d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0));
        let sw = if sub.is_empty() { 0.0 } else { b.font_width(HudFont::GlassMed, &sub, &sst) - sst.tracking + d.d(14.0) };
        let lead = d.d(20.0 + 10.0);
        let mut at = d.x(x + w * 0.5) - (lead + tw + sw) * 0.5;
        Self::glass_icon(b, ui_font::icon::LIST_ORDERED, at, d.y(y + 16.0), d.d(20.0), hex(G_ORANGE, 1.0));
        at += lead;
        b.font_text(HudFont::Glass, "YOUR RUN", at, d.cap_top(HudFont::Glass, 19.0, d.y(y), Some(52.0)), &st);
        at += tw + d.d(14.0);
        if !sub.is_empty() {
            txt(b, d, HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0), &sub, at, d.y(y), Some(52.0));
        }
    }

    /// A chip of the lap table (`.chipt`): the colour's text, rim and faint ground, centred on `mid` from `x`.
    fn run_chip(b: &mut Batch, d: Glass, text: &str, x: f32, mid: f32, col: u32) {
        let st = d.font(HudFont::Glass, 11.0, 1.5, hex(col, 1.0));
        let tw = b.font_width(HudFont::Glass, text, &st) - st.tracking;
        let (w, h) = (tw + d.d(18.0), d.d(line_h(HudFont::Glass, 11.0).max(12.0) + 8.0));
        let r = vec::rounded_rect(x, mid - h * 0.5, w, h, d.d(7.0));
        let mut m = Mesh::default();
        m.fill(&r, hex(if col == RED { 0x3c0a0a } else { col }, if col == RED { 0.35 } else { 0.10 }), d.px);
        m.stroke(&r, true, d.w(1.0), Ends::Round, hex(col, 0.6), d.px);
        b.mesh(&m);
        b.font_text(HudFont::Glass, text, x + d.d(9.0), d.cap_top(HudFont::Glass, 11.0, mid - h * 0.5, Some(h / d.d(1.0))), &st);
    }

    /// The left panel: the headings, the seven rows of the window, the rule line.
    fn run_laps(&self, b: &mut Batch, d: Glass, card: Option<&DailyCard>, pulse: f32) {
        let (px, py, pw, ph) = TABLE;
        let mut m = Mesh::default();
        glass_panel(&mut m, d, (d.x(px), d.y(py), d.d(pw), d.d(ph)));
        b.mesh(&m);
        let (ix, iy) = (px + 1.0, py + 1.0);
        let (dim, white) = (hex(G_DIM, 1.0), hex(0xffffff, 1.0));
        for (name, x) in [("LAP", 32.0), ("TIME", 136.0), ("VS BEST", 310.0)] {
            txt(b, d, HudFont::GlassMed, 11.0, 1.5, dim, name, d.x(ix + x), d.y(iy + 14.0), None);
        }
        let rows = self.run_rows();
        let best = run_best(&rows);
        let week_best = card.and_then(|c| c.best_ms);
        let first = self.results_scroll.min(rows.len().saturating_sub(RUN_ROWS));
        for (k, row) in rows.iter().enumerate().skip(first).take(RUN_ROWS) {
            let kk = k - first;
            let on = k == self.sel;
            let top = d.y(iy + 34.0 + 41.0 * kk as f32);
            Self::row_ground(b, d, (ix + 10.0, 738.0, 38.0), top, kk > 0, (false, on, kk > 0 && k - 1 == self.sel), pulse);
            let (ox, oy, lh) = (d.x(ix + 11.0), top + d.d(1.0), Some(36.0));
            let mid = oy + d.d(18.0);
            let bad = row.void.is_some();
            if row.out {
                txt(b, d, HudFont::Glass, 14.0, 1.5, dim, "OUT", ox + d.d(20.0), oy, lh);
            } else {
                txt(b, d, HudFont::Glass, 19.0, 0.0, white, &row.n.to_string(), ox + d.d(20.0), oy, lh);
            }
            let (time, col) = match (row.ms, bad) {
                (Some(ms), false) => (lap(Some(ms)), if row.out { dim } else { white }),
                _ => ("--:--.---".to_owned(), hex(0xbfe3f3, 0.4)),
            };
            txt(b, d, HudFont::GlassMed, 17.0, 0.5, col, &time, ox + d.d(116.0), oy, lh);
            let vs = match (row.ms, best, bad || row.out) {
                (Some(ms), Some(bs), false) if ms == bs => ("BEST".to_owned(), hex(G_S1, 1.0)),
                (Some(ms), Some(bs), false) => (format!("+{}.{:03}", (ms - bs) / 1000, (ms - bs) % 1000), dim),
                _ => ("--".to_owned(), dim),
            };
            txt(b, d, HudFont::GlassMed, 14.0, 1.0, vs.1, &vs.0, ox + d.d(290.0), oy, lh);
            let at = ox + d.d(450.0);
            if row.out {
                Self::run_chip(b, d, "OUT LAP \u{b7} NOT TIMED", at, mid, G_S1);
            } else if let Some(v) = row.void {
                Self::run_chip(b, d, void_text(v), at, mid, RED);
            } else if row.ms.is_some() && row.ms == best {
                Self::run_chip(b, d, if row.ms == week_best { "WEEK BEST" } else { "RUN BEST" }, at, mid, GREEN);
            }
        }
        // the rules and the counts
        let tries: Vec<&RunRow> = rows.iter().filter(|r| !r.out).collect();
        let counted = tries.iter().filter(|r| r.void.is_none()).count();
        let left = card.map_or(String::new(), |c| format!(", {} ATTEMPT{} LEFT", c.available, if c.available == 1 { "" } else { "S" }));
        let counts = match self.run_result() {
            Some(run) => format!("{counted} OF {} COUNTED{left}", tries.len().max(usize::from(run.laps_done.saturating_sub(1)))),
            None => "THE SERVER'S COUNT FOLLOWS".to_owned(),
        };
        let why = self.run_result().map_or("", |r| end_text(r.why));
        let rules = if why.is_empty() { "THE OUT LAP IS FREE \u{b7} EACH LAP AFTER IT USED ONE ATTEMPT \u{b7} A RESPAWN VOIDS ITS LAP" } else { why };
        note(b, d, &format!("{rules} \u{b7} {counts}"), d.x(ix + 21.0), d.y(iy + 336.0));
    }

    /// The right panel: where the run left the player.
    fn run_standing(&self, b: &mut Batch, d: Glass, card: Option<&DailyCard>) {
        let (px, py, pw, ph) = CARD;
        let mut m = Mesh::default();
        glass_panel(&mut m, d, (d.x(px), d.y(py), d.d(pw), d.d(ph)));
        b.mesh(&m);
        let (ix, iy) = (px + 1.0, py + 1.0);
        let (dim, white) = (hex(G_DIM, 1.0), hex(0xffffff, 1.0));
        let Some(c) = card else {
            note(b, d, "THE STANDING COMES FROM THE SERVER", d.x(ix + 20.0), d.y(iy + 20.0));
            return;
        };
        let v = self.run_view();
        let week = v.and_then(|v| v.table(TableKind::Week));
        let me_row = week.and_then(|t| t.rows.iter().position(|r| r.me));
        let left = d.x(ix + 20.0);
        let dash = |b: &mut Batch, top: f32| {
            let mut m = Mesh::default();
            m.dashed([left, d.y(iy + top)], [left + d.d(336.0), d.y(iy + top)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
            b.mesh(&m);
        };
        // the rank, its change, the tier
        cap(b, d, "THIS WEEK", left, d.y(iy + 14.0), dim);
        let rank = c.rank.map_or_else(|| "--".to_owned(), ordinal);
        let mut x = left + txt(b, d, HudFont::Glass, 40.0, 0.5, white, &rank, left, d.y(iy + 26.0), Some(44.0));
        if c.rank.is_some() {
            x += d.d(10.0);
            x += txt(b, d, HudFont::GlassMed, 13.0, 1.0, dim, &format!("OF {}", c.ranked), x, d.y(iy + 26.0), Some(44.0)) + d.d(10.0);
            let (text, col, up) = match (c.rank, c.change) {
                (Some(r), Some(n)) if n > 0 => (format!("{n} FROM {}", ordinal(r + n as u32)), Some(GREEN), true),
                (Some(r), Some(n)) if n < 0 => (format!("{} FROM {}", -n, ordinal(r.saturating_sub((-n) as u32).max(1))), Some(RED), false),
                (Some(_), None) if c.blind => ("POSITION ONLY".to_owned(), None, false),
                _ => (String::new(), None, false),
            };
            if let Some(col) = col {
                rank_triangle(b, d, (x, d.y(iy + 40.0)), up, col);
                x += d.d(14.0);
            }
            txt(b, d, HudFont::GlassMed, 13.0, 1.0, col.map_or(NOTE, |c| hex(c, 1.0)), &text, x, d.y(iy + 26.0), Some(44.0));
        }
        let name = tier_name(c.tier);
        tier_chip(b, d, &name, d.x(ix + 356.0) - tier_chip_width(b, d, &name), d.y(iy + 24.0), tier_col(c.tier));
        dash(b, 70.0);
        // the four numbers
        let kv = |b: &mut Batch, x: f32, top: f32, caption: &str, val: &str, of: &str| {
            cap(b, d, caption, d.x(ix + x), d.y(iy + top), dim);
            let w = txt(b, d, HudFont::Glass, 20.0, 0.5, white, val, d.x(ix + x), d.y(iy + top + 15.0), Some(24.0));
            if !of.is_empty() {
                txt(b, d, HudFont::GlassMed, 13.0, 1.0, dim, of, d.x(ix + x) + w + d.d(6.0), d.y(iy + top + 15.0), Some(24.0));
            }
        };
        kv(b, 20.0, 80.0, "YOUR BEST", &lap(c.best_ms), "");
        let lead = self.multi.weekly.lead[0];
        let behind = match (c.rank, c.best_ms) {
            (Some(1), _) => ("LEADING".to_owned(), c.leader_gap_ms.map_or(String::new(), |g| format!("BY {}.{:03}", g / 1000, g % 1000))),
            (Some(_), ms) => (gap(ms, lead), String::new()),
            _ => ("--".to_owned(), String::new()),
        };
        kv(b, 196.0, 80.0, "BEHIND THE LEADER", &behind.0, &behind.1);
        let today = v.and_then(|v| v.table(TableKind::Today)).and_then(|t| t.rows.iter().find(|r| r.me));
        let (today_val, today_of) = match today {
            Some(r) if r.points > 0 => (ordinal(r.place), format!("\u{b7} +{} AT 00:00", r.points)),
            Some(r) => (ordinal(r.place), String::new()),
            None => ("--".to_owned(), String::new()),
        };
        kv(b, 20.0, 128.0, "TODAY", &today_val, &today_of);
        let pays = me_row.and_then(|i| week.map(|t| t.rows[i].points));
        kv(b, 196.0, 128.0, "IF THE WEEK CLOSED NOW", &pays.map_or_else(|| "--".to_owned(), |p| format!("+{p}")), "REPUTATION");
        dash(b, 182.0);
        // the rows around the player
        cap(b, d, "THIS WEEK \u{b7} AROUND YOU", left, d.y(iy + 194.0), dim);
        match (week, me_row) {
            (Some(t), Some(i)) => {
                let from = i.saturating_sub(AROUND / 2).min(t.rows.len().saturating_sub(AROUND));
                for (k, r) in t.rows.iter().skip(from).take(AROUND).enumerate() {
                    let ry = iy + 222.0 + 27.0 * k as f32;
                    self.run_around(b, d, (ix + 14.0, ry, pw - 2.0 - 28.0), r, v);
                }
            }
            _ if c.rank.is_none() => {
                note(b, d, "NO COUNTED LAP YET THIS WEEK", left, d.y(iy + 224.0));
            }
            _ => {
                note(b, d, "ASKING THE SERVER", left, d.y(iy + 224.0));
            }
        }
        let _ = ph;
    }

    /// `.wr`: a standing row, 25 design px high from `(x, y)`: the place, the colour bar, the name (YOU), the time.
    fn run_around(&self, b: &mut Batch, d: Glass, (x, y, w): (f32, f32, f32), r: &motor_net::proto::TableRow, v: Option<&motorview::netplay::DailyView>) {
        let (rx, ry) = (d.x(x), d.y(y));
        let mid = ry + d.d(12.5);
        if r.me {
            let rr = vec::rounded_rect(rx, ry, d.d(w), d.d(25.0), d.d(6.0));
            let mut m = Mesh::default();
            m.fill(&rr, hex(G_S1, 0.10), d.px);
            m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_S1, 0.45), d.px);
            b.mesh(&m);
        }
        let place = r.place.to_string();
        txt_r(b, d, HudFont::Glass, 14.0, 0.0, hex(G_DIM, 1.0), &place, rx + d.d(16.0), ry, Some(25.0));
        let col = v.map_or(0xc79bff, |v| Self::weekly_colour(v, &r.name));
        let bar = vec::rounded_rect(rx + d.d(24.0), mid - d.d(8.0), d.d(4.0), d.d(16.0), d.d(2.0));
        let mut m = Mesh::default();
        m.halo(&bar, d.d(6.0), hex(col, 0.7));
        m.fill(&bar, hex(col, 1.0), d.px);
        b.mesh(&m);
        let nx = rx + d.d(36.0);
        let time = r.ms.map_or("HIDDEN".to_owned(), |ms| lap(Some(ms)));
        let tst = d.font(HudFont::Glass, 12.0, 1.2, hex(G_DIM, 1.0));
        let tw = b.font_width(HudFont::Glass, &time, &tst) - tst.tracking;
        let st = d.font(HudFont::Glass, 15.0, 0.5, hex(if r.me { 0xffffff } else { G_TEXT }, 1.0));
        let name = super::weekly_draw::cut(b, &st, &r.name.to_uppercase(), d.d(w - 36.0 - 8.0 - 34.0) - tw);
        let adv = b.font_text(HudFont::Glass, &name, nx, d.cap_top(HudFont::Glass, 15.0, ry, Some(25.0)), &st);
        if r.me {
            txt(b, d, HudFont::Glass, 10.0, 1.5, hex(G_S1, 1.0), "YOU", nx + adv + d.d(8.0), ry + d.d(4.0), Some(16.0));
        }
        b.font_text(HudFont::Glass, &time, rx + d.d(w) - tw - d.d(10.0), d.cap_top(HudFont::Glass, 12.0, ry, Some(25.0)), &tst);
    }
}

/// The page of `kind` that came, if one did.
fn v_page(v: &Option<&motorview::netplay::DailyView>, kind: TableKind) -> Option<u16> {
    v.as_ref()?.table(kind).map(|t| t.page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_follows_the_selection() {
        assert_eq!(run_window(0, 3), 0);
        assert_eq!(run_window(0, RUN_ROWS), 1);
        assert_eq!(run_window(5, 2), 2);
        assert_eq!(run_window(2, 8), 2);
        assert_eq!(run_window(2, 9), 3);
    }

    #[test]
    fn a_voided_attempt_is_no_best() {
        let row = |n, ms, void| RunRow { out: false, n, ms: Some(ms), void };
        let rows = [RunRow { out: true, n: 0, ms: Some(5), void: None }, row(1, 71_433, None), row(2, 70_000, Some(Void::Respawn)), row(3, 72_087, None)];
        assert_eq!(run_best(&rows), Some(71_433));
    }
}
