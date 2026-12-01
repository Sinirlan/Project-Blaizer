//! REMASTER Multi page, the drawing (#7 phase 5 part a): `lobby.html` and `assets/multi.css` of
//! `reference_materials/ui-overhaul/multi-overhaul/`, 1:1 from their inline styles in design px through `Glass`:
//! the pause menu's tab bar over INTERNET (server card, two slot cards, the session table), HOST ON THIS PC and DIRECT
//! (a rows card, an info card, an action slot), and the requesters (create, password, refusals, waiting). The logic
//! is `multi.rs`.
//!
//! Deviations from the mockup [design choice]: the hint keys and footers say ENTER where the mockup has the return
//! arrow (the fonts have no arrows); a password is always drawn as dots, also while it is typed; the password
//! requester is typed into at once. The room (part b) is `multi_room_draw.rs`.

use super::multi::*;
use super::multi_servers::SRV_FIELDS;
use super::pause_settings::{line_h, wrap_text, PauseItem, PauseRow, PauseVal};
use super::personal::sel_rim;
use super::requester::{req_card_rim, wrap_runs};
use super::results::txt;
use super::*;
use motor_net::proto::{Phase, MAX_PLAYERS};

const TAB_NAMES: [(&str, char); TABS] = [("INTERNET", ui_font::icon::GLOBE), ("HOST ON THIS PC", ui_font::icon::MONITOR), ("DIRECT", ui_font::icon::PLUG)];

/// The cards (design px).
pub(super) const SERVER_CARD: (f32, f32, f32, f32) = (62.0, 228.0, 270.0, 220.0);
const CREATE_SLOT: (f32, f32, f32, f32) = (62.0, 460.0, 270.0, 64.0);
const REFRESH_SLOT: (f32, f32, f32, f32) = (62.0, 536.0, 270.0, 64.0);
const LIST_PANEL: (f32, f32, f32, f32) = (352.0, 228.0, 866.0, 372.0);
const FORM_CARD: (f32, f32, f32, f32) = (62.0, 228.0, 560.0, 372.0);
const SIDE_CARD: (f32, f32, f32, f32) = (642.0, 228.0, 576.0, 295.0);
const ACTION_SLOT: (f32, f32, f32, f32) = (642.0, 536.0, 576.0, 64.0);

/// `.note`: a small caption in the dim blue at .75.
pub(super) const NOTE: [f32; 4] = [143.0 / 255.0, 181.0 / 255.0, 201.0 / 255.0, 0.75];
pub(super) const GREEN: u32 = 0x7cf0a8;
pub(super) const AMBER: u32 = 0xffc35a;
pub(super) const RED: u32 = 0xff7a6a;
/// The refusals' accent (`.card.req.bad`, the icon `#ff8a7a`).
pub(super) const BAD_ICON: u32 = 0xff8a7a;

pub(super) fn rect(d: Glass, (x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    (d.x(x), d.y(y), d.d(w), d.d(h))
}

/// A password as dots.
fn dots(s: &str) -> String {
    "\u{2022}".repeat(s.chars().count())
}

/// `.cap`: GlassMed 11 / 1.5, upper case, at (x, top) in canvas px.
pub(super) fn cap(b: &mut Batch, d: Glass, s: &str, x: f32, top: f32, col: [f32; 4]) -> f32 {
    txt(b, d, HudFont::GlassMed, 11.0, 1.5, col, s, x, top, None)
}

/// `.note`: GlassMed 11 / 1, the paler blue.
pub(super) fn note(b: &mut Batch, d: Glass, s: &str, x: f32, top: f32) -> f32 {
    txt(b, d, HudFont::GlassMed, 11.0, 1.0, NOTE, s, x, top, None)
}

/// A status dot (`.dot`, 8 px): the colour with its glow; amber blinks.
pub(super) fn dot(m: &mut Mesh, d: Glass, c: [f32; 2], col: u32, a: f32) {
    m.halo(&circle(c, d.d(4.0)), d.d(8.0), hex(col, 0.8 * a));
    m.fill(&circle(c, d.d(4.0)), hex(col, a), d.px);
}

/// `.chipt`: the state chips, blue in the lobby and orange for a race (`lobby` = blue). Returns the width.
pub(super) fn chip(b: &mut Batch, d: Glass, text: &str, x: f32, mid: f32, lobby: bool) -> f32 {
    let st = d.font(HudFont::Glass, 11.0, 1.5, hex(if lobby { G_S1 } else { G_ORANGE }, 1.0));
    let (tw, h) = (b.font_width(HudFont::Glass, text, &st) - st.tracking, d.d(line_h(HudFont::Glass, 11.0).max(12.0) + 6.0 + 2.0));
    let w = tw + d.d(16.0 + 2.0);
    let r = vec::rounded_rect(x, mid - h * 0.5, w, h, d.d(7.0));
    let mut m = Mesh::default();
    m.fill(&r, if lobby { hex(G_S1, 0.10) } else { hex(0x0a1626, 1.0) }, d.px);
    m.stroke(&r, true, d.w(1.0), Ends::Round, if lobby { hex(G_S1, 0.55) } else { hex(G_ORANGE, 0.6) }, d.px);
    b.mesh(&m);
    b.font_text(HudFont::Glass, text, x + d.d(9.0), d.cap_top(HudFont::Glass, 11.0, mid - h * 0.5, Some(h / d.d(1.0))), &st);
    w
}

/// A glass card at design `r`; `a` fades it, `border` is the rim's alpha (.36, parked .55).
#[allow(dead_code)]
fn card(b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), a: f32, border: f32) {
    let mut m = Mesh::default();
    glass_card(&mut m, d, rect(d, r), d.d(12.0), (0.13 * a, 0.04 * a), border * a, (10.0, 26.0, 0.45 * a), 0.35 * a, None);
    b.mesh(&m);
}

/// A panel (`.card.panel`) with the rim of `border`.
pub(super) fn panel(b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), border: f32) {
    let (x, y, w, h) = rect(d, r);
    let mut m = Mesh::default();
    m.fill(&vec::rounded_rect(x, y, w, h, d.d(12.0)), [6.0 / 255.0, 14.0 / 255.0, 28.0 / 255.0, 0.38], d.px);
    glass_card(&mut m, d, (x, y, w, h), d.d(12.0), (0.11, 0.03), border, (10.0, 26.0, 0.45), 0.35, None);
    b.mesh(&m);
}

impl Game {
    /// The frost rectangles of the hologram: the plate, the tab bar and the cards of the tab.
    pub(super) fn multi_cards(&self, d: Glass) -> Vec<(f32, f32, f32, f32, f32)> {
        let plate = (d.r(1021.0), d.t(GLASS_PLATE_TOP), d.d(234.0), d.d(119.0));
        let body: Vec<(f32, f32, f32, f32)> = match self.multi.tab {
            _ if self.in_room() => super::multi_room_draw::room_rects(),
            _ if self.in_weekly() => super::weekly_draw::weekly_rects(),
            INTERNET if self.weekly_card_shown() => vec![SERVER_CARD, CREATE_SLOT, REFRESH_SLOT, super::weekly_draw::CARD, self.list_geometry().0],
            INTERNET => vec![SERVER_CARD, CREATE_SLOT, REFRESH_SLOT, LIST_PANEL],
            _ => vec![FORM_CARD, SIDE_CARD, ACTION_SLOT],
        };
        [plate, (d.x(62.0), d.y(160.0), d.d(1156.0), d.d(52.0))].into_iter().chain(body.into_iter().map(|r| rect(d, r))).map(|(x, y, w, h)| (x, y, w, h, d.d(12.0))).collect()
    }

