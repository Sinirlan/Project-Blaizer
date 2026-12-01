//! CLASSIC Multi page (#7 phase 8): the original's lobby states of the Multi screen, drawn from its own MENU.SPR
//! sprites at their sprpos set 9 slots, driven by the connection logic of the Remaster page (`multi.rs`).
//!
//! The original has no lobby screens of its own [O]: descriptor 6 (init `0x463e04`, draw `0x463f84`, keys
//! `0x464ad4`) is a state machine in `0x751674`: 0 the two rows, 1 the join view (row 0) or the create form (row 1),
//! 2 / 3 searching, 4 the session list, 0x10 the address-book entry editor (re-notes/08 "The Multi page"). Ours keeps
//! those states (`CState`). Mapped onto the new netcode [design choices]: the Local search tab holds "this PC" (a game
//! hosting on this computer); the Address book holds servers (`NetBookN`); the protocol row of the create form picks
//! where the session lives ("this PC" or the last-used server); the IPX / Modem / Serial rows are not shown. The
//! room (part b) is a page of our own in the same frame [design choice: the original's chat lobby ran inside its race
//! engine, its layout is unknown [U]]: the rows READY, CAR, TRACK, LAPS and LEAVE ROOM, the players, the last chat
//! lines; its logic is the Remaster room's (`multi_room.rs`).
//!
//! The weekly challenge (#578 phase 7) is the session list's first line while the server has one, with a room of its own
//! (`classic_weekly`) [design choice: the original has no such mode]; its logic is `weekly.rs`'s.

use super::multi::{Busy, Goal, Modal, Status, E_CREATE_NAME, E_CREATE_PW, E_JOIN_PW};
use super::multi_room::ROOM_ROWS;
use super::weekly::{Focus, W_TODAY, W_WEEK};
use super::*;
use motor_net::proto::{Phase, Weather, WeatherPick};

/// The room's rows are 18 px apart (the create form's 24: the eight rows of #412, #638 and #705 would run into the
/// room's lines and the chat).
const ROW_PITCH: f32 = 18.0;
/// The room's players list stands this far right of the session list's spot: the weather row's value ("heavy rain",
/// #638) reaches past it.
const PLAYERS_DX: f32 = 28.0;

/// The address book's text fields in `Game::editing` (the Remaster page has 20..=29, the race chat 30).
pub(crate) const E_BOOK_DESC: usize = 31;
pub(crate) const E_BOOK_ADDR: usize = 32;
/// #721: the Remaster ADD / EDIT SERVER requester's Port row (the Classic editor has none)
pub(crate) const E_BOOK_PORT: usize = 33;

/// CLASSIC 0x4656b3 / 0x465754: the session fields' width (0x90 px) and the address-book editor's (188 px).
const FIELD_W: f32 = 144.0;
const BOOK_W: f32 = 188.0;
/// CLASSIC 0x4656ed: the text cursor "|" blinks with this period (`[0x4bdd5c]` = 200 ms), on for its first half.
const CURSOR_MS: u64 = 200;
/// Rows of the lists (`0x462128`, the pushed row count 8), and PgUp / PgDn's step.
const LIST_ROWS: usize = 8;
/// Local search's rows: "this PC" and the LAN games (#411) scroll in the room above the Address book tab
const LOCAL_ROWS: usize = 3;
const PAGE_STEP: usize = 5;
/// Create form rows (create session, session name, session password, protocol) and editor rows (description,
/// protocol, ip address).
const CREATE_ROWS: usize = 4;
const EDIT_ROWS: usize = 3;

// CLASSIC 0x464ad4: the page's own sound events (menusound.cfg numbers)
/// Left and Esc on a form (0xc)
const S_LEFT: u32 = 12;
/// Right and Enter into a view (0xd)
const S_RIGHT: u32 = 13;
/// Esc / Left out of the session list or the editor (0x1a)
const S_BACK: u32 = 26;

/// The page's state (`0x751674`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CState {
    /// 0: "join an existing game" / "create session"
    #[default]
    Rows,
    /// 1, row 0: the Local search and Address book lists, the entry's details, the hints
    Join,
    /// 2 / 3: "Searching for sessions." until the server's list comes
    Search,
    /// 4: the server's sessions under the Sessions tab
    Sessions,
    /// 0x10: a new address-book entry
    Editor,
    /// 1, row 1: the create form
    Create,
}

#[derive(Default)]
pub(crate) struct ClassicLobby {
    pub state: CState,
    /// the join view's cursor (`0x75167c`): 0 = this PC and 1..=L the games found on the network (Local search, #411),
    /// then the address book
    pub jsel: usize,
    /// the LAN games the cursor was counted against (`classic_tick` keeps it on its entry when they change)
    lan_ids: Vec<u64>,
    /// the create form's row (`[0x7511b0+0x14]`)
    pub csel: usize,
    /// the create form's protocol: 0 = this PC, 1 = the server (`NetServer`)
    pub proto: usize,
    /// the editor's row (`0x751680`)
    pub esel: usize,
    /// the entry being made in the editor
    pub draft: crate::front::BookEntry,
    /// Delete's requester: its button
    pub del: Option<usize>,
    /// the room (or the weekly challenge's) was up last frame
    was_in_room: bool,
    /// #578: the cursor of the session list is on the WEEKLY CHALLENGE entry above the sessions
    pub on_weekly: bool,
}

impl ClassicLobby {
    /// The page entered (0x463e04 clears the state and the row; the entry cursor `0x75167c` stays). `quiet`: the
    /// page comes up on a connection that ended: a view that needs one goes back to the join view.
    pub(super) fn entered(self, quiet: bool) -> ClassicLobby {
        let state = match self.state {
            _ if !quiet => CState::Rows,
            CState::Search | CState::Sessions | CState::Editor => CState::Join,
            s => s,
        };
        // the page starts with no LAN game found: a cursor on one goes to "this PC", one in the book stays on its entry
        let lan = self.lan_ids.len();
        let jsel = if (1..=lan).contains(&self.jsel) { 0 } else { self.jsel.saturating_sub(if self.jsel > lan { lan } else { 0 }) };
        ClassicLobby { state, jsel, proto: self.proto, ..Default::default() }
    }
}

/// The Classic page types into these fields itself (`Game::classic_edit_key`).
pub(crate) fn classic_owns(row: usize) -> bool {
    matches!(row, E_CREATE_NAME | E_CREATE_PW | E_BOOK_DESC | E_BOOK_ADDR)
}

/// Characters of FONT1 a line of the requester holds beside its warning sign (about 200 px).
const REQ_CHARS: usize = 24;

/// `text` cut to `REQ_CHARS` at a word, with "..." when it was longer.
fn req_clip(text: &str) -> String {
    if text.chars().count() <= REQ_CHARS {
        return text.to_owned();
    }
    let cut: String = text.chars().take(REQ_CHARS - 3).collect();
    cut.rsplit_once(' ').map_or(cut.clone(), |(a, _)| a.to_owned()) + "..."
}

/// The first sentence of a text, with its full stop.
fn first_sentence(text: &str) -> String {
    text.split_once(". ").map_or(text.trim_end_matches('.'), |(a, _)| a).to_owned() + "."
}

/// "CAN'T JOIN" -> "Can't join."
fn sentence_case(title: &str) -> String {
    let t = title.to_lowercase();
    let mut c = t.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>() + ".")
}

