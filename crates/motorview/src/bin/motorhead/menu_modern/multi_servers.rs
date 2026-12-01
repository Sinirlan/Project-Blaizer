//! REMASTER Multi page, the saved servers (#621): the INTERNET tab's SERVERS card of `lobby.html`
//! (`reference_materials/ui-overhaul/multi-overhaul/`). The list is the Classic address book (`NetBookN ADDRESS
//! DESCRIPTION`, `Settings::net_book`, at most `BOOK_MAX`), so both menus show the same servers; `NetServer` stays
//! "the server opened last" and is the one the page opens. One server is open at a time (one connection, `Game::net`):
//! moving the cursor never connects, Enter on another server switches. What the page learnt about a server (its own
//! name, its ping, whether it answered) is kept per address in `MultiUi::seen` for the rows that are not open; the open
//! one reads its live connection. This file is the logic (data helpers, keys, the add / edit / forget requesters),
//! `multi_servers_draw.rs` the drawing.
//!
//! Phase 2: the rows that are not open are asked for their status without joining (`motor_net::query`) when the tab
//! opens, on REFRESH and after an edit: a status query each, answered with the server's name (`Info`), by a server
//! of before the query with a refusal (up, no name), or not at all (red). A row never heard from blinks amber while
//! it is asked; one heard from keeps its look until the new answer. Never in a `--multi-state` preview.
//!
//! Deviations from the mockup [design choice]: a label is at most `BOOK_DESC_MAX` (31) characters, not 24, so Classic's
//! descriptions fit; the edit key is F (the keyboard has no F2 glyph in the hint font) as well as F2, the pad's Y;
//! delete is Delete and the pad's X; the session list pages instead of scrolling; the add / edit requester has a Port
//! row of its own (#721, the mockup has only Address): the book still holds one `host:port` text, the requester splits
//! it into the draft's host and `MultiUi::srv_port` (`split_port`) and joins it on saving (`join_addr`, an empty port =
//! `DEFAULT_PORT`).

use super::multi::*;
use super::multi_classic::{E_BOOK_ADDR, E_BOOK_DESC, E_BOOK_PORT};
use super::*;
use crate::front::{BookEntry, BOOK_DESC_MAX, BOOK_MAX};
use motor_net::proto::DEFAULT_PORT;
use motor_net::query::{Heard, Probe};
use std::time::Instant;

/// Server rows the card shows at once (ADD SERVER stays pinned under them).
pub(super) const SRV_VIS: usize = 3;
/// Rows of the add / edit requester: Name, Address and Port (#721).
pub(super) const SRV_FIELDS: usize = 3;

/// What the page last learnt about a saved server (`MultiUi::seen`, by `norm_addr`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Seen {
    /// the name the server announced in its welcome (empty until it answered once)
    pub name: String,
    /// the last round trip, ms
    pub ping: Option<u32>,
    /// answered the last time it was asked
    pub ok: bool,
}

/// `host[:port]` as a comparison key: trimmed, lower case, the default port added.
pub(super) fn norm_addr(text: &str) -> String {
    let t = text.trim().to_lowercase();
    if t.is_empty() || t.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        t
    } else {
        format!("{t}:{DEFAULT_PORT}")
    }
}

/// `host[:port]` into the host and the port digits ("" when there is none): only a trailing `:digits` is a port.
pub(super) fn split_port(addr: &str) -> (String, String) {
    let t = addr.trim();
    match t.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h.to_owned(), p.to_owned()),
        _ => (t.to_owned(), String::new()),
    }
}

/// The host and the Port row as the book's `host:port`: an empty port is `DEFAULT_PORT`; Err = the refusal's text.
pub(super) fn join_addr(host: &str, port: &str) -> Result<String, String> {
    let host = host.trim();
    let port = port.trim();
    let p = if port.is_empty() { DEFAULT_PORT } else { port.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| "PORT: 1 TO 65535".to_owned())? };
    Ok(format!("{host}:{p}"))
}

