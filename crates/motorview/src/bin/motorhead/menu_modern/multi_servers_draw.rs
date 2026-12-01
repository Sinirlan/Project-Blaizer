//! REMASTER Multi page, the saved servers, the drawing (#621): the SERVERS card, the open server's header strip over
//! the session panel, and the ADD / EDIT / REMOVE SERVER requesters of `lobby.html` and `assets/multi.css` (`.srow`,
//! `.sbar`, `.ping`) of `reference_materials/ui-overhaul/multi-overhaul/`, 1:1 from their inline styles in design px.
//! The logic is `multi_servers.rs`.

use super::analysis::dashed_outline;
use super::multi::*;
use super::multi_draw::{cap, dot, note, rect, AMBER, BAD_ICON, GREEN, NOTE, RED, SERVER_CARD};
use super::multi_servers::*;
use super::pause_settings::{line_h, PauseItem, PauseRow, PauseVal};
use super::results::{txt, txt_r};
use super::*;
use crate::front::BOOK_MAX;
use motor_net::proto::DEFAULT_PORT;

/// A row of the card (`.srow`): 250 x 42 design px, 44 apart, from 34 under the card's top.
const ROW_W: f32 = 250.0;
const ROW_H: f32 = 42.0;
const ROW_PITCH: f32 = 44.0;

/// The four bars of a ping and their colour (the room's thresholds): 0 = nothing known.
fn ping_look(ms: u32) -> (usize, u32) {
    match ms {
        0 => (0, G_LINE),
        ms if ms < 60 => (4, GREEN),
        ms if ms < 100 => (3, GREEN),
        ms if ms < 120 => (3, AMBER),
        ms if ms < 200 => (2, AMBER),
        _ => (1, RED),
    }
}

/// `.ping`: four bars, 3 px wide 2 apart, 5 / 8 / 11 / 14 px high, standing on the line `mid + 7` (canvas px); the
/// room's players table and the server rows share it. 18 design px wide.
pub(super) fn ping_bars(m: &mut Mesh, d: Glass, x: f32, mid: f32, ms: u32) {
    let (n, col) = ping_look(ms);
    for (k, h) in [5.0f32, 8.0, 11.0, 14.0].into_iter().enumerate() {
        let r = vec::rounded_rect(x + d.d(5.0 * k as f32), mid + d.d(7.0 - h), d.d(3.0), d.d(h), d.d(1.0));
        m.fill(&r, if k < n { hex(col, 1.0) } else { [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.18] }, d.px);
    }
}

/// `text` in `font` cut with an ellipsis to fit `room` canvas px.
fn fit_in(b: &Batch, font: HudFont, st: &FontStyle, text: &str, room: f32) -> String {
    if b.font_width(font, text, st) <= room {
        return text.to_owned();
    }
    let mut s = text.to_owned();
    while !s.is_empty() && b.font_width(font, &format!("{s}…"), st) > room {
        s.pop();
    }
    format!("{s}…")
}

/// What a row shows of a server: the dot's colour (None = not asked yet, grey) and the ping (None = nothing to show,
/// Some(0) = "--", u32::MAX = "…").
type Look = (Option<u32>, Option<u32>);

impl Game {
    /// The dot and ping of saved server `k`: the open one reads its connection, the others what the page learnt.
    fn server_look(&self, k: usize) -> Look {
        let m = &self.multi;
        let seen = self.seen_of(&self.servers()[k]);
        if self.server_open_idx() == Some(k) {
            match &m.status {
                Status::Connecting => return (Some(AMBER), Some(u32::MAX)),
                Status::Online(_) if self.multi_online() => {
                    let live = self.net.as_ref().and_then(|n| n.player.client().ping_ms()).or(m.demo_ping).or(seen.and_then(|s| s.ping));
                    return (Some(GREEN), live.or(Some(0)));
                }
                _ => {}
            }
        }
        match seen {
            // #621 phase 2: being asked, and never heard from: as the open one while it connects
            None if m.asking.contains(&norm_addr(&self.servers()[k].addr)) => (Some(AMBER), Some(u32::MAX)),
            Some(s) if s.ok => (Some(GREEN), s.ping),
            Some(_) => (Some(RED), Some(0)),
            None => (None, None),
        }
    }