/// A refusal or an end as the MENU.SPR requester's two short lines (the Remaster page's `ErrView` titles, in the
/// original requesters' sentence case) [design choice: the original has no such messages].
fn classic_err_lines(v: &super::multi::ErrView) -> [String; 2] {
    let l = |a: &str, b: &str| [a.to_owned(), b.to_owned()];
    match v.title.as_str() {
        "NO ANSWER" => l("No answer.", "Check the address."),
        "CONNECTION LOST" => l("Connection lost.", "No answer for 10 s."),
        "SERVER FULL" => l("The server is full.", "Try again later."),
        "SESSION FULL" => l("The session is full.", "Pick another session."),
        "SESSION CLOSED" => l("The session was closed.", ""),
        "REMOVED" => l("The owner removed you", "from the session."),
        "GAME DATA DIFFERS" => l("Your game data differs", "from the owner's."),
        "CAR MISSING" => l("A car of the session is", "not in your install."),
        "TOO FAST" => l("Too many requests.", "Wait a moment."),
        "BANNED" => l("The server does not", "let you in."),
        "NO SUCH SESSION" => l("The session is gone.", "Pick another session."),
        "SERVER BUSY" => l("The server has no room", "for another session."),
        "NAME NOT USABLE" => l("The server refused", "your player name."),
        "SERVER CLOSED" => l("The server shut down.", ""),
        "CAN'T HOST" => l("Can't host on this PC.", "Is the port in use?"),
        "DROPPED" => l("Loading took too long.", "The race went on."),
        "CAN'T JOIN" if v.note.starts_with("YOURS") => l("Can't join.", "Different game version."),
        "CAN'T JOIN" if v.note.starts_with("PROTOCOL") => l("Can't join.", "Different protocol."),
        title => [sentence_case(title), req_clip(&first_sentence(&v.text))],
    }
}

/// A wet week's words on the Classic weekly pages (#638); a dry week says nothing.
fn weather_words(w: Weather) -> Option<&'static str> {
    match w {
        Weather::Dry => None,
        Weather::Light => Some("Light rain"),
        Weather::Heavy => Some("Heavy rain"),
    }
}

impl Game {
    /// The Classic page shows its first state (the two rows, drawn by `multi_screen` as before).
    pub(crate) fn classic_on_rows(&self) -> bool {
        self.multi.classic.state == CState::Rows && !self.in_room() && !self.in_weekly()
    }

    fn classic_sound(&mut self, e: u32) {
        self.ev_override = Some(e);
    }

    /// The Local search entries: "this PC" and the games found on the network (#411).
    fn local_len(&self) -> usize {
        1 + self.multi.lan_hosts.len()
    }

    /// Every entry of the join view: the Local search's, then the address book's.
    fn book_len(&self) -> usize {
        self.local_len() + self.settings.net_book.len()
    }

    /// "this PC" as friends reach it: this PC's address on its network and the Host port.
    fn this_pc_addr(&self) -> String {
        format!("{}:{}", self.multi.lan.as_deref().unwrap_or("127.0.0.1"), self.settings.net_port)
    }

    /// The server the create form's second protocol choice means: the address-book entry of `NetServer`, else the
    /// address itself; None while no server was used.
    fn classic_server_label(&self) -> Option<String> {
        let s = &self.settings;
        if s.net_server.is_empty() {
            return None;
        }
        Some(s.net_book.iter().find(|e| e.addr == s.net_server && !e.desc.is_empty()).map_or_else(|| s.net_server.clone(), |e| e.desc.clone()))
    }

    // ------------------------------------------------------------ once a frame

    /// `multi_tick` on the Classic page: the list that came ends the search, a lost connection ends the list,
    /// leaving the room shows the list again.
    pub(super) fn classic_tick(&mut self) {
        let in_room = self.in_room() || self.in_weekly();
        let alive = self.net_lobby_alive();
        let c = &mut self.multi.classic;
        if std::mem::replace(&mut c.was_in_room, in_room) && !in_room {
            c.state = if alive { CState::Sessions } else { CState::Join };
            if let Some(n) = self.net.as_mut().filter(|_| alive) {
                n.player.refresh();
            }
        }
        // #411: LAN games came or went: the cursor stays on its entry (a game that went: "this PC")
        let ids: Vec<u64> = self.multi.lan_hosts.iter().map(|h| h.host_id).collect();
        let c = &mut self.multi.classic;
        if ids != c.lan_ids {
            let old = 1 + c.lan_ids.len();
            c.jsel = match c.jsel {
                0 => 0,
                j if j < old => ids.iter().position(|&i| i == c.lan_ids[j - 1]).map_or(0, |p| p + 1),
                j => j - old + 1 + ids.len(),
            };
            c.lan_ids = ids;
        }
        let c = &mut self.multi.classic;
        // 0x465358: the list came (an empty one too: ours says so, the original went back to the join view [O])
        if c.state == CState::Search && self.multi.list_at.is_some() {
            c.state = CState::Sessions;
            self.multi.list = 0;
        }
        // the connection ended (a requester says why): nothing to list
        if matches!(c.state, CState::Search | CState::Sessions) && self.multi.status == Status::Idle {
            c.state = CState::Join;
        }
    }

    // ------------------------------------------------------------ the keys