/// The book entry whose address is `addr` (compared as `norm_addr`).
pub(super) fn book_find(book: &[BookEntry], addr: &str) -> Option<usize> {
    let key = norm_addr(addr);
    (!key.is_empty()).then(|| book.iter().position(|e| norm_addr(&e.addr) == key)).flatten()
}

/// What stops the add / edit requester from saving (`edit` = the entry being edited; `draft.addr` is the host, `port`
/// the Port row): an empty address, a bad port, one that is already in the list, a full list. None when it can be saved.
pub(super) fn server_issue(book: &[BookEntry], draft: &BookEntry, port: &str, edit: Option<usize>) -> Option<String> {
    if draft.addr.trim().is_empty() {
        return Some("TYPE AN ADDRESS FIRST".to_owned());
    }
    let joined = match join_addr(&draft.addr, port) {
        Ok(a) => a,
        Err(e) => return Some(e),
    };
    let key = norm_addr(&joined);
    if let Some(d) = book.iter().enumerate().position(|(i, e)| Some(i) != edit && norm_addr(&e.addr) == key) {
        return Some(format!("ALREADY IN THE LIST AS {}", book[d].label(None)));
    }
    (edit.is_none() && book.len() >= BOOK_MAX).then(|| format!("THE LIST IS FULL · {BOOK_MAX} AT MOST"))
}

impl BookEntry {
    /// The row's name: the player's own label, else the name the server announced, else its address; upper case.
    pub(super) fn label(&self, seen: Option<&Seen>) -> String {
        let l = self.desc.trim();
        let name = if !l.is_empty() { l } else { seen.map(|s| s.name.trim()).filter(|n| !n.is_empty()).unwrap_or(self.addr.trim()) };
        name.to_uppercase()
    }
}

impl Game {
    /// The saved servers (the Classic address book).
    pub(super) fn servers(&self) -> &[BookEntry] {
        &self.settings.net_book
    }

    /// The saved server that is the open one (`NetServer`), if it is in the list.
    pub(super) fn server_open_idx(&self) -> Option<usize> {
        book_find(&self.settings.net_book, &self.settings.net_server)
    }

    /// What the page knows about saved server `e` (not asked yet: None).
    pub(super) fn seen_of(&self, e: &BookEntry) -> Option<&Seen> {
        self.multi.seen.get(&norm_addr(&e.addr))
    }

    /// Entering the page and back from the Direct tab: `NetServer` is in the list (an older settings file, or an
    /// address Direct made the server), and an empty `NetServer` opens the first saved server.
    pub(super) fn servers_sync(&mut self) {
        let s = &mut self.settings;
        let mut changed = false;
        if s.net_server.is_empty() {
            if let Some(first) = s.net_book.first() {
                s.net_server = first.addr.clone();
                changed = true;
            }
        } else if book_find(&s.net_book, &s.net_server).is_none() && s.net_book.len() < BOOK_MAX {
            s.net_book.push(BookEntry { addr: s.net_server.clone(), desc: String::new() });
            changed = true;
        }
        if changed {
            self.save_settings();
        }
    }

    /// Open saved server `i`: it becomes `NetServer`, the list is asked for.
    pub(super) fn server_open(&mut self, i: usize) {
        let Some(e) = self.settings.net_book.get(i) else { return };
        self.settings.net_server = e.addr.clone();
        self.save_settings();
        self.multi.list = 0;
        self.multi_connect(Goal::Browse);
    }

    /// Keep the cursor row inside the card and the left column inside its items (once a frame).
    pub(super) fn servers_tick(&mut self) {
        let n = self.settings.net_book.len();
        let m = &mut self.multi;
        m.isel = m.isel.min(n + 2);
        if m.isel < n {
            if m.isel < m.srv_top {
                m.srv_top = m.isel;
            } else if m.isel >= m.srv_top + SRV_VIS {
                m.srv_top = m.isel + 1 - SRV_VIS;
            }
        }
        m.srv_top = m.srv_top.min(n.saturating_sub(SRV_VIS));
        // the open server's live ping goes into what the page knows
        if let (true, Some(ms)) = (self.multi_online(), self.net.as_ref().and_then(|n| n.player.client().ping_ms())) {
            let key = norm_addr(&self.multi.target);
            if let Some(s) = self.multi.seen.get_mut(&key) {
                s.ping = Some(ms);
            }
        }
        self.servers_ask();
    }