    /// `.srow`: saved server `k` at design (x, y). `cur` = the cursor row (orange rim, pencil and bin), `open` = the
    /// server the page shows (blue).
    fn server_row(&self, b: &mut Batch, d: Glass, k: usize, (x, y): (f32, f32), cur: bool, pulse: f32) {
        use menu_hits::{hit, MenuAct, RowAct};
        let e = &self.servers()[k];
        let seen = self.seen_of(e);
        let open = self.server_open_idx() == Some(k);
        let (dot_col, ping) = self.server_look(k);
        let off = dot_col == Some(RED);
        let (rx, ry, rw, rh) = (d.x(x), d.y(y), d.d(ROW_W), d.d(ROW_H));
        hit(MenuAct::Row { i: k, act: RowAct::Open }, [rx, ry, rw, rh]);
        let rr = vec::rounded_rect(rx, ry, rw, rh, d.d(9.0));
        let mut m = Mesh::default();
        if open {
            m.halo(&rr, d.d(12.0), [80.0 / 255.0, 170.0 / 255.0, 1.0, 0.16]);
            m.fill(&rr, [143.0 / 255.0, 208.0 / 255.0, 1.0, 0.10], d.px);
            m.stroke(&rr, true, d.w(1.0), Ends::Round, [143.0 / 255.0, 208.0 / 255.0, 1.0, 0.5], d.px);
        }
        if cur {
            m.halo(&rr, d.d(10.0), hex(G_ORANGE, 0.3 + 0.2 * pulse));
            m.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 1.0), d.px);
        }
        // the status dot: grey while the server was never asked, amber blinks
        let blink = if dot_col == Some(AMBER) { 0.55 + 0.45 * (0.5 - 0.5 * (self.t * TAU / 1.2).cos()) } else { 1.0 };
        let (col, a) = dot_col.map_or((G_DIM, 0.5), |c| (c, blink));
        dot(&mut m, d, [rx + d.d(11.0 + 4.0), ry + d.d(17.0 + 4.0)], col, a);
        // the ping: bars, then the number, right aligned 10 px from the edge
        if let Some(ms) = ping {
            let (word, bars) = match ms {
                u32::MAX => ("…".to_owned(), None),
                0 => ("--".to_owned(), None),
                ms => (ms.to_string(), Some(ms)),
            };
            let st = d.font(HudFont::GlassMed, 13.0, 0.5, if off && ms == 0 { hex(BAD_ICON, 1.0) } else { hex(G_TEXT, 1.0) });
            let tw = b.font_width(HudFont::GlassMed, &word, &st);
            let right = rx + rw - d.d(10.0);
            if let Some(ms) = bars {
                ping_bars(&mut m, d, right - tw - d.d(6.0 + 18.0), ry + d.d(13.0), ms);
            }
            b.mesh(&m);
            m = Mesh::default();
            b.font_text(HudFont::GlassMed, &word, right - tw, d.cap_top(HudFont::GlassMed, 13.0, ry + d.d(4.0), Some(18.0)), &st);
        }
        b.mesh(&m);
        // the name (the player's label, else what the server announced, else its address) and the address
        let name_col = if cur { G_ORANGE } else if open { 0xffffff } else if off { 0x7a9aa8 } else { G_TEXT };
        let nst = d.font(HudFont::Glass, 16.0, 0.5, hex(name_col, 1.0));
        let name = fit_in(b, HudFont::Glass, &nst, &e.label(seen), d.d(ROW_W - 30.0 - 70.0));
        b.font_text(HudFont::Glass, &name, rx + d.d(30.0), d.cap_top(HudFont::Glass, 16.0, ry + d.d(3.0), Some(20.0)), &nst);
        let ast = d.font(HudFont::GlassMed, 11.0, 1.0, hex(G_DIM, 1.0));
        let addr = fit_in(b, HudFont::GlassMed, &ast, &e.addr.to_uppercase(), d.d(ROW_W - 30.0 - if cur { 56.0 } else { 10.0 }));
        b.font_text(HudFont::GlassMed, &addr, rx + d.d(30.0), d.cap_top(HudFont::GlassMed, 11.0, ry + d.d(23.0), Some(14.0)), &ast);
        // the cursor row: the pencil (edit) and the bin (remove), for the mouse
        if cur {
            let ix = rx + rw - d.d(8.0 + 15.0);
            let iy = ry + d.d(22.0);
            Self::glass_icon(b, ui_font::icon::PENCIL, ix - d.d(8.0 + 15.0), iy, d.d(15.0), hex(G_DIM, 1.0));
            Self::glass_icon(b, ui_font::icon::TRASH, ix, iy, d.d(15.0), hex(G_DIM, 1.0));
            hit(MenuAct::Key(KeyCode::F2), [ix - d.d(8.0 + 15.0 + 3.0), iy - d.d(3.0), d.d(21.0), d.d(21.0)]);
            hit(MenuAct::Key(KeyCode::Delete), [ix - d.d(3.0), iy - d.d(3.0), d.d(21.0), d.d(21.0)]);
        }
    }

    /// The SERVERS card (270 x 220): three server rows (then a scrollbar), ADD SERVER pinned under them.
    pub(super) fn servers_card(&self, b: &mut Batch, d: Glass, pulse: f32) {
        use menu_hits::{hit, MenuAct, RowAct};
        let m = &self.multi;
        let n = self.servers().len();
        let left = !m.list_focus;
        let (x, y, w, _) = SERVER_CARD;
        let mut mesh = Mesh::default();
        glass_card(&mut mesh, d, rect(d, SERVER_CARD), d.d(12.0), (0.13, 0.04), 0.36, (10.0, 26.0, 0.45), 0.35, None);
        b.mesh(&mesh);
        cap(b, d, "SERVERS", d.x(x + 18.0), d.y(y + 12.0), hex(if left && m.isel <= n { G_ORANGE } else { G_DIM }, 1.0));
        txt_r(b, d, HudFont::GlassMed, 11.0, 1.0, NOTE, &format!("{n} SAVED"), d.x(x + w - 18.0), d.y(y + 12.0), None);
        let shown = n.min(SRV_VIS);
        let top = m.srv_top.min(n.saturating_sub(SRV_VIS));
        for k in top..top + shown {
            self.server_row(b, d, k, (x + 8.0, y + 34.0 + (k - top) as f32 * ROW_PITCH), left && m.isel == k, pulse);
        }
        // ADD SERVER: a dashed row (solid orange under the cursor), dimmed when the list is full
        let full = n >= BOOK_MAX;
        let (ay, sel) = (y + 34.0 + shown as f32 * ROW_PITCH + if n > SRV_VIS { 4.0 } else { 0.0 }, left && m.isel == n);
        let a = if full { 0.4 } else { 1.0 };
        let (rx, ry, rw, rh) = (d.x(x + 8.0), d.y(ay), d.d(ROW_W), d.d(ROW_H));
        hit(MenuAct::Row { i: n, act: RowAct::Enter }, [rx, ry, rw, rh]);
        let rr = vec::rounded_rect(rx, ry, rw, rh, d.d(9.0));
        let mut mesh = Mesh::default();
        if sel {
            mesh.halo(&rr, d.d(10.0), hex(G_ORANGE, (0.3 + 0.2 * pulse) * a));
            mesh.stroke(&rr, true, d.w(1.0), Ends::Round, hex(G_ORANGE, a), d.px);
        } else {
            dashed_outline(&mut mesh, &rr, d.d(4.0), d.d(3.0), d.w(1.0), [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.3 * a], d.px);
        }
        b.mesh(&mesh);
        let col = hex(if sel { G_ORANGE } else { G_DIM }, a);
        Self::glass_icon(b, ui_font::icon::PLUS, rx + d.d(8.0), ry + d.d(11.0), d.d(18.0), col);
        txt(b, d, HudFont::Glass, 16.0, 0.5, col, "ADD SERVER", rx + d.d(38.0), ry + d.d(3.0), Some(20.0));
        let sub = if full { format!("THE LIST IS FULL · {BOOK_MAX} AT MOST") } else { "A NAME AND AN ADDRESS".to_owned() };
        txt(b, d, HudFont::GlassMed, 11.0, 1.0, hex(G_DIM, a), &sub, rx + d.d(38.0), ry + d.d(23.0), Some(14.0));
        // the scrollbar of a long list: 3 px, 3 from the card's edge, along the three rows
        if n > SRV_VIS {
            let (bx, by, bh) = (d.x(x + w - 6.0), d.y(y + 36.0), d.d(128.0));
            let mut mesh = Mesh::default();
            mesh.fill(&vec::rounded_rect(bx, by, d.d(3.0), bh, d.d(2.0)), [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.10], d.px);
            let (t, th) = (top as f32 / n as f32, SRV_VIS as f32 / n as f32);
            mesh.fill(&vec::rounded_rect(bx, by + bh * t, d.d(3.0), bh * th, d.d(2.0)), [190.0 / 255.0, 230.0 / 255.0, 1.0, 0.45], d.px);
            b.mesh(&mesh);
        }
    }

    /// The panel's header strip (the open server): its name, the name it announced, its address, ONLINE · ms and the
    /// counts, over a dashed rule. `(px, py, pw)` = the panel.
    pub(super) fn server_header(&self, b: &mut Batch, d: Glass, (px, py, pw): (f32, f32, f32)) {
        let m = &self.multi;
        let (Some(open), false) = (self.server_open_idx(), self.servers().is_empty()) else { return };
        let e = &self.servers()[open];
        let seen = self.seen_of(e);
        let name = e.label(seen);
        Self::glass_icon(b, ui_font::icon::SERVER, d.x(px + 20.0), d.y(py + 9.0), d.d(22.0), hex(G_DIM, 1.0));
        let w = txt(b, d, HudFont::Glass, 20.0, 0.5, WHITE, &name, d.x(px + 52.0), d.y(py + 8.0), Some(24.0));
        // the name the server announces, when the player's label hides it
        if let Some(s) = seen.map(|s| s.name.to_uppercase()).filter(|s| !s.is_empty() && *s != name) {
            note(b, d, &s, d.x(px + 52.0) + w + d.d(10.0), d.y(py + 15.0));
        }
        cap(b, d, &e.addr.to_uppercase(), d.x(px + 52.0), d.y(py + 34.0), hex(G_DIM, 1.0));
        let players: usize = m.sessions.iter().map(|s| usize::from(s.players)).sum();
        let (col, words, sub) = match &m.status {
            Status::Online(_) if self.multi_online() => {
                let ms = self.net.as_ref().and_then(|n| n.player.client().ping_ms()).or(m.demo_ping);
                let words = ms.map_or("ONLINE".to_owned(), |ms| format!("ONLINE · {ms} MS"));
                let sub = if m.sessions.is_empty() { "NO SESSIONS YET".to_owned() } else { format!("{} SESSION{} · {players} PLAYER{}", m.sessions.len(), if m.sessions.len() == 1 { "" } else { "S" }, if players == 1 { "" } else { "S" }) };
                (GREEN, words, sub)
            }
            Status::Connecting => (AMBER, "CONNECTING…".to_owned(), "UP TO 10 S".to_owned()),
            _ if seen.is_some_and(|s| !s.ok) => (RED, "NO ANSWER".to_owned(), "NO ANSWER WITHIN 10 S".to_owned()),
            _ => (RED, "NOT CONNECTED".to_owned(), "REFRESH ASKS THE SERVER".to_owned()),
        };
        let right = d.x(px + pw - 20.0);
        let st = d.font(HudFont::GlassMed, 11.0, 1.5, hex(G_TEXT, 1.0));
        let tw = b.font_width(HudFont::GlassMed, &words, &st);
        let blink = if col == AMBER { 0.55 + 0.45 * (0.5 - 0.5 * (self.t * TAU / 1.2).cos()) } else { 1.0 };
        let mut mesh = Mesh::default();
        dot(&mut mesh, d, [right - tw - d.d(8.0 + 4.0), d.y(py + 10.0) + d.d(line_h(HudFont::GlassMed, 11.0) * 0.5)], col, blink);
        b.mesh(&mesh);
        txt_r(b, d, HudFont::GlassMed, 11.0, 1.5, hex(G_TEXT, 1.0), &words, right, d.y(py + 10.0), None);
        txt_r(b, d, HudFont::GlassMed, 11.0, 1.0, NOTE, &sub, right, d.y(py + 10.0 + line_h(HudFont::GlassMed, 11.0) + 4.0), None);
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(px + 20.0), d.y(py + 56.0)], [d.x(px + 20.0 + 826.0), d.y(py + 56.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
    }

    /// The panel's message while there is no list: what the open server is doing, or that there is none.
    pub(super) fn server_message(&self) -> (char, [f32; 4], String, String) {
        use ui_font::icon as ic;
        let m = &self.multi;
        let port = m.target.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).unwrap_or(DEFAULT_PORT);
        let addr = self.settings.net_server.to_uppercase();
        let unanswered = self.server_open_idx().and_then(|k| self.seen_of(&self.servers()[k])).is_some_and(|s| !s.ok);
        match &m.status {
            Status::Connecting => (ic::LOADER, hex(G_ORANGE, 1.0), format!("CONNECTING TO {}", m.target.to_uppercase()), "The list appears when the server answers. Pick another server on the left to stop waiting.".to_owned()),
            Status::Online(_) if self.multi_online() => (ic::USERS, hex(G_DIM, 1.0), "NO SESSIONS ON THIS SERVER".to_owned(), "Be the first: Enter on CREATE SESSION.".to_owned()),
            _ if self.servers().is_empty() || addr.is_empty() => (ic::SERVER, hex(G_DIM, 1.0), "NO SERVERS YET".to_owned(), "Add the address of a motorhead-server, e.g. 203.0.113.7:16000: Enter on ADD SERVER. Public builds come without one. A friend's PC: the DIRECT tab. Your own PC: HOST ON THIS PC.".to_owned()),
            _ if unanswered => (ic::WIFI_OFF, hex(BAD_ICON, 1.0), format!("NO ANSWER FROM {addr}"), format!("Check the address and that the server runs; its firewall must let UDP port {port} in. Enter on REFRESH tries again, F changes the address.")),
            _ => (ic::WIFI_OFF, hex(G_DIM, 1.0), format!("NOT CONNECTED TO {addr}"), "Enter on the server or on REFRESH asks it for its sessions.".to_owned()),
        }
    }

    // ------------------------------------------------------------ the requesters

    /// ADD SERVER / EDIT SERVER (600 x 356 at 340, 182): Name, Address and Port (#721), a line of help (the reason a
    /// save is refused, in red), ADD / SAVE (REMOVE) CANCEL.
    pub(super) fn server_requester(&self, b: &mut Batch, d: Glass, sel: usize, edit: Option<usize>, pulse: f32) {
        let r = (340.0, 182.0, 600.0, 356.0);
        let draft = &self.multi.classic.draft;
        let n = self.servers().len();
        self.req_card_at(b, d, r, (if edit.is_some() { ui_font::icon::PENCIL } else { ui_font::icon::PLUS }, if edit.is_some() { "EDIT SERVER" } else { "ADD SERVER" }), WHITE, false);
        let tst = d.font(HudFont::Glass, 25.0, 0.5, WHITE);
        let tw = b.font_width(HudFont::Glass, if edit.is_some() { "EDIT SERVER" } else { "ADD SERVER" }, &tst);
        let saved = if edit.is_some() { format!("{n} SAVED") } else { format!("{n} OF {BOOK_MAX} SAVED") };
        cap(b, d, &saved, d.x(r.0 + 24.0 + 24.0 + 12.0) + tw + d.d(12.0 + 6.0), d.y(r.1 + 18.0 + (line_h(HudFont::Glass, 25.0) - line_h(HudFont::GlassMed, 11.0)) * 0.5), hex(G_DIM, 1.0));
        let row = |label: &str, help: &str, value: &str, max: usize, id: usize, hint: Option<&'static str>| PauseItem::Row(PauseRow { label: label.to_owned(), help: help.to_owned(), val: PauseVal::Text { hint, value: value.to_owned(), max, edit: self.edit_at(self.typing(id), id, value) }, dim: 1.0, sub: false });
        let items = vec![
            row("Name", "Your label for this server in the list. Empty: the name the server announces.", &draft.desc, crate::front::BOOK_DESC_MAX, super::multi_classic::E_BOOK_DESC, None),
            row("Address", "A motorhead-server: its name or IP. Any number can be saved; one is open at a time.", &draft.addr, NET_ADDR_MAX, super::multi_classic::E_BOOK_ADDR, None),
            row("Port", "The server's UDP port. Empty: 16000, the default.", &self.multi.srv_port, 5, super::multi_classic::E_BOOK_PORT, Some("16000")),
        ];
        let on_rows = sel < SRV_FIELDS;
        self.rows_in(b, d, (r.0 + 24.0, r.1 + 62.0), 552.0, 136.0, &items, if on_rows { sel } else { usize::MAX }, pulse);
        let mut mesh = Mesh::default();
        mesh.dashed([d.x(r.0 + 24.0), d.y(r.1 + 200.0)], [d.x(r.0 + 24.0 + 552.0), d.y(r.1 + 200.0)], d.d(6.0), d.d(4.0), d.w(1.0), hex(G_LINE, 0.45), d.px);
        b.mesh(&mesh);
        let issue = server_issue(self.servers(), draft, &self.multi.srv_port, edit);
        let names: &[&str] = if edit.is_some() { &["SAVE", "REMOVE", "CANCEL"] } else { &["ADD", "CANCEL"] };
        let on_save = sel == SRV_FIELDS;
        let (help, hot) = match items.get(sel) {
            Some(PauseItem::Row(row)) => (row.help.clone(), false),
            _ => match (names.get(sel - SRV_FIELDS).copied(), &issue) {
                (Some("ADD" | "SAVE"), Some(i)) if on_save => (i.clone(), true),
                (Some("ADD"), None) => ("Saves the server and opens it: its sessions appear on the list.".to_owned(), false),
                (Some("SAVE"), None) => ("Saves the label, address and port. The server is asked again if it is the open one.".to_owned(), false),
                (Some("REMOVE"), _) => ("Forgets this server. Asks first.".to_owned(), false),
                _ => ("Back to the list.".to_owned(), false),
            },
        };
        self.help_lines(b, d, &help, (r.0 + 24.0, r.1 + 210.0), 552.0, (14.0, 19.0), if hot { hex(BAD_ICON, 1.0) } else { hex(G_TEXT, 1.0) });
        if let (true, Some(i), true) = (on_rows, &issue, !draft.addr.trim().is_empty()) {
            note_red(b, d, i, d.x(r.0 + 24.0), d.y(r.1 + 260.0));
        }
        let flags: Vec<u8> = names.iter().map(|nm| if *nm == "REMOVE" { 1 } else if *nm != "CANCEL" && issue.is_some() { 2 } else { 0 }).collect();
        self.req_buttons_ex(b, d, r, names, if on_rows { usize::MAX } else { sel - SRV_FIELDS }, pulse, &flags);
    }

    /// REMOVE SERVER (540 x 240 at 370, 236, the red rim): the entry is only forgotten here; CANCEL is the first choice.
    pub(super) fn forget_requester(&self, b: &mut Batch, d: Glass, idx: usize, sel: usize, pulse: f32) {
        let Some(e) = self.servers().get(idx) else { return };
        let r = (370.0, 236.0, 540.0, 240.0);
        self.req_card_at(b, d, r, (ui_font::icon::TRASH, "REMOVE SERVER"), hex(BAD_ICON, 1.0), true);
        let text = format!("{} is only forgotten in this list. The server and its sessions stay where they are; you can add it again.", e.label(self.seen_of(e)));
        self.help_lines(b, d, &text, (r.0 + 24.0, r.1 + 64.0), 492.0, (15.0, 20.0), hex(G_TEXT, 1.0));
        let open = if self.server_open_idx() == Some(idx) { " · THE OPEN SERVER: THE NEXT ONE OPENS" } else { "" };
        note(b, d, &format!("{}{open}", e.addr.to_uppercase()), d.x(r.0 + 24.0), d.y(r.1 + 132.0));
        self.req_buttons_ex(b, d, r, &["REMOVE", "CANCEL"], sel, pulse, &[1, 0]);
    }
}

/// `.note` in the refusals' red.
fn note_red(b: &mut Batch, d: Glass, s: &str, x: f32, top: f32) {
    txt(b, d, HudFont::GlassMed, 11.0, 1.0, hex(BAD_ICON, 1.0), s, x, top, None);
}