    /// The keys of the Classic page (typing goes to `classic_edit_key`).
    pub(crate) fn classic_key(&mut self, k: KeyCode) {
        let (up, down, left, right) = (k == KeyCode::ArrowUp, k == KeyCode::ArrowDown, k == KeyCode::ArrowLeft, k == KeyCode::ArrowRight);
        // as `Game::key_inner`: Space is Enter, Backspace is Esc
        let enter = matches!(k, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(k, KeyCode::Escape | KeyCode::Backspace);
        if let Some(sel) = self.multi.classic.del {
            return self.classic_del_key(k, sel);
        }
        if !matches!(self.multi.modal, Modal::None) {
            return self.classic_modal_key(k);
        }
        if self.in_weekly() {
            return self.classic_weekly_key(k);
        }
        if self.in_room() {
            return self.classic_room_key(k);
        }
        match self.multi.classic.state {
            CState::Rows => self.classic_rows_key(up, down, enter, back),
            CState::Join => self.classic_join_key(k, up, down, right, enter, back),
            CState::Search => {
                if back {
                    self.classic_drop();
                    self.multi.classic.state = CState::Join;
                    self.classic_sound(S_BACK);
                }
            }
            CState::Sessions => {
                let n = self.multi.sessions.len();
                // #578: the WEEKLY CHALLENGE entry is the list's first line (only while the server sent its card)
                let card = self.weekly_card_shown();
                if self.classic_on_weekly() {
                    if down && n > 0 {
                        (self.multi.classic.on_weekly, self.multi.list) = (false, 0);
                        self.ev_override = Some(ev::CURSOR_DOWN);
                    } else if up || down {
                        self.ev_override = Some(ev::CURSOR_END);
                    } else if enter {
                        self.classic_sound(ev::SELECT);
                        self.weekly_join();
                    } else if back || left {
                        self.classic_drop();
                        self.multi.classic.state = CState::Join;
                        self.classic_sound(S_BACK);
                    }
                } else if up && card && self.multi.list == 0 {
                    self.multi.classic.on_weekly = true;
                    self.ev_override = Some(ev::CURSOR_UP);
                } else if up || down {
                    self.ev_override = Self::step(&mut self.multi.list, n.max(1), down);
                } else if enter {
                    if n == 0 {
                        self.classic_sound(ev::SELECT_ERROR);
                    } else {
                        self.classic_sound(ev::SELECT);
                        self.multi_pick();
                    }
                } else if back || left {
                    self.classic_drop();
                    self.multi.classic.state = CState::Join;
                    self.classic_sound(S_BACK);
                }
            }
            CState::Editor | CState::Create => self.classic_form_key(up, down, left, right, enter, back),
        }
    }

    /// The first state: 0x464ad4 rows (the cursor is `Game::sel`, as before), Enter opens the row's view.
    fn classic_rows_key(&mut self, up: bool, down: bool, enter: bool, back: bool) {
        if up || down {
            let to = if up { self.sel.checked_sub(1) } else { Some(self.sel + 1).filter(|&i| i < 2) };
            self.ev_override = Some(match to {
                Some(i) => {
                    self.sel = i;
                    if up { ev::CURSOR_UP } else { ev::CURSOR_DOWN }
                }
                None => ev::CURSOR_END,
            });
        } else if enter {
            self.classic_sound(S_RIGHT);
            if self.sel == 0 {
                self.classic_seed_book();
                self.multi.classic.state = CState::Join;
                self.multi.classic.jsel = self.multi.classic.jsel.min(self.book_len() - 1);
            } else {
                let c = &mut self.multi.classic;
                (c.state, c.csel) = (CState::Create, 0);
                if self.settings.net_server.is_empty() {
                    self.multi.classic.proto = 0;
                }
            }
        } else if back {
            self.multi_leave();
        }
    }

    /// An empty address book starts with the server the Remaster page used [design choice].
    fn classic_seed_book(&mut self) {
        let s = &mut self.settings;
        if s.net_book.is_empty() && !s.net_server.is_empty() {
            let host = s.net_server.rsplit_once(':').map_or(s.net_server.as_str(), |(h, _)| h);
            let desc = host.chars().take(crate::front::BOOK_DESC_MAX).collect();
            s.net_book.push(crate::front::BookEntry { addr: s.net_server.clone(), desc });
            self.save_settings();
        }
    }

    /// The join view (0x4653f7..): the cursor through "this PC" and the address book, Insert, Delete, search.
    fn classic_join_key(&mut self, k: KeyCode, up: bool, down: bool, right: bool, enter: bool, back: bool) {
        let n = self.book_len();
        let c = &mut self.multi.classic;
        let at = c.jsel;
        let to = match k {
            KeyCode::PageUp => Some(at.saturating_sub(PAGE_STEP)),
            KeyCode::PageDown => Some((at + PAGE_STEP).min(n - 1)),
            KeyCode::Home => Some(0),
            KeyCode::End => Some(n - 1),
            _ => None,
        };
        if let Some(to) = to {
            c.jsel = to;
            self.ev_override = Some(if to == at { ev::CURSOR_END } else if to < at { ev::CURSOR_UP } else { ev::CURSOR_DOWN });
        } else if up || down {
            self.ev_override = Self::step(&mut c.jsel, n, down);
        } else if k == KeyCode::Insert {
            // 0x465b8a: a new entry named "<type>_<NN>" ("%s_%02ld"; ours has the one type, UDP)
            if self.settings.net_book.len() >= crate::front::BOOK_MAX {
                return self.classic_sound(ev::SELECT_ERROR);
            }
            let desc = format!("UDP_{:02}", self.settings.net_book.len() + 1);
            let c = &mut self.multi.classic;
            (c.state, c.esel, c.draft) = (CState::Editor, 0, crate::front::BookEntry { addr: String::new(), desc });
            self.classic_focus_field();
            self.classic_sound(S_RIGHT);
        } else if k == KeyCode::Delete {
            // 0x46559b: only the address book's entries; "Delete this entry." / Yes, NO! (starts on NO!, as the demo file's)
            if at >= n - self.settings.net_book.len() {
                c.del = Some(1);
                self.classic_sound(ev::REQUESTER);
            } else {
                self.classic_sound(ev::SELECT_ERROR);
            }
        } else if right || enter {
            self.classic_sound(S_RIGHT);
            self.classic_search();
        } else if back {
            self.multi.classic.state = CState::Rows;
            self.classic_sound(S_LEFT);
        }
    }

    fn classic_del_key(&mut self, k: KeyCode, sel: usize) {
        let (r, e) = requester_key(k, sel);
        match r {
            Req::Move(sel) => self.multi.classic.del = Some(sel),
            Req::Pick(i) => {
                self.multi.classic.del = None;
                let at = self.multi.classic.jsel;
                let local = self.local_len();
                if let Some(k) = at.checked_sub(local).filter(|&k| i == 0 && k < self.settings.net_book.len()) {
                    self.settings.net_book.remove(k);
                    self.save_settings();
                    self.multi.classic.jsel = at.min(self.book_len() - 1);
                }
            }
            Req::None => {}
        }
        if let Some(e) = e {
            self.sfx.push(Sfx::Menu(e));
        }
    }

    /// Enter on the join view: ask the entry's server for its sessions ("this PC": the Host port on this computer; a
    /// game found on the network: its address, #411).
    fn classic_search(&mut self) {
        let at = self.multi.classic.jsel;
        let local = self.local_len();
        let lan = at.checked_sub(1).and_then(|i| self.multi.lan_hosts.get(i)).map(|h| h.addr.to_string());
        let addr = match at.checked_sub(local).and_then(|i| self.settings.net_book.get(i)) {
            _ if lan.is_some() => lan.unwrap_or_default(),
            Some(e) => {
                let a = e.addr.clone();
                // the server used last is the Remaster page's too, and the create form's second protocol choice
                if self.settings.net_server != a {
                    self.settings.net_server = a.clone();
                    self.save_settings();
                }
                a
            }
            None => format!("127.0.0.1:{}", self.settings.net_port),
        };
        self.multi.browse_to = Some(addr);
        self.multi_connect(Goal::Browse);
        self.multi.classic.state = CState::Search;
    }

    /// End the page's connection (Esc out of the search or the list).
    fn classic_drop(&mut self) {
        self.net = None;
        let m = &mut self.multi;
        (m.status, m.sessions, m.list_at, m.pending, m.create_on_connect) = (Status::Idle, Vec::new(), None, None, false);
        m.resolving_clear();
    }

    /// The text field of the focused form row, if it is one.
    fn classic_field_id(&self) -> Option<usize> {
        let c = &self.multi.classic;
        match (c.state, if c.state == CState::Editor { c.esel } else { c.csel }) {
            (CState::Create, 1) => Some(E_CREATE_NAME),
            (CState::Create, 2) => Some(E_CREATE_PW),
            (CState::Editor, 0) => Some(E_BOOK_DESC),
            (CState::Editor, 2) => Some(E_BOOK_ADDR),
            _ => None,
        }
    }

    /// CLASSIC 0x4656a4: the focused text row takes the typing at once (no Enter to start it).
    fn classic_focus_field(&mut self) {
        self.editing = self.classic_field_id().and_then(|id| Some((id, self.multi_field(id)?.0.clone())));
    }

    /// Up / Down on the create form or the editor.
    fn classic_form_move(&mut self, down: bool) {
        let c = &mut self.multi.classic;
        let (sel, n) = if c.state == CState::Editor { (&mut c.esel, EDIT_ROWS) } else { (&mut c.csel, CREATE_ROWS) };
        self.ev_override = Self::step(sel, n, down);
        self.classic_focus_field();
    }

    /// The create form's and the editor's keys on a row that is not typed into.
    fn classic_form_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        let c = &mut self.multi.classic;
        if up || down {
            self.classic_form_move(down);
        } else if left || right {
            // the protocol rows: this PC | the server (the editor has the one type)
            let server = !self.settings.net_server.is_empty();
            if c.state == CState::Create && c.csel == 3 && server && c.proto != usize::from(right) {
                c.proto = usize::from(right);
                self.classic_sound(if right { S_RIGHT } else { S_LEFT });
            } else {
                self.classic_sound(ev::CURSOR_END);
            }
        } else if enter {
            self.classic_confirm();
        } else if back {
            self.classic_form_back();
        }
    }