    /// Ask the saved servers that are not open how they are (`servers_tick` does it on the Internet tab).
    pub(super) fn servers_probe(&mut self) {
        self.multi.probe_due = true;
    }

    /// A status round is under way (a shot waits for it in real time).
    pub(crate) fn multi_probing(&self) -> bool {
        self.multi.probe.is_some()
    }

    /// Start the round that is due (the Remaster Internet tab, none running) and take what it heard into `seen`.
    fn servers_ask(&mut self) {
        let open = norm_addr(&self.settings.net_server);
        let m = &mut self.multi;
        if m.probe_due && m.probe.is_none() && m.tab == INTERNET && self.settings.view.modern_menu() {
            m.probe_due = false;
            let mut texts = Vec::new();
            for e in &self.settings.net_book {
                let key = norm_addr(&e.addr);
                if !key.is_empty() && key != open && m.asking.insert(key) {
                    texts.push(e.addr.trim().to_owned());
                }
            }
            if !texts.is_empty() {
                m.probe = Some((Probe::new(texts), Instant::now()));
            }
        }
        let Some((probe, t0)) = &mut m.probe else { return };
        for (text, heard) in probe.poll(t0.elapsed().as_millis() as u64) {
            let key = norm_addr(&text);
            m.asking.remove(&key);
            let s = m.seen.entry(key).or_default();
            match heard {
                // (a loopback answer can take under a millisecond: 0 would read as "no ping")
                Heard::Info { name, ping_ms, .. } => {
                    (s.ok, s.ping) = (true, Some(ping_ms.max(1)));
                    if !name.trim().is_empty() {
                        s.name = name;
                    }
                }
                Heard::Old { ping_ms } => (s.ok, s.ping) = (true, Some(ping_ms.max(1))),
                Heard::Silent => (s.ok, s.ping) = (false, None),
            }
        }
        if !probe.pending() {
            m.probe = None;
            m.asking.clear();
        }
    }

    /// The open server answered (`multi_note`): its name, and it is up.
    pub(super) fn server_answered(&mut self, name: &str) {
        if self.multi.goal != Goal::Browse {
            return;
        }
        let s = self.multi.seen.entry(norm_addr(&self.multi.target)).or_default();
        s.ok = true;
        s.name = name.to_owned();
    }

    /// A Browse connection that never came on the Internet tab: no requester, the panel says NO ANSWER and the row is
    /// red (the mockup keeps the refusal requester for a join). True when it was handled so.
    pub(super) fn server_unanswered(&mut self, connecting: bool) -> bool {
        let room = self.in_room();
        let m = &mut self.multi;
        if !connecting || m.goal != Goal::Browse || !matches!(m.modal, Modal::None) || room {
            return false;
        }
        let s = m.seen.entry(norm_addr(&m.target)).or_default();
        (s.ok, s.ping) = (false, None);
        (m.status, m.sessions, m.list_at) = (Status::Idle, Vec::new(), None);
        m.resolving_clear();
        self.net = None;
        true
    }

    // ------------------------------------------------------------ previews

    /// `--multi-state` (#621): the mockup's five saved servers.
    pub(super) fn sample_servers() -> Vec<BookEntry> {
        let e = |addr: &str, desc: &str| BookEntry { addr: addr.into(), desc: desc.into() };
        vec![e("game.sin.home:16000", ""), e("night.example.net:16000", "NIGHT LEAGUE"), e("203.0.113.7:16000", "ABE'S SERVER"), e("198.51.100.9:16000", ""), e("192.168.1.50:16000", "LAN BOX")]
    }