    /// REMASTER Multi page (#7): the Glass frame, the tab bar and the tab's body over the hologram.
    pub(crate) fn multi_modern(&self, size: (u32, u32)) -> Vec<Layer> {
        let canvas = Canvas::hud(size);
        let px = 1.0 / canvas.transform(size).0;
        let d = Glass::new(&canvas, px);
        let cards = self.multi_cards(d);
        let back = self.ui_in(Batch::sharp_text(&self.assets, canvas, 1.0), |_, b| Self::glass_backdrop(b, d));
        let front = self.ui_in(Batch::sharp_text(&self.assets, canvas, 1.0), |g, b| g.multi_front(b, d));
        let mut out = vec![back];
        out.extend(self.hologram(size, None, &cards));
        out.push(front);
        out
    }

    fn multi_front(&self, b: &mut Batch, d: Glass) {
        let m = &self.multi;
        let pulse = 0.5 - 0.5 * (self.t * TAU / 1.1).cos();
        let room = self.room_view().map(|v| (v.room.name.to_uppercase(), v.room.players.len(), v.room.track));
        let weekly = self.in_weekly();
        let online = matches!(m.status, Status::Online(_)) || room.is_some() || weekly;
        let tab = m.tab.min(TABS - 1);
        let mut header = format!("MULTIPLAYER // {}", TAB_NAMES[tab].0);
        if tab == INTERNET && !self.settings.net_server.is_empty() {
            header = format!("{header} // {}", self.settings.net_server.to_uppercase());
        }
        let code = match &room {
            Some((name, n, track)) => {
                header = format!("MULTIPLAYER // ROOM // {name}");
                format!("{n}/{MAX_PLAYERS} · {}", self.track_name(*track))
            }
            None => "88-137:59".to_owned(),
        };
        // #578: the weekly room's header and the week under the title
        let (header, code) = if weekly { self.weekly_header() } else { (header, code) };
        Self::glass_overlays(b, d);
        Self::glass_furniture(b, d, self.t, &header, if online { "ONLINE" } else { "OFFLINE" }, GlassRules::None);
        // "multi" at 74 px is wider than the 410 design px before the header line: the mockup sets it at 62 (`.title.mid`)
        Self::glass_title_sized(b, d, "multi", &code, Some((62.0, 31.0)));
        Self::glass_plate(b, d, (d.r(1021.0), d.t(GLASS_PLATE_TOP), d.d(234.0), d.d(119.0)), "187-C-35", "MULTISCREEN");
        Self::glass_version(b, d);
        if room.is_some() {
            self.room_body(b, d, pulse);
        } else if weekly {
            self.weekly_body(b, d, pulse);
        } else {
            self.glass_tabbar(b, d, &TAB_NAMES, tab);
            match tab {
                INTERNET => self.internet_tab(b, d, pulse),
                HOST => self.host_tab(b, d, pulse),
                _ => self.direct_tab(b, d, pulse),
            }
        }
        self.multi_modal_draw(b, d, pulse);
        if !self.asking() {
            self.multi_hints(b, d);
        }
    }

    // ------------------------------------------------------------ the pieces

    /// `.slot`: a glass card with an icon, a title and a line under it. `sel` = the orange rim, `dim` = .4.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn slot_card(&self, b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), icon: char, title: &str, sub: &str, (sel, dim): (bool, bool), pulse: f32) {
        let a = if dim { 0.4 } else { 1.0 };
        let (x, y, _, _) = r;
        let mut m = Mesh::default();
        glass_card(&mut m, d, rect(d, r), d.d(12.0), (0.13 * a, 0.04 * a), 0.36 * a, (10.0, 26.0, 0.45 * a), 0.35 * a, None);
        if sel {
            sel_rim(&mut m, d, rect(d, r), pulse, a);
        }
        b.mesh(&m);
        Self::glass_icon(b, icon, d.x(x + 16.0), d.y(y + 19.0), d.d(26.0), hex(if sel { G_ORANGE } else { G_DIM }, a));
        txt(b, d, HudFont::Glass, 20.0, 1.0, hex(if sel { G_ORANGE } else { G_TEXT }, a), title, d.x(x + 56.0), d.y(y + 9.0), None);
        let st = d.font(HudFont::GlassMed, 13.0, 0.5, hex(G_DIM, a));
        let room = d.d(r.2 - 56.0 - 12.0);
        let text = fit(b, &st, sub, room);
        b.font_text(HudFont::GlassMed, &text, d.x(x + 56.0), d.cap_top(HudFont::GlassMed, 13.0, d.y(y + 36.0), None), &st);
    }

    /// The text rows of a session form (`sessionRows`): name, password, players to start, track, laps, the data check