    /// Esc on a form: the create form goes back to the two rows (0xc), the editor to the join view (0x1a).
    fn classic_form_back(&mut self) {
        self.editing = None;
        let c = &mut self.multi.classic;
        if c.state == CState::Editor {
            c.state = CState::Join;
            self.classic_sound(S_BACK);
        } else {
            c.state = CState::Rows;
            self.classic_sound(S_LEFT);
        }
    }

    /// Enter on any row of a form (0x465605: 0xb, then the session is made / the entry saved).
    fn classic_confirm(&mut self) {
        self.editing = None;
        if self.multi.classic.state == CState::Editor {
            let mut e = std::mem::take(&mut self.multi.classic.draft);
            (e.addr, e.desc) = (e.addr.trim().to_owned(), e.desc.trim().to_owned());
            if e.addr.is_empty() {
                // ours: an entry needs an address
                self.multi.classic.draft = e;
                self.classic_focus_field();
                return self.classic_sound(ev::SELECT_ERROR);
            }
            self.settings.net_book.push(e);
            self.save_settings();
            let last = self.book_len() - 1;
            let c = &mut self.multi.classic;
            (c.state, c.jsel) = (CState::Join, last);
            return self.classic_sound(ev::SELECT);
        }
        self.classic_sound(ev::SELECT);
        self.classic_create();
    }

    /// Create session: on this PC (the server on a thread, as Host on this PC) or on the server used last.
    fn classic_create(&mut self) {
        let name = self.multi.create.name.trim().to_owned();
        if name.is_empty() {
            return self.classic_sound(ev::SELECT_ERROR);
        }
        self.multi.create.name = name.clone();
        if self.multi.classic.proto == 0 || self.settings.net_server.is_empty() {
            self.multi.host = self.multi.create.clone();
            self.multi.port = self.settings.net_port.to_string();
            self.multi.browse_to = None;
            self.multi_host();
        } else {
            self.multi.browse_to = None;
            self.multi_connect(Goal::Browse);
            self.multi.create_on_connect = true;
            self.multi.modal = Modal::Busy(Busy::Joining(name));
        }
    }

    /// The typing keys of the Classic page's fields (`Game::edit_key` hands them over; `old` = the text before).
    pub(crate) fn classic_edit_key(&mut self, row: usize, old: String, k: KeyCode) {
        match k {
            KeyCode::ArrowUp | KeyCode::ArrowDown => self.classic_form_move(k == KeyCode::ArrowDown),
            KeyCode::Enter | KeyCode::NumpadEnter => self.classic_confirm(),
            KeyCode::Escape => self.classic_form_back(),
            _ => self.editing = Some((row, old)),
        }
    }

    /// A requester of the connection: a refusal (Retry / OK), the wait (Cancel); the password is typed.
    fn classic_modal_key(&mut self, k: KeyCode) {
        let (r, e) = match &self.multi.modal {
            Modal::Error(view, sel) if view.retry => requester_key(k, *sel),
            Modal::Error(..) | Modal::Busy(_) => match requester_key(k, 0) {
                (Req::Move(_), _) => (Req::None, None),
                other => other,
            },
            _ => (Req::None, None),
        };
        if let Some(e) = e {
            self.sfx.push(Sfx::Menu(e));
        }
        match (r, &mut self.multi.modal) {
            (Req::Move(to), Modal::Error(_, sel)) => *sel = to,
            (Req::Pick(i), Modal::Error(view, _)) => {
                let retry = view.retry && i == 0;
                self.multi.modal = Modal::None;
                if retry {
                    match self.multi.classic.state {
                        CState::Create => self.classic_create(),
                        _ => self.classic_search(),
                    }
                }
            }
            (Req::Pick(_), Modal::Busy(_)) => {
                self.multi.modal = Modal::None;
                self.classic_drop();
                if self.multi.classic.state != CState::Create {
                    self.multi.classic.state = CState::Join;
                }
            }
            _ => {}
        }
    }