    /// What the page knows of `sample_servers`: four answered (with the name they announce), the last did not.
    pub(super) fn sample_seen() -> std::collections::HashMap<String, Seen> {
        let s = |name: &str, ping: Option<u32>, ok: bool| Seen { name: name.into(), ping, ok };
        [("game.sin.home:16000", s("Sin's garage", Some(38), true)), ("night.example.net:16000", s("Night League EU", Some(74), true)), ("203.0.113.7:16000", s("Garage 7", Some(187), true)), ("198.51.100.9:16000", s("Dusty Tracks", Some(112), true)), ("192.168.1.50:16000", s("", None, false))]
            .into_iter()
            .map(|(a, v)| (norm_addr(a), v))
            .collect()
    }

    // ------------------------------------------------------------ keys

    /// F / F2 / the pad's Y edit the server under the cursor, Delete / the pad's X forget it (not while typing or in a
    /// requester). True when the key was taken.
    pub(crate) fn server_row_key(&mut self, k: KeyCode) -> bool {
        let m = &self.multi;
        let on_row = m.tab == INTERNET && !m.list_focus && m.isel < self.settings.net_book.len();
        if !(self.settings.view.modern_menu() && on_row) || !matches!(m.modal, Modal::None) || self.editing.is_some() || self.in_room() || self.in_weekly() {
            return false;
        }
        match k {
            KeyCode::F2 | KeyCode::KeyF | KeyCode::F5 => self.server_form_open(Some(self.multi.isel)),
            KeyCode::Delete | KeyCode::F6 => self.multi.modal = Modal::Forget { idx: self.multi.isel, sel: 1 },
            _ => return false,
        }
        self.sfx.push(Sfx::Menu(ev::SELECT));
        true
    }

    /// The add (`None`) or edit requester: the draft starts as the entry.
    pub(super) fn server_form_open(&mut self, edit: Option<usize>) {
        if edit.is_none() && self.settings.net_book.len() >= BOOK_MAX {
            self.ev_override = Some(ev::SELECT_ERROR);
            return;
        }
        let e = edit.and_then(|i| self.settings.net_book.get(i).cloned()).unwrap_or_default();
        let (host, port) = split_port(&e.addr);
        self.multi.classic.draft = BookEntry { addr: host, desc: e.desc };
        self.multi.srv_port = port;
        self.multi.modal = Modal::Server { sel: 0, edit };
    }

    /// The requester's SAVE / ADD: the entry is written, a new one opens, an edited open one asks again.
    fn server_save(&mut self, edit: Option<usize>) {
        let c = &self.multi.classic.draft;
        let host = BookEntry { addr: c.addr.trim().to_owned(), desc: c.desc.trim().chars().take(BOOK_DESC_MAX).collect() };
        let joined = join_addr(&host.addr, &self.multi.srv_port);
        let (true, Ok(addr)) = (server_issue(&self.settings.net_book, &host, &self.multi.srv_port, edit).is_none(), joined) else {
            self.ev_override = Some(ev::SELECT_ERROR);
            return;
        };
        let draft = BookEntry { addr, desc: host.desc };
        let open = self.server_open_idx();
        self.multi.modal = Modal::None;
        match edit {
            None => {
                self.settings.net_book.push(draft);
                let i = self.settings.net_book.len() - 1;
                self.multi.isel = i;
                self.server_open(i);
            }
            Some(i) => {
                self.settings.net_book[i] = draft;
                if open == Some(i) {
                    // the open server: its (new) address is what the page asks
                    self.server_open(i);
                } else {
                    self.save_settings();
                    self.servers_probe();
                }
            }
        }
    }