/// (#7 phase 6c, not in the mockup) and the extra cars (#705).
    fn form_items(&self, f: &SessionForm, ids: [usize; 2]) -> Vec<PauseItem> {
        let typing = |id: usize| self.typing(id);
        let tracks: Vec<String> = (1..=motor_net::proto::TRACK_MAX).map(|n| self.tracks.iter().find(|t| u32::from(n) == t.n).map_or(n.to_string(), |t| t.name.to_uppercase())).collect();
        let row = |label: &str, help: &str, val: PauseVal| PauseItem::Row(PauseRow { label: label.to_owned(), help: help.to_owned(), val, dim: 1.0, sub: false });
        vec![
            row("Session name", "The name in the session list. Up to 24 characters.", PauseVal::Text { hint: None, value: f.name.clone(), max: SESSION_NAME_MAX, edit: self.edit_at(typing(ids[0]), ids[0], &f.name) }),
            row("Password", "Players must type this to join. Empty: anyone can join.", PauseVal::Text { hint: None, value: dots(&f.pw), max: PW_MAX, edit: self.edit_at(typing(ids[1]), ids[1], &f.pw) }),
            row("Players to start", "The race loads 5 s after everybody is ready, once at least this many are in the room.", PauseVal::Choice((2..=MAX_PLAYERS).map(|n| n.to_string()).collect(), usize::from(f.min.clamp(2, MAX_PLAYERS as u8)) - 2)),
            row("Track", "The circuit. You can change it in the room; that un-readies everybody.", PauseVal::Choice(tracks, usize::from(f.track.clamp(1, motor_net::proto::TRACK_MAX)) - 1)),
            row("Laps", "Laps of the race, 1 to 99. Changeable in the room.", PauseVal::Choice((1..=motor_net::proto::LAPS_MAX).map(|n| n.to_string()).collect(), usize::from(f.laps.clamp(1, motor_net::proto::LAPS_MAX)) - 1)),
            row(
                "Data check",
                "WARN lets a game with other track or car files or physics tuning join, with a mark in the room. REFUSE keeps it out.",
                PauseVal::Choice(vec!["WARN".into(), "REFUSE".into()], usize::from(f.strict)),
            ),
            row(
                "Extra cars",
                "The Dominator, Python Menace, Venom and SuperBee. OFF keeps them out of this session, whoever has them. You can change it in the room.",
                PauseVal::Choice(vec!["ALLOWED".into(), "OFF".into()], usize::from(!f.extra_cars)),
            ),
        ]
    }

    pub(super) fn typing(&self, id: usize) -> bool {
        matches!(&self.editing, Some((r, _)) if *r == id)
    }

    // ------------------------------------------------------------ INTERNET

    fn internet_tab(&self, b: &mut Batch, d: Glass, pulse: f32) {
        use menu_hits::{hit, design, MenuAct, RowAct};
        let m = &self.multi;
        let left = !m.list_focus;
        let st = &m.status;
        let none = self.settings.net_server.is_empty();
        let online = self.multi_online();
        let n = self.servers().len();
        // REMASTER (#621): the SERVERS card (the saved servers, one open at a time); CREATE and REFRESH come after the
        // servers and ADD SERVER in the left column
        self.servers_card(b, d, pulse);
        hit(MenuAct::Row { i: n + 1, act: RowAct::Enter }, design(d, CREATE_SLOT));
        hit(MenuAct::Row { i: n + 2, act: RowAct::Enter }, design(d, REFRESH_SLOT));
        self.slot_card(b, d, CREATE_SLOT, ui_font::icon::PLUS, "CREATE SESSION", "A NEW ROOM ON THIS SERVER", (left && m.isel == n + 1, !online), pulse);
        let age = match (st, m.list_at) {
            (Status::Connecting, _) => "ASKING THE SERVER…".to_owned(),
            (_, Some(at)) => format!("LIST UPDATED {} S AGO", (self.clock - at).max(0.0) as u32),
            _ if !none => "TRY THIS SERVER AGAIN".to_owned(),
            _ => "ASK THE SERVER AGAIN".to_owned(),
        };
        self.slot_card(b, d, REFRESH_SLOT, ui_font::icon::REFRESH, "REFRESH", &age, (left && m.isel == n + 2, none), pulse);
        if self.weekly_card_shown() {
            self.weekly_card_draw(b, d, pulse);
        }
        self.session_panel(b, d, pulse);
    }

    /// The session panel's rectangle and the sessions on a page: the pinned weekly card (#578) takes the panel's top.
    pub(super) fn list_geometry(&self) -> ((f32, f32, f32, f32), usize) {
        if self.weekly_card_shown() {
            ((352.0, 336.0, 866.0, 264.0), 4)
        } else {
            (LIST_PANEL, PAGE)
        }
    }

    /// The panel of the Internet tab: the open server's header strip over the session table, or a message while there
    /// is no list (#621: rows from 90 / 84 under the header, `lobby.html` `internetHTML`).
    fn session_panel(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let m = &self.multi;
        let weekly = self.weekly_card_shown();
        let (list_panel, per_page) = self.list_geometry();
        let (px_, py, pw, ph) = list_panel;
        panel(b, d, list_panel, if m.list_focus && !m.card_focus { 0.36 } else { 0.55 });
        let head = !self.servers().is_empty();
        if head {
            self.server_header(b, d, (px_, py, pw));
        }
        // the LAN games' sessions (#411) first, then the server's
        let rows = self.list_rows();
        if rows.is_empty() {
            let (icon, icol, title, text) = self.server_message();
            let st = d.font(HudFont::GlassMed, 15.0, 0.5, hex(G_DIM, 1.0));
            let lines = wrap_text(b, HudFont::GlassMed, &st, &text, d.d(540.0));
            let th = line_h(HudFont::Glass, 25.0);
            let total = 34.0 + 12.0 + th + 12.0 + 20.0 * lines.len() as f32;
            // under the header strip, which takes 58 design px
            let (y0, h0) = if head { (py + 58.0, ph - 58.0) } else { (py, ph) };
            let top = y0 + (h0 - total) * 0.5;
            let cx = d.x(px_ + pw * 0.5);
            Self::glass_icon(b, icon, cx - d.d(17.0), d.y(top), d.d(34.0), icol);
            let lst = d.font(HudFont::Glass, 25.0, 0.5, WHITE);
            let lw = b.font_width(HudFont::Glass, &title, &lst) - lst.tracking;
            b.font_text(HudFont::Glass, &title, cx - lw * 0.5, d.cap_top(HudFont::Glass, 25.0, d.y(top + 34.0 + 12.0), None), &lst);
            for (k, l) in lines.iter().enumerate() {
                let w = b.font_width(HudFont::GlassMed, l, &st) - st.tracking;
                b.font_text(HudFont::GlassMed, l, cx - w * 0.5, d.cap_top(HudFont::GlassMed, 15.0, d.y(top + 34.0 + 12.0 + th + 12.0 + 20.0 * k as f32), Some(20.0)), &st);
            }
            return;
        }
        // the headings, the rows and the foot's rule: the pinned weekly card leaves room for four rows
        let (cy, ry, step, fy) = if weekly { (64.0, 84.0, 35.0, 230.0) } else { (68.0, 90.0, 37.0, 330.0) };
        for (name, x) in [("SESSION", 52.0), ("TRACK", 344.0), ("LAPS", 512.0), ("PLAYERS", 580.0), ("STATE", 724.0)] {
            txt(b, d, HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0), name, d.x(px_ + x + 10.0), d.y(py + cy), None);
        }
        let n = rows.len();
        let page = m.list.min(n - 1) / per_page;
        let sel_row = m.list.min(n - 1);
        let on_list = m.list_focus && !m.card_focus;
        for (k, row) in rows.iter().enumerate().skip(page * per_page).take(per_page) {
            let y = py + ry + (k - page * per_page) as f32 * step;
            // REMASTER (#557): a click selects the session, a click on the selected one joins it
            menu_hits::hit(menu_hits::MenuAct::Row { i: menu_hits::BASE + k, act: menu_hits::RowAct::Open }, menu_hits::design(d, (px_ + 10.0, y, 846.0, step - 1.0)));
            self.session_row(b, d, row, (px_ + 10.0, y, step - 1.0), (on_list && k == sel_row, k > page * per_page && !(on_list && (k == sel_row || k - 1 == sel_row))), pulse);
        }
        // the foot: a dashed rule and what Enter does on the selected session
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(px_ + 20.0), d.y(py + fy)], [d.x(px_ + 20.0 + 826.0), d.y(py + fy)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        let (s, lan) = (rows[sel_row].s, rows[sel_row].lan);
        let foot = if !on_list {
            format!("PAGE {} OF {} · {per_page} SESSIONS PER PAGE", page + 1, n.div_ceil(per_page))
        } else if lan.is_some_and(|h| !h.compatible) {
            "OTHER VERSION · EVERY PLAYER NEEDS THE SAME BUILD".to_owned()
        } else if usize::from(s.players) >= usize::from(s.max_players) {
            format!("{} IS FULL", s.name.to_uppercase())
        } else if s.phase != Phase::Lobby {
            "A RACE IS ON · YOU WAIT IN THE ROOM FOR THE NEXT ONE".to_owned()
        } else if s.locked {
            "LOCKED · ENTER ASKS FOR THE PASSWORD".to_owned()
        } else if let Some(h) = lan {
            format!("ON YOUR NETWORK AT {} · ENTER JOINS", h.addr)
        } else {
            "ENTER JOINS · YOU PICK YOUR CAR IN THE ROOM".to_owned()
        };
        note(b, d, &foot, d.x(px_ + 22.0), d.y(py + fy + 14.0));
    }

    /// `.tr`: one session of the table, 846 x 36 at (x, y) design px. `sel` = the orange rim; `rule` = the hairline above.
    /// A LAN game's session (#411, `row.lan`) has the LAN chip after its name; one of another version is dimmed.
    fn session_row(&self, b: &mut Batch, d: Glass, row: &ListRow, (x, y, h): (f32, f32, f32), (sel, rule): (bool, bool), pulse: f32) {
        let (s, lan) = (row.s, row.lan);
        let (rx, ry, rw, rh) = (d.x(x), d.y(y), d.d(846.0), d.d(h));
        let mut m = Mesh::default();
        if sel {
            let r = vec::rounded_rect(rx, ry, rw, rh, d.d(9.0));
            m.halo(&r, d.d(10.0), hex(G_ORANGE, 0.3 + 0.2 * pulse));
            m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 1.0), d.px);
        } else if rule {
            m.stroke(&[[rx + d.d(8.0), ry - d.d(2.0)], [rx + rw - d.d(8.0), ry - d.d(2.0)]], false, d.w(1.0), Ends::Butt, hex(G_LINE, 0.08), d.px);
        }
        b.mesh(&m);
        let mid = ry + rh * 0.5;
        if s.locked {
            Self::glass_icon(b, ui_font::icon::LOCK, rx + d.d(8.0), mid - d.d(8.0), d.d(16.0), hex(G_DIM, 1.0));
        }
        let track = self.tracks.iter().find(|t| t.n == u32::from(s.track)).map_or(format!("TRACK {}", s.track), |t| t.name.to_uppercase());
        let other = lan.is_some_and(|h| !h.compatible);
        let name_col = if sel { G_ORANGE } else if other { G_DIM } else { G_TEXT };
        let w = txt(b, d, HudFont::Glass, 17.0, 0.5, hex(name_col, 1.0), &s.name.to_uppercase(), rx + d.d(42.0), ry, Some(h));
        if lan.is_some() {
            chip(b, d, "LAN", rx + d.d(42.0) + w + d.d(10.0), mid, !other);
        }
        txt(b, d, HudFont::GlassMed, 14.0, 1.0, hex(G_DIM, 1.0), &track, rx + d.d(334.0), ry, Some(h));
        txt(b, d, HudFont::Glass, 17.0, 0.5, WHITE, &s.laps.to_string(), rx + d.d(502.0), ry, Some(h));
        // the pips: n of 8 places, orange when full
        let (full, px0) = (s.players >= s.max_players, rx + d.d(570.0));
        let mut m = Mesh::default();
        for k in 0..MAX_PLAYERS {
            let r = vec::rounded_rect(px0 + d.d(9.0 * k as f32), mid - d.d(7.0), d.d(6.0), d.d(14.0), d.d(2.0));
            if k < usize::from(s.players) {
                let col = if full { G_ORANGE } else { G_S1 };
                m.halo(&r, d.d(5.0), hex(if full { G_ORANGE } else { 0x4aa8ff }, 0.7));
                m.fill(&r, hex(col, 1.0), d.px);
            } else {
                m.fill(&r, hex(G_LINE, 0.14), d.px);
            }
        }
        b.mesh(&m);
        txt(b, d, HudFont::GlassMed, 14.0, 0.5, WHITE, &format!("{}/{}", s.players, s.max_players), px0 + d.d(69.0 + 8.0), ry, Some(h));
        let lobby = s.phase == Phase::Lobby && !full && !other;
        let word = if other { "OTHER VERSION" } else if s.phase == Phase::Lobby && !full { "IN ROOM" } else if full { "FULL" } else { "RACING" };
        chip(b, d, word, rx + d.d(714.0), mid, lobby);
    }

    // ------------------------------------------------------------ HOST ON THIS PC

    fn host_tab(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let m = &self.multi;
        let mut items = self.form_items(&m.host, [E_HOST_NAME, E_HOST_PW]);
        // the mockup's Session and Race heads are one (the data check row needs the room of a head)
        items.insert(0, PauseItem::Head("Session".into()));
        items.push(PauseItem::Head("Network".into()));
        items.push(PauseItem::Row(PauseRow { label: "Port".into(), help: "The UDP port this PC listens on. Friends type your address and this port (16000 is the default).".into(), val: PauseVal::Text { hint: None, value: m.port.clone(), max: 5, edit: self.edit_at(self.typing(E_HOST_PORT), E_HOST_PORT, &m.port) }, dim: 1.0, sub: false }));
        let rows = items.iter().filter(|i| matches!(i, PauseItem::Row(_))).count();
        let on_rows = m.hsel < rows;
        self.rows_card(b, d, FORM_CARD, 540.0, 312.0, &items, m.hsel, pulse);
        let (x, y, _, _) = FORM_CARD;
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(x + 24.0), d.y(y + 328.0)], [d.x(x + 24.0 + 512.0), d.y(y + 328.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        let help = if on_rows {
            match items.iter().filter_map(|i| if let PauseItem::Row(r) = i { Some(r) } else { None }).nth(m.hsel) {
                Some(r) => r.help.clone(),
                None => String::new(),
            }
        } else {
            "Starts the server inside your game and opens your room. You are its owner.".to_owned()
        };
        self.help_lines(b, d, &help, (x + 24.0, y + 334.0), 512.0, (14.0, 18.0), hex(G_TEXT, 1.0));
        // where friends connect
        let (sx, sy, _, _) = SIDE_CARD;
        panel(b, d, SIDE_CARD, 0.36);
        cap(b, d, "WHERE YOUR FRIENDS CONNECT", d.x(sx + 20.0), d.y(sy + 14.0), hex(G_DIM, 1.0));
        let port = if m.port.is_empty() { "--".to_owned() } else { m.port.clone() };
        let lan = m.lan.clone().unwrap_or_else(|| "YOUR PC".to_owned());
        let (cap_h, note_h) = (line_h(HudFont::GlassMed, 11.0), line_h(HudFont::GlassMed, 11.0));
        let mut yy = sy + 40.0;
        cap(b, d, "ON YOUR NETWORK", d.x(sx + 20.0), d.y(yy), hex(G_TEXT, 1.0));
        yy += cap_h + 4.0;
        let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &format!("{lan}:{port}"), d.x(sx + 20.0), d.y(yy), Some(24.0));
        chip(b, d, "LAN", d.x(sx + 20.0) + w + d.d(10.0), d.y(yy + 12.0), true);
        yy += 24.0 + 2.0;
        note(b, d, "IT SHOWS IN THEIR LIST BY ITSELF", d.x(sx + 20.0), d.y(yy));
        yy += note_h + 16.0;
        cap(b, d, "OVER THE INTERNET", d.x(sx + 20.0), d.y(yy), hex(G_TEXT, 1.0));
        yy += cap_h + 4.0;
        let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &format!("YOUR PUBLIC IP:{port}"), d.x(sx + 20.0), d.y(yy), Some(24.0));
        chip(b, d, "UDP", d.x(sx + 20.0) + w + d.d(10.0), d.y(yy + 12.0), false);
        yy += 24.0 + 2.0;
        note(b, d, &format!("FORWARD UDP PORT {port} ON YOUR ROUTER TO THIS PC"), d.x(sx + 20.0), d.y(yy));
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(sx + 20.0), d.y(sy + 196.0)], [d.x(sx + 20.0 + 536.0), d.y(sy + 196.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        let st = d.font(HudFont::GlassMed, 14.0, 0.5, hex(G_DIM, 1.0));
        let bold = d.font(HudFont::Glass, 14.0, 0.5, hex(G_TEXT, 1.0));
        let runs = [
            ("The server runs inside your game: when you quit, the session ends for everybody. For a session that stays up, run ".to_owned(), false),
            ("motorhead-server".to_owned(), true),
            (" on a home server or a VPS and use the INTERNET tab.".to_owned(), false),
        ];
        for (k, line) in wrap_runs(b, (&st, &bold), &runs, d.d(536.0)).iter().enumerate() {
            let mut lx = d.x(sx + 20.0);
            for (s, strong) in line {
                let (f, sty) = if *strong { (HudFont::Glass, &bold) } else { (HudFont::GlassMed, &st) };
                lx += b.font_text(f, s, lx, d.cap_top(f, 14.0, d.y(sy + 206.0 + 18.0 * k as f32), Some(18.0)), sty);
            }
        }
        // START HOSTING
        let name = if m.host.name.is_empty() { "UNNAMED".to_owned() } else { m.host.name.to_uppercase() };
        let track = self.tracks.iter().find(|t| t.n == u32::from(m.host.track)).map_or(String::new(), |t| t.name.to_uppercase());
        let laps = m.host.laps;
        let sub = format!("{name} · {track} · {laps} LAP{} · PORT {port}", if laps == 1 { "" } else { "S" });
        self.slot_card(b, d, ACTION_SLOT, ui_font::icon::SERVER, "START HOSTING", &sub, (m.hsel == HOST_ROWS, false), pulse);
        // REMASTER (#557): the button is the row after the form's
        menu_hits::hit(menu_hits::MenuAct::Row { i: HOST_ROWS, act: menu_hits::RowAct::Enter }, menu_hits::design(d, ACTION_SLOT));
    }

    /// A help text of `(size, line height)` under a card's rows: wrapped to `w` design px from `(x, y)`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn help_lines(&self, b: &mut Batch, d: Glass, text: &str, (x, y): (f32, f32), w: f32, (size, lh): (f32, f32), col: [f32; 4]) {
        let st = d.font(HudFont::GlassMed, size, 0.5, col);
        for (k, line) in wrap_text(b, HudFont::GlassMed, &st, text, d.d(w)).iter().enumerate() {
            b.font_text(HudFont::GlassMed, line, d.x(x), d.cap_top(HudFont::GlassMed, size, d.y(y + lh * k as f32), Some(lh)), &st);
        }
    }

    // ------------------------------------------------------------ DIRECT

    fn direct_tab(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let m = &self.multi;
        let row = |label: &str, help: &str, val: PauseVal| PauseItem::Row(PauseRow { label: label.to_owned(), help: help.to_owned(), val, dim: 1.0, sub: false });
        let items = vec![
            PauseItem::Head("Connect to".into()),
            row("Address", "The address of a friend's Host on this PC, or any motorhead-server: name or IP, then :port.", PauseVal::Text { hint: None, value: m.direct_addr.clone(), max: 64, edit: self.edit_at(self.typing(E_DIRECT_ADDR), E_DIRECT_ADDR, &m.direct_addr) }),
            row("Password", "Only if the session is locked.", PauseVal::Text { hint: None, value: dots(&m.direct_pw), max: PW_MAX, edit: self.edit_at(self.typing(E_DIRECT_PW), E_DIRECT_PW, &m.direct_pw) }),
        ];
        let on_rows = m.dsel < DIRECT_ROWS;
        self.rows_card(b, d, FORM_CARD, 540.0, 102.0, &items, m.dsel, pulse);
        let (x, y, _, _) = FORM_CARD;
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(x + 24.0), d.y(y + 126.0)], [d.x(x + 24.0 + 512.0), d.y(y + 126.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        let help = match (on_rows, items.get(1 + m.dsel.min(1))) {
            (true, Some(PauseItem::Row(r))) => r.help.clone(),
            _ => "Connects and joins the first open session at that address.".to_owned(),
        };
        self.help_lines(b, d, &help, (x + 24.0, y + 136.0), 512.0, (15.0, 20.0), hex(G_TEXT, 1.0));
        let st = d.font(HudFont::GlassMed, 14.0, 0.5, hex(G_DIM, 1.0));
        let bold = d.font(HudFont::Glass, 14.0, 0.5, hex(G_TEXT, 1.0));
        let runs = [
            ("A friend's ".to_owned(), false),
            ("Host on this PC".to_owned(), true),
            (" has one session: you go straight into its room. An address with several sessions opens their list on the INTERNET tab instead.".to_owned(), false),
        ];
        for (k, line) in wrap_runs(b, (&st, &bold), &runs, d.d(512.0)).iter().enumerate() {
            let mut lx = d.x(x + 24.0);
            for (s, strong) in line {
                let (f, sty) = if *strong { (HudFont::Glass, &bold) } else { (HudFont::GlassMed, &st) };
                lx += b.font_text(f, s, lx, d.cap_top(f, 14.0, d.y(y + 204.0 + 19.0 * k as f32), Some(19.0)), sty);
            }
        }
        // how it connects: you -> the address
        let (sx, sy, _, _) = SIDE_CARD;
        panel(b, d, SIDE_CARD, 0.36);
        cap(b, d, "HOW IT CONNECTS", d.x(sx + 20.0), d.y(sy + 14.0), hex(G_DIM, 1.0));
        self.node(b, d, (sx + 28.0, sy + 70.0), ui_font::icon::MONITOR, "YOU", "THIS GAME", false);
        self.node(b, d, (sx + 398.0, sy + 70.0), ui_font::icon::SERVER, "THE ADDRESS", "HOST ON THIS PC OR SERVER", true);
        let mut mesh = Mesh::default();
        let (ax, ay) = (d.x(sx + 178.0), d.y(sy + 100.0 + 12.0));
        mesh.dashed([ax + d.d(6.0), ay], [ax + d.d(210.0), ay], d.d(6.0), d.d(6.0), d.w(2.0), hex(G_S1, 1.0), d.px);
        mesh.stroke(&[[ax + d.d(202.0), ay - d.d(6.0)], [ax + d.d(210.0), ay], [ax + d.d(202.0), ay + d.d(6.0)]], false, d.w(2.0), Ends::Butt, hex(G_S1, 1.0), d.px);
        mesh.dashed([d.x(sx + 20.0), d.y(sy + 196.0)], [d.x(sx + 20.0 + 536.0), d.y(sy + 196.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        for (text, top) in [("UDP · ONE PORT", sy + 84.0), ("YOU ONLY CONNECT OUT", sy + 128.0)] {
            let nst = d.font(HudFont::GlassMed, 11.0, 1.0, NOTE);
            let w = b.font_width(HudFont::GlassMed, text, &nst) - nst.tracking;
            b.font_text(HudFont::GlassMed, text, d.x(sx + 178.0 + 110.0) - w * 0.5, d.cap_top(HudFont::GlassMed, 11.0, d.y(top), None), &nst);
        }
        self.help_lines(b, d, "Every car goes through that address, so your router needs no setup. Only the host forwards a port. On the same network, use the address their HOST ON THIS PC tab shows.", (sx + 20.0, sy + 206.0), 536.0, (14.0, 18.0), hex(G_DIM, 1.0));
        // JOIN
        let addr = m.direct_addr.trim();
        let sub = if addr.is_empty() { "TYPE AN ADDRESS FIRST".to_owned() } else { addr.to_uppercase() };
        self.slot_card(b, d, ACTION_SLOT, ui_font::icon::PLUG, "JOIN", &sub, (m.dsel == DIRECT_ROWS, addr.is_empty()), pulse);
        menu_hits::hit(menu_hits::MenuAct::Row { i: DIRECT_ROWS, act: menu_hits::RowAct::Enter }, menu_hits::design(d, ACTION_SLOT));
    }

    /// One end of the connection diagram: a 150 x 84 box with an icon, a caption and a note, centred.
    #[allow(clippy::too_many_arguments)]
    fn node(&self, b: &mut Batch, d: Glass, (x, y): (f32, f32), icon: char, title: &str, sub: &str, hot: bool) {
        let r = vec::rounded_rect(d.x(x), d.y(y), d.d(150.0), d.d(84.0), d.d(12.0));
        let mut m = Mesh::default();
        m.fill(&r, [1.0, 1.0, 1.0, 0.05], d.px);
        m.stroke(&r, true, d.w(1.0), Ends::Round, if hot { hex(G_S1, 0.7) } else { hex(G_LINE, 0.3) }, d.px);
        b.mesh(&m);
        let nst = d.font(HudFont::GlassMed, 11.0, 1.0, NOTE);
        let lines = wrap_text(b, HudFont::GlassMed, &nst, sub, d.d(150.0));
        let (cap_h, note_h) = (line_h(HudFont::GlassMed, 12.0), line_h(HudFont::GlassMed, 11.0));
        let total = 26.0 + 2.0 + cap_h + 2.0 + note_h * lines.len() as f32;
        let mut top = y + (84.0 - total) * 0.5;
        let cx = d.x(x + 75.0);
        Self::glass_icon(b, icon, cx - d.d(13.0), d.y(top), d.d(26.0), hex(if hot { G_S1 } else { G_DIM }, 1.0));
        top += 28.0;
        let cst = d.font(HudFont::GlassMed, 12.0, 1.5, WHITE);
        let w = b.font_width(HudFont::GlassMed, title, &cst) - cst.tracking;
        b.font_text(HudFont::GlassMed, title, cx - w * 0.5, d.cap_top(HudFont::GlassMed, 12.0, d.y(top), None), &cst);
        top += cap_h + 2.0;
        for (k, l) in lines.iter().enumerate() {
            let w = b.font_width(HudFont::GlassMed, l, &nst) - nst.tracking;
            b.font_text(HudFont::GlassMed, l, cx - w * 0.5, d.cap_top(HudFont::GlassMed, 11.0, d.y(top + note_h * k as f32), None), &nst);
        }
    }

    // ------------------------------------------------------------ the requesters

    /// The card, the title row and the buttons of a requester at design `r`: `bad` = the red rim; `icon` is the
    /// title's, 24 px (26 for a refusal). Returns nothing; the body is drawn by the caller between the two calls.
    pub(super) fn req_card_at(&self, b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), (icon, title): (char, &str), icon_col: [f32; 4], bad: bool) {
        Self::req_scrim(b);
        let mut m = Mesh::default();
        let (rim, glow) = if bad { ([1.0, 120.0 / 255.0, 100.0 / 255.0, 0.7], [1.0, 100.0 / 255.0, 80.0 / 255.0, 0.2]) } else { (hex(G_LINE, 0.5), hex(0x50aaff, 0.18)) };
        req_card_rim(&mut m, d, rect(d, r), rim, glow);
        b.mesh(&m);
        let isz = if bad { 26.0 } else { 24.0 };
        let th = line_h(HudFont::Glass, 25.0);
        Self::glass_icon(b, icon, d.x(r.0 + 24.0), d.y(r.1 + 18.0 + (th - isz) * 0.5), d.d(isz), icon_col);
        txt(b, d, HudFont::Glass, 25.0, 0.5, WHITE, title, d.x(r.0 + 24.0 + isz + 12.0), d.y(r.1 + 18.0), None);
    }

    /// `.btn`s along the bottom of a requester (24 from the sides, 20 from the bottom, 14 apart).
    fn req_buttons(&self, b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), names: &[&str], sel: usize, pulse: f32) {
        self.req_buttons_ex(b, d, r, names, sel, pulse, &[]);
    }

    /// `req_buttons` with a style per button (`flags`, missing = 0): 1 = `.btn.danger` (red text, red rim under the
    /// cursor), 2 = `.btn.dimb` (a save that is refused, .4).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn req_buttons_ex(&self, b: &mut Batch, d: Glass, r: (f32, f32, f32, f32), names: &[&str], sel: usize, pulse: f32, flags: &[u8]) {
        let n = names.len() as f32;
        let bw = (r.2 - 48.0 - 14.0 * (n - 1.0)) / n;
        for (i, name) in names.iter().enumerate() {
            let on = i == sel;
            let (bx, by, w, h) = (d.x(r.0 + 24.0 + i as f32 * (bw + 14.0)), d.y(r.1 + r.3 - 20.0 - 44.0), d.d(bw), d.d(44.0));
            // REMASTER (#557): what a click on the button does depends on the requester
            use menu_hits::{MenuAct, RowAct};
            let act = match &self.multi.modal {
                Modal::Create(_) => MenuAct::Row { i: FORM_ROWS + i, act: RowAct::Enter },
                Modal::Remove { .. } => MenuAct::Row { i: menu_hits::BASE + 1 + i, act: RowAct::Enter },
                Modal::Server { .. } => MenuAct::Row { i: SRV_FIELDS + i, act: RowAct::Enter },
                Modal::Forget { .. } => MenuAct::Row { i, act: RowAct::Enter },
                Modal::Password { .. } => MenuAct::Key(if i == 0 { KeyCode::Enter } else { KeyCode::Escape }),
                Modal::Error(_, s) => MenuAct::Button { i, sel: *s },
                Modal::Busy(_) | Modal::None => MenuAct::Key(KeyCode::Enter),
            };
            menu_hits::hit(act, [bx, by, w, h]);
            let flag = flags.get(i).copied().unwrap_or(0);
            let (danger, a) = (flag == 1, if flag == 2 { 0.4 } else { 1.0 });
            let rim = if danger { RED } else { G_ORANGE };
            let rr = vec::rounded_rect(bx, by, w, h, d.d(12.0));
            let mut m = Mesh::default();
            if on {
                m.halo(&rr, d.d(14.0), hex(rim, 0.3 + 0.2 * pulse));
            }
            m.fill_with(&rr, &|q| [1.0, 1.0, 1.0, (0.14 - 0.10 * ((q[1] - by) / h).clamp(0.0, 1.0)) * a], d.px);
            if on {
                m.fill(&rr, hex(rim, 0.06 + 0.06 * pulse), d.px);
            }
            m.stroke(&rr, true, d.w(1.0), Ends::Round, if on { hex(rim, 1.0) } else { hex(G_LINE, 0.38 * a) }, d.px);
            m.stroke(&[[bx + d.d(12.0), by + d.d(1.5)], [bx + w - d.d(12.0), by + d.d(1.5)]], false, d.w(1.0), Ends::Butt, [1.0, 1.0, 1.0, 0.38 * a], d.px);
            b.mesh(&m);
            let st = d.font(HudFont::Glass, 22.0, 1.0, hex(if danger { BAD_ICON } else if on { G_ORANGE } else { G_TEXT }, a));
            let tw = b.font_width(HudFont::Glass, name, &st) - st.tracking;
            b.font_text(HudFont::Glass, name, bx + (w - tw) * 0.5, d.cap_top(HudFont::Glass, 22.0, by, Some(44.0)), &st);
        }
    }

    pub(super) fn multi_modal_draw(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let m = &self.multi;
        match &m.modal {
            Modal::None => {}
            Modal::Create(sel) => {
                let r = (340.0, 112.0, 600.0, 508.0);
                self.req_card_at(b, d, r, (ui_font::icon::PLUS, "CREATE SESSION"), WHITE, false);
                let tst = d.font(HudFont::Glass, 25.0, 0.5, WHITE);
                let tw = b.font_width(HudFont::Glass, "CREATE SESSION", &tst);
                let on = self.settings.net_server.to_uppercase();
                cap(b, d, &format!("ON {on}"), d.x(r.0 + 24.0 + 24.0 + 12.0) + tw + d.d(12.0 + 6.0), d.y(r.1 + 18.0 + (line_h(HudFont::Glass, 25.0) - line_h(HudFont::GlassMed, 11.0)) * 0.5), hex(G_DIM, 1.0));
                let items = self.form_items(&m.create, [E_CREATE_NAME, E_CREATE_PW]);
                let on_rows = *sel < FORM_ROWS;
                self.rows_in(b, d, (r.0 + 24.0, r.1 + 62.0), 552.0, 252.0, &items, if on_rows { *sel } else { usize::MAX }, pulse);
                let mut mesh = Mesh::default();
                mesh.dashed([d.x(r.0 + 24.0), d.y(r.1 + 328.0)], [d.x(r.0 + 24.0 + 552.0), d.y(r.1 + 328.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
                b.mesh(&mesh);
                let help = match items.get(*sel) {
                    Some(PauseItem::Row(row)) => row.help.clone(),
                    _ if *sel == FORM_ROWS => "Opens the room. You are its owner and pick your car there.".to_owned(),
                    _ => "Back to the session list.".to_owned(),
                };
                self.help_lines(b, d, &help, (r.0 + 24.0, r.1 + 338.0), 552.0, (14.0, 19.0), hex(G_TEXT, 1.0));
                self.req_buttons(b, d, r, &["CREATE", "CANCEL"], if on_rows { usize::MAX } else { *sel - FORM_ROWS }, pulse);
            }
            Modal::Remove { sel, button } => self.remove_requester(b, d, *sel, *button, pulse),
            Modal::Server { sel, edit } => self.server_requester(b, d, *sel, *edit, pulse),
            Modal::Forget { idx, sel } => self.forget_requester(b, d, *idx, *sel, pulse),
            Modal::Password { name, wrong, .. } => {
                let r = (370.0, 226.0, 540.0, 250.0);
                self.req_card_at(b, d, r, (ui_font::icon::LOCK, if *wrong { "WRONG PASSWORD" } else { "PASSWORD" }), WHITE, *wrong);
                let text = format!("{} is locked. {}", name.to_uppercase(), if *wrong { "The server refused that one: try again." } else { "Ask its owner for the password." });
                self.help_lines(b, d, &text, (r.0 + 24.0, r.1 + 62.0), 492.0, (15.0, 20.0), hex(G_TEXT, 1.0));
                let field = PauseVal::Text { hint: None, value: dots(&m.join_pw), max: PW_MAX, edit: self.edit_at(true, E_JOIN_PW, &m.join_pw) };
                self.pause_control(b, d, &field, (d.x(r.0 + 24.0), d.x(r.0 + 24.0 + 492.0)), d.y(r.1 + 102.0 + 13.0), false, 1.0);
                note(b, d, "UP TO 16 CHARACTERS · ENTER JOINS · ESC CANCELS", d.x(r.0 + 24.0), d.y(r.1 + 136.0));
                self.req_buttons(b, d, r, &["JOIN", "CANCEL"], 0, pulse);
            }
            Modal::Error(e, sel) => {
                let r = (370.0, 236.0, 540.0, 230.0);
                self.req_card_at(b, d, r, (e.icon, &e.title), hex(BAD_ICON, 1.0), true);
                self.help_lines(b, d, &e.text, (r.0 + 24.0, r.1 + 64.0), 492.0, (15.0, 20.0), hex(G_TEXT, 1.0));
                if !e.note.is_empty() {
                    note(b, d, &e.note, d.x(r.0 + 24.0), d.y(r.1 + 128.0));
                }
                let names: &[&str] = if e.retry { &["RETRY", "OK"] } else { &["OK"] };
                self.req_buttons(b, d, r, names, *sel, pulse);
            }
            Modal::Busy(what) => {
                let r = (370.0, 236.0, 540.0, 214.0);
                let (icon, title, text, button) = match what {
                    Busy::Connecting(addr) => (ui_font::icon::LOADER, format!("CONNECTING TO {}", addr.to_uppercase()), "The session list is asked for as soon as the server answers.".to_owned(), "CANCEL"),
                    Busy::Joining(name) => (ui_font::icon::LOADER, format!("JOINING {}", name.to_uppercase()), "Waiting for the server's answer.".to_owned(), "CANCEL"),
                };
                self.req_card_at(b, d, r, (icon, &title), hex(G_ORANGE, 1.0), false);
                self.help_lines(b, d, &text, (r.0 + 24.0, r.1 + 64.0), 492.0, (15.0, 20.0), hex(G_TEXT, 1.0));
                self.req_buttons(b, d, r, &[button], 0, pulse);
            }
        }
    }

    /// REMOVE A PLAYER (#7 phase 6c, no mockup): the other players as rows, then REMOVE and CANCEL. The row with the
    /// cursor is orange while it is chosen, white once the cursor is on the buttons.
    fn remove_requester(&self, b: &mut Batch, d: Glass, sel: usize, button: usize, pulse: f32) {
        let Some(v) = self.room_view() else { return };
        let others = v.others();
        let rows = others.len() as f32;
        let r = (370.0, 120.0, 540.0, 62.0 + 46.0 + 34.0 * rows + 16.0 + 64.0);
        self.req_card_at(b, d, r, (ui_font::icon::USER_X, "REMOVE A PLAYER"), hex(G_ORANGE, 1.0), false);
        self.help_lines(b, d, "The player leaves the session and can not come back to it. The others keep racing.", (r.0 + 24.0, r.1 + 62.0), 492.0, (15.0, 20.0), hex(G_TEXT, 1.0));
        let top = r.1 + 62.0 + 46.0;
        for (i, p) in others.iter().enumerate() {
            let y = top + 34.0 * i as f32;
            let on = i == sel.min(others.len().saturating_sub(1));
            let (rx, ry, rw, rh) = (d.x(r.0 + 24.0), d.y(y), d.d(492.0), d.d(30.0));
            // REMASTER (#557): a click picks the player, a click on the picked one goes on to REMOVE
            menu_hits::hit(menu_hits::MenuAct::Row { i, act: if on && button == 0 { menu_hits::RowAct::Open } else { menu_hits::RowAct::Select } }, [rx, ry, rw, rh]);
            let mut m = Mesh::default();
            if on {
                let rr = vec::rounded_rect(rx, ry, rw, rh, d.d(9.0));
                m.fill(&rr, hex(G_ORANGE, if button == 0 { 0.06 + 0.06 * pulse } else { 0.04 }), d.px);
                m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_ORANGE, if button == 0 { 1.0 } else { 0.5 }), d.px);
            }
            let bar = vec::rounded_rect(rx + d.d(12.0), ry + d.d(5.0), d.d(4.0), d.d(20.0), d.d(2.0));
            m.fill(&bar, hex(u32::from(p.colour[0]) << 16 | u32::from(p.colour[1]) << 8 | u32::from(p.colour[2]), 1.0), d.px);
            b.mesh(&m);
            let col = if on { hex(if button == 0 { G_ORANGE } else { 0xffffff }, 1.0) } else { hex(G_TEXT, 1.0) };
            let w = txt(b, d, HudFont::Glass, 17.0, 0.5, col, &p.name.to_uppercase(), rx + d.d(26.0), ry + d.d(5.0), Some(20.0));
            let _ = w;
            let car = self.cars.iter().find(|c| c.id == u32::from(p.car)).map_or_else(|| format!("CAR {}", p.car), |c| c.name.to_uppercase());
            txt(b, d, HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0), &car, rx + d.d(300.0), ry + d.d(8.0), None);
        }
        self.req_buttons(b, d, r, &["REMOVE", "CANCEL"], if button == 0 { usize::MAX } else { button - 1 }, pulse);
    }

    // ------------------------------------------------------------ the hints

    fn multi_hints(&self, b: &mut Batch, d: Glass) {
        let m = &self.multi;
        let device = self.controls.last;
        let mut hints: Vec<(&[usize], &str)> = Vec::new();
        if self.editing.is_some() {
            // the keyboard types (a pad's sheet draws its own hints, `asking`)
            if device == Device::Keyboard {
                hints.push((&[11, 12], "TYPE"));
            }
            let password = matches!(m.modal, Modal::Password { .. });
            hints.extend([(&[2][..], if password { "JOIN" } else { "KEEP" }), (&[3][..], if password { "CANCEL" } else { "UNDO" })]);
        } else {
            match &m.modal {
                Modal::Create(_) | Modal::Server { .. } => hints.extend([(&[9, 10][..], "MOVE"), (&[0, 1][..], "CHANGE"), (&[2][..], "SELECT"), (&[3][..], "CANCEL")]),
                Modal::Forget { .. } => hints.extend([(&[0, 1][..], "CHOOSE"), (&[2][..], "OK"), (&[3][..], "CANCEL")]),
                Modal::Error(..) => hints.extend([(&[0, 1][..], "CHOOSE"), (&[2][..], "OK")]),
                Modal::Remove { button: 0, .. } => hints.extend([(&[9, 10][..], "PICK"), (&[2][..], "SELECT"), (&[3][..], "CANCEL")]),
                Modal::Remove { .. } => hints.extend([(&[0, 1][..], "CHOOSE"), (&[2][..], "OK"), (&[3][..], "CANCEL")]),
                Modal::Busy(_) => hints.extend([(&[2][..], "LEAVE")]),
                Modal::Password { .. } => {}
                Modal::None if self.in_room() => hints.extend(self.room_hints()),
                Modal::None if self.in_weekly() => hints.extend(self.weekly_hints()),
                Modal::None => {
                    hints.push((&[4, 5], "TABS"));
                    match m.tab {
                        INTERNET if m.list_focus && m.card_focus => hints.extend([(&[9, 10][..], "SESSION"), (&[0][..], "SERVER"), (&[2][..], "OPEN ROOM")]),
                        INTERNET if m.list_focus => hints.extend([(&[9, 10][..], "SESSION"), (&[0][..], "SERVER"), (&[2][..], "JOIN")]),
                // #621: a server row: Enter switches to it, or goes on to its sessions, or asks it again; F edits, Delete removes
                INTERNET if m.isel < self.servers().len() => {
                    let open = self.server_open_idx() == Some(m.isel);
                    let goes_on = self.multi_online() && (!self.list_rows().is_empty() || self.weekly_card_shown());
                    let enter = if !open { Some("SWITCH") } else if goes_on { Some("SESSIONS") } else if self.multi_online() || m.status == Status::Connecting { None } else { Some("RETRY") };
                    hints.push((&[9, 10][..], "SERVER"));
                    hints.extend(enter.map(|w| (&[2][..], w)));
                    hints.extend([(&[17][..], "EDIT"), (&[16][..], "REMOVE")]);
                }
                INTERNET => {
                    hints.push((&[9, 10], "MOVE"));
                    if self.multi_online() && !m.sessions.is_empty() {
                        hints.push((&[1], "SESSIONS"));
                    } else if self.weekly_card_shown() {
                        hints.push((&[1], "WEEKLY"));
                    }
                    hints.push((&[2], "SELECT"));
                }
                        HOST if m.hsel < HOST_ROWS => hints.extend([(&[9, 10][..], "MOVE"), (&[0, 1][..], "CHANGE"), (&[2][..], "SELECT")]),
                        DIRECT if m.dsel < DIRECT_ROWS => hints.extend([(&[9, 10][..], "MOVE"), (&[2][..], "EDIT")]),
                        _ => hints.extend([(&[9, 10][..], "MOVE"), (&[2][..], "SELECT")]),
                    }
                    hints.push((&[3], "BACK"));
                }
            }
        }
        Self::glass_hints(b, d, device, &hints, 626.0);
    }
}

/// `text` cut with an ellipsis to fit `room` canvas px.
fn fit(b: &Batch, st: &FontStyle, text: &str, room: f32) -> String {
    if b.font_width(HudFont::GlassMed, text, st) <= room {
        return text.to_owned();
    }
    let mut s: String = text.to_owned();
    while !s.is_empty() && b.font_width(HudFont::GlassMed, &format!("{s}…"), st) > room {
        s.pop();
    }
    format!("{s}…")
}