    /// The keys of the room: the Remaster room's (`room_key`) without its chat card, which this page does not have
    /// (T types, the digits send the chat keys, `room_letter_key`).
    fn classic_room_key(&mut self, k: KeyCode) {
        let (up, down, left, right) = (k == KeyCode::ArrowUp, k == KeyCode::ArrowDown, k == KeyCode::ArrowLeft, k == KeyCode::ArrowRight);
        let enter = matches!(k, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(k, KeyCode::Escape | KeyCode::Backspace);
        self.multi.room.chat_focus = false;
        self.room_key(up, down, left, right, enter, back);
        self.multi.room.chat_focus = false;
    }

    /// #578: the cursor of the session list is on the WEEKLY CHALLENGE line (it is the only line while the server has no session).
    fn classic_on_weekly(&self) -> bool {
        self.weekly_card_shown() && (self.multi.classic.on_weekly || self.multi.sessions.is_empty())
    }

    /// The keys of the weekly room (#578): Up / Down between START RUN and LEAVE ROOM, Left / Right between THIS WEEK and TODAY,
    /// Enter, Esc; T and 0-9 chat as in the room. The Remaster room's other tabs and its table cursor are not here [design choice].
    fn classic_weekly_key(&mut self, k: KeyCode) {
        let (up, down, left, right) = (k == KeyCode::ArrowUp, k == KeyCode::ArrowDown, k == KeyCode::ArrowLeft, k == KeyCode::ArrowRight);
        let enter = matches!(k, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(k, KeyCode::Escape | KeyCode::Backspace);
        self.multi.room.chat_focus = false;
        if left || right {
            let ui = &mut self.multi.weekly;
            let to = if right { W_TODAY } else { W_WEEK };
            if ui.tab != to {
                ui.tab = to;
                ui.row = 0;
                let k = ui.kind();
                ui.page[k as usize] = 0;
                self.ev_override = Some(ev::SELECT);
            } else {
                self.ev_override = Some(ev::CURSOR_END);
            }
        } else {
            self.weekly_key(up, down, false, false, enter, back);
        }
        self.multi.room.chat_focus = false;
    }

    // ------------------------------------------------------------ drawing

    /// Whether the blinking text cursor is on now.
    fn classic_cursor_on(&self) -> bool {
        ((self.clock * 1000.0) as u64 % CURSOR_MS) < CURSOR_MS / 2
    }

    /// A text field's value at (x, y): white on the focused row, orange elsewhere, the "|" cursor at its caret while
    /// typed into (0x4656ed: after the text; moved and selected as `classic_edit_text`, #707). A focused long text shows
    /// its end, or the part round the caret.
    #[allow(clippy::too_many_arguments)]
    fn classic_field(&self, b: &mut Batch, text: &str, x: f32, y: f32, w: f32, focused: bool, id: usize) {
        if focused && self.editing.as_ref().is_some_and(|e| e.0 == id) {
            let cursor = if self.classic_cursor_on() { "|" } else { "" };
            return classic_edit_text(b, text, self.edit_marks(id, text), w, (x, y), cursor, MENU_WHITE);
        }
        let shown = clip_text(b, text, w, focused);
        menu_text(b, &shown, x, y, if focused { MENU_WHITE } else { MENU_ORANGE }, Align::Left);
    }

    /// CLASSIC 0x462128: a list of `rows` names round the current one, the `mupp` bar behind each name (flag
    /// 0x400000; frame 0 on the focused list, 1 elsewhere), the current one black on a bar (`menu_list`).
    fn classic_list(b: &mut Batch, items: &[&str], cur: usize, (x, y): (f32, f32), focused: bool, rows: usize) {
        let first = cur.min(items.len()).saturating_sub(rows / 2);
        for k in 0..items.len().saturating_sub(first).min(rows) {
            b.menu("mupp", usize::from(!focused), x - 7.0, y - 1.0 + k as f32 * 15.0);
        }
        menu_list(b, items, cur, x, y, rows, focused);
    }

    /// The Classic page in every state but the two rows: CLASSIC 0x463f84.
    pub(crate) fn multi_classic(&self, b: &mut Batch) {
        let sp = self.sp();
        let at = |slot: usize| (sp.x(MULTI_SET, slot) as f32, sp.y(MULTI_SET, slot) as f32);
        self.frame_at(b, MULTI_SET, ("multi", 3), ("scrb", 2));
        if self.in_weekly() {
            return self.classic_weekly(b, &at);
        }
        if let Some(v) = self.room_view() {
            return self.classic_room(b, &at, &v);
        }
        let c = &self.multi.classic;
        let (vx, vy) = at(0x18);
        if c.state == CState::Create {
            // 0x46401a: the four rows (slots 6..9), the focused one pulsing; the values at the slot + slot 0x18
            for (i, name) in ["tmsta", "tmssn", "tmssp", "tmpro"].into_iter().enumerate() {
                let (x, y) = at(6 + i);
                self.label(b, (MULTI_SET, 6 + i), name, x, y, c.csel == i);
            }
            let f = &self.multi.create;
            let (x, y) = at(7);
            self.classic_field(b, &f.name, x + vx, y + vy, FIELD_W, c.csel == 1, E_CREATE_NAME);
            // the original shows the password as typed [O 0x464123]
            let (x, y) = at(8);
            self.classic_field(b, &f.pw, x + vx, y + vy, FIELD_W, c.csel == 2, E_CREATE_PW);
            let (x, y) = at(9);
            let server = self.classic_server_label();
            let choices: Vec<&str> = std::iter::once("this PC").chain(server.as_deref()).collect();
            let cur = if server.is_some() { c.proto } else { 0 };
            menu_choices(b, &choices, cur, x + vx, y + vy, MenuRow { sel: c.csel == 3, on: true });
            return;
        }
        self.classic_join_view(b, &at);
        match c.state {
            CState::Sessions => self.classic_sessions(b, &at),
            CState::Editor => self.classic_editor(b, &at),
            _ => {
                // 0x464a20: the hints, from the Local search tab's y
                let hy = at(0x13).1;
                menu_text(b, "Press:", 344.0, hy + 4.0, MENU_ORANGE, Align::Left);
                for (i, t) in ["[Enter] to search", "[Insert] to add entry", "[Delete] to delete entry"].into_iter().enumerate() {
                    menu_text(b, t, 408.0, hy + [4.0, 19.0, 34.0][i], MENU_ORANGE, Align::Left);
                }
                if c.state == CState::Search {
                    // 0x465394: colour 2, centred on slot 0x19, 20 px apart
                    let (sx, sy) = at(0x19);
                    menu_text(b, "Searching for sessions.", sx, sy, MENU_WHITE, Align::Centre);
                    menu_text(b, "Please wait.", sx, sy + 20.0, MENU_WHITE, Align::Centre);
                }
            }
        }
    }

    /// The room (#7 phase 8 part b) [design choice]: the create form's rows and values (slots 6.. and 0x18) in FONT1
    /// (READY, CAR, TRACK, LAPS, WEATHER, RECORD RACE, EXTRA CARS, LEAVE ROOM; a row with no effect now is faded), the players under a heading at the
    /// session list's spot (slot 0x14, `PLAYERS_DX` right of it; the 8 rows below it), the room's state under the rows, the last chat lines on the details'
    /// rows (slots 0x16 / 0x17), the line being typed as the last one.
    fn classic_room(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32), v: &super::multi_room::RoomView) {
        let (own, lobby) = (v.owner(), v.room.phase == Phase::Lobby);
        let me = v.mine();
        let ready = me.is_some_and(|p| p.ready);
        let sel = self.multi.room.sel;
        let (x0, y0) = at(6);
        let (vx, vy) = at(0x18);
        let track = self.tracks.iter().find(|t| t.n == u32::from(v.room.track)).map_or_else(|| format!("Track {}", v.room.track), |t| t.name.clone());
        let car = me.map_or_else(String::new, |p| self.cars.iter().find(|c| c.id == u32::from(p.car)).map_or_else(|| format!("Car {}", p.car), |c| c.name.clone()));
        let weather = match v.room.weather {
            WeatherPick::Dry => "dry",
            WeatherPick::Light => "light rain",
            WeatherPick::Heavy => "heavy rain",
            WeatherPick::Random => "random",
        };
        // name, whether it has an effect now, the value (the current choice sits on a bar)
        let rec = v.room.record.as_ref();
        let rows: [(&str, bool, Vec<String>, usize); ROOM_ROWS] = [
            ("ready", lobby, vec!["not ready".into(), "ready".into()], usize::from(ready)),
            ("car", lobby && !ready, vec![car], usize::MAX),
            ("track", lobby && own, vec![track], usize::MAX),
            ("laps", lobby && own, vec![v.room.laps.to_string()], usize::MAX),
            // #638: the weather, the current one only (the four side by side would run into the players)
            ("weather", lobby && own, vec![weather.into()], usize::MAX),
            // #412: the owner switches the recording of the next races; the name is the file name offered after the race
            ("record race", lobby && own && v.records, vec!["off".into(), "on".into()], usize::from(rec.is_some())),
            // #705: the owner allows or keeps out the patch 3.0 cars
            ("extra cars", lobby && own, vec!["off".into(), "on".into()], usize::from(v.room.extra_cars)),
            ("leave room", true, Vec::new(), usize::MAX),
        ];
        for (i, (name, on, vals, cur)) in rows.iter().enumerate() {
            let y = y0 + ROW_PITCH * i as f32 + 5.0;
            let row = MenuRow { sel: sel == i, on: *on };
            menu_label(b, name, x0 + 8.0, y, row);
            let vals: Vec<&str> = vals.iter().map(String::as_str).collect();
            menu_choices(b, &vals, *cur, x0 + vx, y + vy - 5.0, row);
        }
        // the room: its name, its state, its owner, the keys
        let n = v.room.players.len();
        let head = match v.left {
            Some(s) => format!("The race loads in {} s.", s.ceil().max(1.0) as u32),
            None if !lobby => "A race is on.".to_owned(),
            None if n < usize::from(v.room.min_players) => format!("Waiting: {n} of {} players.", v.room.min_players),
            None => format!("{} of {n} ready.", v.room.players.iter().filter(|p| p.ready).count()),
        };
        let ry = y0 + ROW_PITCH * rows.len() as f32 + 2.0;
        let (px, py) = at(0x14);
        let px = px + PLAYERS_DX;
        let wide = px - x0 - 16.0;
        menu_text(b, &clip_text(b, &v.room.name, wide, false), x0 + 8.0, ry, MENU_WHITE, Align::Left);
        menu_text(b, &head, x0 + 8.0, ry + 14.0, MENU_ORANGE, Align::Left);
        let who = if own { "You are the owner.".to_owned() } else { format!("Owner: {}", v.owner_name()) };
        menu_text(b, &clip_text(b, &who, wide, false), x0 + 8.0, ry + 28.0, MENU_ORANGE, Align::Left);
        let hint = if v.stalled { "No answer, trying again." } else { "T: chat   0-9: chat keys" };
        menu_text(b, hint, x0 + 8.0, ry + 42.0, if v.stalled { MENU_WHITE } else { MENU_LAVENDER }, Align::Left);
        // the players: a bar in their colour, the name, the ping, what they are doing
        menu_text(b, "Players", px, py, MENU_BLUE, Align::Left);
        for (k, p) in v.room.players.iter().enumerate().take(LIST_ROWS) {
            let y = py + 16.0 + 15.0 * k as f32;
            let c = p.colour;
            b.rect(px, y + 1.0, 4.0, 8.0, [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]);
            let you = p.id == v.me;
            menu_text(b, &clip_text(b, &p.name, 92.0, false), px + 10.0, y, if you { MENU_WHITE } else { MENU_ORANGE }, Align::Left);
            if p.ping > 0 && !(you && v.stalled) {
                menu_text(b, &p.ping.to_string(), px + 148.0, y, MENU_ORANGE, Align::Right);
            }
            let state = match () {
                _ if p.away() => "away",
                _ if !lobby && p.racing => "racing",
                _ if !lobby => "waits",
                _ if p.ready => "ready",
                _ => "",
            };
            menu_text(b, state, px + 158.0, y, if p.away() { MENU_LAVENDER } else { MENU_WHITE }, Align::Left);
        }
        self.classic_chat(b, at);
    }

    /// The weekly challenge's room (#578) [design choice: the original has no such mode]: the create form's rows START RUN and
    /// LEAVE ROOM, the week's track, car, time left, your attempts and rank under them, THIS WEEK or TODAY at the session list's
    /// spot (Left / Right), the chat on the details' rows.
    fn classic_weekly(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        let Some(card) = self.weekly_card() else { return };
        let ui = &self.multi.weekly;
        let (x0, y0) = at(6);
        let (vx, vy) = at(0x18);
        let rows = [("start run", card.available > 0), ("leave room", true)];
        for (i, (name, on)) in rows.iter().enumerate() {
            let y = y0 + ROW_PITCH * i as f32 + 5.0;
            let row = MenuRow { sel: (ui.focus == Focus::Start) == (i == 0), on: *on };
            menu_label(b, name, x0 + 8.0, y, row);
            if i == 0 {
                menu_choices(b, &[if card.available > 0 { "" } else { "no attempts" }], usize::MAX, x0 + vx, y + vy - 5.0, row);
            }
        }
        let track = self.tracks.iter().find(|t| t.n == u32::from(card.track)).map_or_else(|| format!("Track {}", card.track), |t| t.name.clone());
        let car = self.cars.iter().find(|c| c.id == u32::from(card.car)).map_or_else(|| format!("Car {}", card.car), |c| c.name.clone());
        let wide = at(0x14).0 - x0 - 16.0;
        let rank = match (card.rank, card.best_ms) {
            (Some(r), Some(ms)) => format!("Rank {r} of {}, best {}", card.ranked, super::weekly::lap(Some(ms))),
            (None, Some(ms)) => format!("Best {}", super::weekly::lap(Some(ms))),
            _ => "No time yet.".to_owned(),
        };
        let ends = self.weekly_ends_in_ms();
        let mut lines = vec![
            (format!("{track}, {car}"), MENU_WHITE),
            (format!("Week {}, {} left", card.week, super::weekly::time_left(ends).to_lowercase()), MENU_ORANGE),
            (format!("Attempts: {} left, {} used", card.available, card.used_today), MENU_ORANGE),
            (rank, MENU_ORANGE),
            (format!("{} on track now.", card.on_track), MENU_ORANGE),
        ];
        // #638: a wet week names its weather under the track and car
        if let Some(w) = weather_words(card.weather) {
            lines.insert(1, (format!("{w}."), MENU_WHITE));
        }
        let ry = y0 + ROW_PITCH * rows.len() as f32 + 12.0;
        for (i, (t, col)) in lines.iter().enumerate() {
            menu_text(b, &clip_text(b, t, wide, false), x0 + 8.0, ry + 16.0 * i as f32, *col, Align::Left);
        }
        for (i, hint) in ["Left / Right: week, today", "T: chat   0-9: chat keys"].into_iter().enumerate() {
            menu_text(b, hint, x0 + 8.0, ry + 16.0 * (lines.len() + i) as f32 + 4.0, MENU_LAVENDER, Align::Left);
        }
        // the standings of the tab: place, name (the player's own in white), the time; a time blind Sunday hides is HIDDEN
        let (px, py) = at(0x14);
        menu_text(b, if ui.tab == W_TODAY { "Today" } else { "This week" }, px, py, MENU_BLUE, Align::Left);
        let me = self.weekly_page().map(|p| p.rows.iter().position(|r| r.me));
        let Some(page) = self.weekly_page() else {
            menu_text(b, "Please wait.", px, py + 16.0, MENU_ORANGE, Align::Left);
            return self.classic_chat(b, at);
        };
        if page.rows.is_empty() {
            menu_text(b, "No time yet.", px, py + 16.0, MENU_ORANGE, Align::Left);
        }
        for (k, r) in page.rows.iter().enumerate().take(LIST_ROWS) {
            let y = py + 16.0 + 15.0 * k as f32;
            let col = if me == Some(Some(k)) { MENU_WHITE } else { MENU_ORANGE };
            menu_text(b, &format!("{}.", r.place), px + 16.0, y, col, Align::Right);
            menu_text(b, &clip_text(b, &r.name, 112.0, false), px + 22.0, y, col, Align::Left);
            let time = r.ms.map_or("hidden".to_owned(), |ms| super::weekly::lap(Some(ms)));
            menu_text(b, &time, px + 158.0, y, if r.official { col } else { MENU_LAVENDER }, Align::Left);
        }
        self.classic_chat(b, at);
    }

    /// The last chat lines at the details' rows (slot 0x16, 0x17's y apart): a player's name in their colour and their
    /// text white, the room's lines lavender in sentence case; the line being typed takes the last row.
    fn classic_chat(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        let (x, y) = at(0x16);
        let dy = at(0x17).1;
        let room = &self.multi.room;
        let typing = self.editing.as_ref().is_some_and(|e| e.0 == super::multi_room::E_CHAT);
        let rows = if typing { 2 } else { 3 };
        let w = 568.0;
        let lines = &room.chat[room.chat.len().saturating_sub(rows)..];
        let top = y + dy * (3 - lines.len() - usize::from(typing)) as f32;
        for (i, l) in lines.iter().enumerate() {
            let y = top + dy * i as f32;
            match &l.from {
                Some((name, c)) => {
                    let head = format!("{name}: ");
                    let hw = b.fnt_text(&head, x, y, 1.0, [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]);
                    menu_text(b, &clip_text(b, &l.text, w - hw, false), x + hw, y, MENU_WHITE, Align::Left);
                }
                None => {
                    let t = l.text.to_lowercase();
                    let mut cs = t.chars();
                    let t: String = cs.next().map_or(String::new(), |f| f.to_uppercase().chain(cs).collect());
                    menu_text(b, &clip_text(b, &t, w, false), x, y, MENU_LAVENDER, Align::Left);
                }
            }
        }
        if typing {
            let y = y + dy * 2.0;
            let cursor = if self.classic_cursor_on() { "|" } else { "" };
            const SAY: &str = "Say: ";
            if let Some((caret, anchor)) = self.edit_moved(super::multi_room::E_CHAT, &room.text) {
                // #707: the label scrolls away with the text, as it does with the caret at the end
                let room_w = w - b.fnt_width("|", 1.0);
                let marks = (caret + SAY.len(), anchor + SAY.len());
                classic_edit_text(b, &format!("{SAY}{}", room.text), marks, room_w, (x, y), cursor, MENU_WHITE);
            } else {
                let line = format!("{SAY}{}{cursor}", room.text);
                menu_text(b, &clip_text(b, &line, w, true), x, y, MENU_WHITE, Align::Left);
            }
        }
    }

    /// CLASSIC 0x463820 + the tabs: the entry's details, the Local search and Address book lists.
    fn classic_join_view(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        let c = &self.multi.classic;
        let book = &self.settings.net_book;
        let lan = &self.multi.lan_hosts;
        let local = 1 + lan.len();
        let jsel = c.jsel.min(local + book.len() - 1);
        // the details at slot 0x16, values slot 0x17's x further, rows slot 0x17's y apart
        let (lx, ly) = at(0x16);
        let (dx, dy) = at(0x17);
        let addr = match jsel {
            0 => self.this_pc_addr(),
            j if j < local => lan[j - 1].addr.to_string(),
            j => book[j - local].addr.clone(),
        };
        menu_text(b, "Type:", lx, ly, MENU_ORANGE, Align::Left);
        menu_text(b, "UDP", lx + dx, ly, MENU_WHITE, Align::Left);
        menu_text(b, "IP Address:", lx, ly + dy, MENU_ORANGE, Align::Left);
        // the session's details take the right column (x 240) on the list; else the line runs to the version
        let room = if c.state == CState::Sessions { at(0x1a).0 - 8.0 } else { 600.0 - lx };
        let addr = clip_text(b, &addr, room - dx, false);
        menu_text(b, &addr, lx + dx, ly + dy, MENU_WHITE, Align::Left);
        // the lists: Local search at slot 0x1b (the original's two built-in entries; ours is "this PC" and the games
        // found on the network, #411), the Address book at slot 0x15; each keeps its current entry on a bar, the one
        // with the cursor white
        let found: Vec<&str> = std::iter::once("this PC").chain(lan.iter().map(|h| h.name.as_str())).collect();
        Self::classic_list(b, &found, jsel.min(local - 1), at(0x1b), jsel < local, LOCAL_ROWS);
        let names: Vec<&str> = book.iter().map(|e| if e.desc.is_empty() { e.addr.as_str() } else { e.desc.as_str() }).collect();
        Self::classic_list(b, &names, jsel.saturating_sub(local), at(0x15), jsel >= local, LIST_ROWS);
        // the tabs: frame 0 on the one holding the cursor (`0x75073c` / `0x750738`)
        self.slot_sprite(b, (MULTI_SET, 0x12), "faddr", usize::from(jsel < local));
        self.slot_sprite(b, (MULTI_SET, 0x13), "flsea", usize::from(jsel >= local));
    }

    /// CLASSIC 0x463da4: the Sessions tab and the server's sessions at slot 0x14. The selected session's players,
    /// track and password on the details' right column (the original's Serial column) are ours, as the empty list's
    /// line.
    fn classic_sessions(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        self.slot_sprite(b, (MULTI_SET, 0x1c), "fsess", 0);
        let m = &self.multi;
        let (x, y) = at(0x14);
        // #578: the WEEKLY CHALLENGE is the first line of the list while the server has one [design choice]
        let weekly = self.weekly_card_shown();
        let on_weekly = self.classic_on_weekly();
        if m.sessions.is_empty() {
            if weekly {
                Self::classic_list(b, &["WEEKLY CHALLENGE"], 0, (x, y), true, LIST_ROWS);
                menu_text(b, "No other sessions.", x, y + 20.0, MENU_ORANGE, Align::Left);
                return self.classic_weekly_details(b, at);
            }
            menu_text(b, "No sessions on this server.", x, y, MENU_ORANGE, Align::Left);
            return;
        }
        let names: Vec<&str> = std::iter::once("WEEKLY CHALLENGE").filter(|_| weekly).chain(m.sessions.iter().map(|s| s.name.as_str())).collect();
        Self::classic_list(b, &names, if on_weekly { 0 } else { m.list + usize::from(weekly) }, (x, y), true, LIST_ROWS);
        if on_weekly {
            return self.classic_weekly_details(b, at);
        }
        let Some(s) = m.sessions.get(m.list) else { return };
        let (lx, ly) = at(0x16);
        let (dx, dy) = at(0x17);
        let rx = lx + at(0x1a).0;
        let track = self.tracks.iter().find(|t| t.n == u32::from(s.track)).map_or_else(|| format!("Track {}", s.track), |t| t.name.clone());
        let phase = match s.phase {
            Phase::Lobby => "in the room",
            _ => "racing",
        };
        let rows = [
            ("Players:", format!("{} of {}, {phase}", s.players, s.max_players)),
            ("Track:", format!("{track}, {} lap{}", s.laps, if s.laps == 1 { "" } else { "s" })),
            ("Password:", (if s.locked { "yes" } else { "no" }).to_owned()),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = ly + dy * i as f32;
            menu_text(b, k, rx, ry, MENU_ORANGE, Align::Left);
            menu_text(b, v, rx + dx, ry, MENU_WHITE, Align::Left);
        }
    }

    /// The WEEKLY CHALLENGE entry's details on the session list's right column: the week's track and car, your attempts and rank.
    fn classic_weekly_details(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        let Some(c) = self.weekly_card() else { return };
        let (lx, ly) = at(0x16);
        let (dx, dy) = at(0x17);
        let rx = lx + at(0x1a).0;
        let track = self.tracks.iter().find(|t| t.n == u32::from(c.track)).map_or_else(|| format!("Track {}", c.track), |t| t.name.clone());
        let car = self.cars.iter().find(|x| x.id == u32::from(c.car)).map_or_else(|| format!("Car {}", c.car), |x| x.name.clone());
        let rank = c.rank.map_or_else(|| "none yet".to_owned(), |r| format!("{r} of {}", c.ranked));
        let mut rows = vec![
            ("Track:", format!("{track}, {car}")),
            ("Attempts:", format!("{} left, {} used today", c.available, c.used_today)),
            ("Rank:", rank),
        ];
        // #638: a wet week has a row for its weather; the rows start one higher, as there is no room under the third
        let mut top = ly;
        if let Some(w) = weather_words(c.weather) {
            rows.insert(1, ("Weather:", w.to_owned()));
            top -= dy;
        }
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = top + dy * i as f32;
            menu_text(b, k, rx, ry, MENU_ORANGE, Align::Left);
            menu_text(b, &clip_text(b, v, 600.0 - rx - dx, false), rx + dx, ry, MENU_WHITE, Align::Left);
        }
    }