    /// The requester's REMOVE: only the entry is forgotten. The open server gives way to the next one.
    fn server_forget(&mut self, idx: usize) {
        if idx >= self.settings.net_book.len() {
            return;
        }
        let open = self.server_open_idx();
        self.settings.net_book.remove(idx);
        let n = self.settings.net_book.len();
        self.multi.isel = self.multi.isel.min(n);
        self.multi.modal = Modal::None;
        if open == Some(idx) || open.is_none() {
            if n > 0 {
                self.server_open(idx.min(n - 1));
            } else {
                self.settings.net_server.clear();
                self.save_settings();
                self.net = None;
                self.multi.resolving_clear();
                (self.multi.status, self.multi.sessions, self.multi.list_at) = (Status::Idle, Vec::new(), None);
            }
        } else {
            self.save_settings();
        }
    }

    /// The keys of the add / edit and forget requesters (`multi_modal_key`); the end sound when a key does nothing.
    pub(super) fn server_modal_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) -> Option<u32> {
        match self.multi.modal {
            Modal::Server { sel, edit } => {
                let buttons = if edit.is_some() { 3 } else { 2 };
                let total = SRV_FIELDS + buttons;
                if back {
                    self.multi.modal = Modal::None;
                } else if up || down {
                    // Up from a button goes to the last row, not to the button above it
                    let to = if up { if sel >= SRV_FIELDS { SRV_FIELDS - 1 } else { sel.saturating_sub(1) } } else { (sel + 1).min(total - 1) };
                    if let Modal::Server { sel, .. } = &mut self.multi.modal {
                        *sel = to;
                    }
                    return Some(if to == sel { ev::CURSOR_END } else if down { ev::CURSOR_DOWN } else { ev::CURSOR_UP });
                } else if (left || right) && sel >= SRV_FIELDS {
                    let to = (sel as i32 + if right { 1 } else { -1 }).clamp(SRV_FIELDS as i32, total as i32 - 1) as usize;
                    if let Modal::Server { sel, .. } = &mut self.multi.modal {
                        *sel = to;
                    }
                } else if enter {
                    match sel {
                        0 => self.multi_edit(E_BOOK_DESC),
                        1 => self.multi_edit(E_BOOK_ADDR),
                        2 => self.multi_edit(E_BOOK_PORT),
                        b if b == total - 1 => self.multi.modal = Modal::None,
                        b if edit.is_some() && b == SRV_FIELDS + 1 => self.multi.modal = Modal::Forget { idx: edit.unwrap_or(0), sel: 1 },
                        _ => {
                            if server_issue(&self.settings.net_book, &self.multi.classic.draft, &self.multi.srv_port, edit).is_some() {
                                return Some(ev::SELECT_ERROR);
                            }
                            self.server_save(edit);
                        }
                    }
                }
            }
            Modal::Forget { idx, sel } => {
                if left || right {
                    if let Modal::Forget { sel, .. } = &mut self.multi.modal {
                        *sel = usize::from(right);
                    }
                } else if back || (enter && sel == 1) {
                    self.multi.modal = Modal::None;
                } else if enter {
                    self.server_forget(idx);
                }
            }
            _ => {}
        }
        None
    }

    /// The left column of the INTERNET tab on Enter: a server (switch, or on to its sessions, or try again), ADD SERVER,
    /// CREATE SESSION, REFRESH. Returns the sound when it refuses.
    pub(super) fn server_enter(&mut self) -> Option<u32> {
        let n = self.settings.net_book.len();
        let (isel, open) = (self.multi.isel, self.server_open_idx());
        let (online, card) = (self.multi_online(), self.weekly_card_shown());
        if isel < n {
            if open != Some(isel) {
                self.server_open(isel);
            } else if online && (!self.list_rows().is_empty() || card) {
                (self.multi.list_focus, self.multi.card_focus) = (true, card);
            } else if !online && self.multi.status != Status::Connecting {
                self.multi_connect(Goal::Browse);
            } else {
                // waiting for the answer, or a server with no session to go to
                return Some(ev::SELECT_ERROR);
            }
            return None;
        }
        match isel - n {
            0 => self.server_form_open(None),
            1 if online => self.multi.modal = Modal::Create(0),
            2 if !self.settings.net_server.is_empty() => {
                // asking again: a connection that is up lists at once, else it connects; the other servers' status too
                match self.net.as_mut().filter(|_| online) {
                    Some(n) => n.player.refresh(),
                    None => self.multi_connect(Goal::Browse),
                }
                self.servers_probe();
            }
            _ => return Some(ev::SELECT_ERROR),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(addr: &str, desc: &str) -> BookEntry {
        BookEntry { addr: addr.into(), desc: desc.into() }
    }

    #[test]
    fn an_address_is_compared_with_its_default_port() {
        assert_eq!(norm_addr("  Game.Example "), "game.example:16000");
        assert_eq!(norm_addr("game.example:16000"), norm_addr("GAME.example"));
        assert_ne!(norm_addr("game.example:16001"), norm_addr("game.example"));
        assert_eq!(norm_addr(" "), "");
    }

    #[test]
    fn the_book_is_searched_by_address() {
        let book = vec![e("a.example:16000", "A"), e("b.example", "B")];
        assert_eq!(book_find(&book, "B.EXAMPLE:16000"), Some(1));
        assert_eq!(book_find(&book, "c.example"), None);
        assert_eq!(book_find(&book, ""), None);
    }

    #[test]
    fn the_form_refuses_an_empty_or_a_known_address() {
        let book = vec![e("a.example:16000", "NIGHT"), e("b.example", "")];
        assert_eq!(server_issue(&book, &e("", "x"), "", None).as_deref(), Some("TYPE AN ADDRESS FIRST"));
        assert_eq!(server_issue(&book, &e("A.example", ""), "", None).as_deref(), Some("ALREADY IN THE LIST AS NIGHT"));
        assert_eq!(server_issue(&book, &e("a.example", ""), "16000", None).as_deref(), Some("ALREADY IN THE LIST AS NIGHT"));
        assert_eq!(server_issue(&book, &e("a.example", ""), "16001", None), None, "another port is another server");
        assert_eq!(server_issue(&book, &e("a.example", ""), "", Some(0)), None, "an entry may keep its own address");
        assert_eq!(server_issue(&book, &e("a.example", ""), "", Some(1)).as_deref(), Some("ALREADY IN THE LIST AS NIGHT"));
        assert_eq!(server_issue(&book, &e("c.example", ""), "", None), None);
        assert_eq!(server_issue(&book, &e("c.example", ""), "70000", None).as_deref(), Some("PORT: 1 TO 65535"));
        let full: Vec<BookEntry> = (0..BOOK_MAX).map(|i| e(&format!("h{i}.example"), "")).collect();
        assert!(server_issue(&full, &e("new.example", ""), "", None).unwrap().starts_with("THE LIST IS FULL"));
        assert_eq!(server_issue(&full, &e("h3.example", "label"), "", Some(3)), None);
    }

    #[test]
    fn the_port_is_split_off_and_joined_again() {
        assert_eq!(split_port(" game.example:16001 "), ("game.example".to_owned(), "16001".to_owned()));
        assert_eq!(split_port("game.example"), ("game.example".to_owned(), String::new()));
        assert_eq!(split_port("game.example:"), ("game.example:".to_owned(), String::new()));
        assert_eq!(join_addr("game.example", ""), Ok("game.example:16000".to_owned()));
        assert_eq!(join_addr(" game.example ", " 17000"), Ok("game.example:17000".to_owned()));
        assert!(join_addr("game.example", "0").is_err());
        assert!(join_addr("game.example", "65536").is_err());
        assert_eq!(join_addr("game.example", "65535"), Ok("game.example:65535".to_owned()));
    }

    #[test]
    fn a_row_is_named_by_label_then_announced_name_then_address() {
        let seen = Seen { name: "Garage 7".into(), ping: Some(40), ok: true };
        assert_eq!(e("a.example", "Mine").label(Some(&seen)), "MINE");
        assert_eq!(e("a.example", "").label(Some(&seen)), "GARAGE 7");
        assert_eq!(e("a.example", " ").label(None), "A.EXAMPLE");
    }
}