    /// CLASSIC 0x4643e1 (state 0x10): the editor's labels at their slots moved by slot 0x1e, the values at the slot +
    /// slot 0x18, x by slot 0x1d, y by slot 0x1e. Description, protocol (one type here), ip address.
    fn classic_editor(&self, b: &mut Batch, at: &dyn Fn(usize) -> (f32, f32)) {
        let c = &self.multi.classic;
        let (ox, oy) = at(0x1e);
        let (vx, vy) = at(0x18);
        let dx = at(0x1d).0;
        for (row, (slot, name)) in [(15, "tmdes"), (9, "tmpro"), (16, "tmipa")].into_iter().enumerate() {
            let (x, y) = at(slot);
            self.label(b, (MULTI_SET, slot), name, x + ox, y + oy, c.esel == row);
            let (x, y) = (x + vx + dx, y + vy + oy);
            match row {
                0 => self.classic_field(b, &c.draft.desc, x, y, BOOK_W, c.esel == 0, E_BOOK_DESC),
                1 => {
                    menu_choices(b, &["UDP"], 0, x, y, MenuRow { sel: c.esel == 1, on: true });
                }
                _ => self.classic_field(b, &c.draft.addr, x, y, BOOK_W, c.esel == 2, E_BOOK_ADDR),
            }
        }
    }

    /// The requesters over the Classic page: Delete's question, a refusal, the wait, the password.
    pub(crate) fn multi_classic_layers(&self, size: (u32, u32)) -> Vec<Layer> {
        let mut out = Vec::new();
        if let Some(sel) = self.multi.classic.del {
            out.push(self.requester_layer(size, Ask::DeleteEntry, sel));
        }
        let cursor = if ((self.clock * 2.0) as u32).is_multiple_of(2) { "_" } else { " " };
        match &self.multi.modal {
            Modal::Error(view, sel) => {
                let lines = classic_err_lines(view);
                let buttons = if view.retry { ["Retry", "OK"] } else { ["OK", ""] };
                out.push(self.text_requester_layer([&lines[0], &lines[1]], buttons, if view.retry { *sel } else { 0 }));
            }
            Modal::Busy(busy) => {
                let line = match busy {
                    Busy::Connecting(t) if t == "THIS PC" => "Connecting to this PC.".to_owned(),
                    Busy::Connecting(t) => req_clip(&format!("Connecting to {t}.")),
                    Busy::Joining(n) => req_clip(&format!("Joining {n}.")),
                };
                out.push(self.text_requester_layer([&line, "Please wait."], ["Cancel", ""], 0));
            }
            Modal::Password { name, wrong, .. } => {
                let head = if *wrong { "Wrong password:".to_owned() } else { req_clip(&format!("Password for {name}:")) };
                let typing = self.editing.as_ref().is_some_and(|e| e.0 == E_JOIN_PW);
                out.push(self.input_requester_layer(&head, (E_JOIN_PW, &self.multi.join_pw), typing, cursor, ["Enter: ok", "Esc: cancel"]));
            }
            _ => {}
        }
        out
    }
}

impl Game {
    /// `--multi-state classic-NAME` (a headless shot of the Classic page): `join` (an address-book server),
    /// `local` (this PC), `lan` (games found on the network, #411), `delete`, `edit`, `search`, `sessions`, `empty`, `create`, `password`, `error`, `full`,
    /// `busy`, `room` and the other `room-*` states of the Remaster page. The common sample data is `preview_multi`'s.
    pub(super) fn preview_classic(&mut self, name: &str) -> Result<(), String> {
        use motor_net::proto::Reason;
        let e = |addr: &str, desc: &str| crate::front::BookEntry { addr: addr.into(), desc: desc.into() };
        self.settings.net_book = vec![e("game.sin.home:16000", "Sin's garage"), e("192.168.1.20", "LAN party"), e("10.0.0.7:16010", "UDP_03")];
        (self.multi.target, self.multi.list) = ("game.sin.home:16000".into(), 0);
        (self.multi.classic.state, self.multi.classic.jsel) = (CState::Join, 1);
        // the refusals as the page words them
        let err = match name {
            "error" => Some(self.multi_err_of(Reason::Timeout, true)),
            "full" => {
                self.multi.pending = Some((3, "Okkun 10 laps".into(), false));
                let v = self.multi_err_of(Reason::SessionFull, false);
                self.multi.pending = None;
                Some(v)
            }
            _ => None,
        };
        if let Some(v) = err {
            self.multi.modal = Modal::Error(v, 0);
        }
        let m = &mut self.multi;
        let c = &mut m.classic;
        match name {
            "join" | "error" => {}
            "local" => c.jsel = 0,
            // #411: three games found on the network, the cursor on the second
            "lan" => {
                m.lan_hosts = Self::sample_lan_hosts();
                (c.jsel, c.lan_ids) = (2, m.lan_hosts.iter().map(|h| h.host_id).collect());
            }
            "delete" => (c.jsel, c.del) = (2, Some(1)),
            "edit" => {
                (c.state, c.esel) = (CState::Editor, 2);
                c.draft = e("race.example.net", "UDP_04");
                self.editing = Some((E_BOOK_ADDR, String::new()));
            }
            "search" => {
                c.state = CState::Search;
                (m.status, m.sessions, m.list_at) = (Status::Connecting, Vec::new(), None);
            }
            "sessions" => (c.state, m.list) = (CState::Sessions, 1),
            // #578: the WEEKLY CHALLENGE line (`weekly`: the cursor on it, `weekly-room`: its room; #638: `weekly-card-wet`
            // and `weekly-room-wet` in a wet week)
            w if w == "weekly" || w.starts_with("weekly-") => {
                c.state = CState::Sessions;
                let room = w.strip_prefix("weekly-").unwrap_or("card");
                let name = match room {
                    "room" => "this-week",
                    "room-wet" => "wet",
                    other => other,
                };
                self.preview_weekly(&format!("weekly-{name}"))?;
                self.multi.classic.on_weekly = true;
                self.multi.classic.state = CState::Sessions;
                if room.starts_with("room") {
                    self.multi.weekly.focus = Focus::Start;
                }
            }
            "empty" => (c.state, m.sessions) = (CState::Sessions, Vec::new()),
            "full" => (c.state, m.list) = (CState::Sessions, 2),
            "create" => {
                (c.state, c.csel, c.proto) = (CState::Create, 1, 1);
                self.editing = Some((E_CREATE_NAME, String::new()));
            }
            "password" => {
                (c.state, m.list) = (CState::Sessions, 1);
                (m.modal, m.join_pw) = (Modal::Password { id: 2, name: "Sin's room".into(), wrong: false }, "fast".into());
                self.editing = Some((E_JOIN_PW, String::new()));
            }
            "busy" => (c.state, m.modal) = (CState::Sessions, Modal::Busy(Busy::Joining("Friday Night".into()))),
            room if room.starts_with("room") => {
                c.state = CState::Sessions;
                if !self.preview_room(room) {
                    return Err(format!("--multi-state classic-{room}: no such room"));
                }
            }
            other => return Err(format!("--multi-state classic-{other}: not a state of the Classic Multi page")),
        }
        Ok(())
    }
}
