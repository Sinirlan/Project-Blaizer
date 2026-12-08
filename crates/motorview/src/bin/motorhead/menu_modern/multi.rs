//! REMASTER Multi page, the logic (#7 phase 5 part a): the entry page of the multiplayer lobby, `lobby.html` of
//! `reference_materials/ui-overhaul/multi-overhaul/` (phase 4). Three tabs on the pause menu's tab bar: INTERNET (a
//! server's session list), HOST ON THIS PC (the server inside the game) and DIRECT (an address). This file holds what
//! the page does: the state (`MultiUi`), the connection through a manual `NetPlayer` (`multi_connect`, the notes of
//! `net_poll`), the forms, the keys and the refusals (`ErrView`); `multi_draw.rs` draws it. Once the player is in a
//! session the page is the room (part b: `multi_room.rs` logic, `multi_room_draw.rs` drawing).

use super::multi_room::{RoomUi, E_CHAT};
use super::multi_classic::{E_BOOK_ADDR, E_BOOK_DESC, E_BOOK_PORT};
use super::multi_servers::Seen;
use super::*;
use motor_net::proto::{Reason, SessionEntry, SessionId, DEFAULT_PORT, MAX_PLAYERS};
use motor_net::lan::{LanHost, Search, DISCOVERY_PORT};
use motorview::netplay::{NetNote, NetStage};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Instant;

pub(super) const INTERNET: usize = 0;
pub(super) const HOST: usize = 1;
pub(super) const DIRECT: usize = 2;
pub(super) const TABS: usize = 3;

/// The ids of the text fields in `Game::editing` (the Personal screen has 0..=12).
pub(crate) const EDIT_FIRST: usize = 20;
pub(crate) const EDIT_LAST: usize = 29;
pub(super) const E_HOST_NAME: usize = 21;
pub(super) const E_HOST_PW: usize = 22;
pub(super) const E_HOST_PORT: usize = 23;
pub(super) const E_DIRECT_ADDR: usize = 24;
pub(super) const E_DIRECT_PW: usize = 25;
pub(super) const E_CREATE_NAME: usize = 26;
pub(super) const E_CREATE_PW: usize = 27;
pub(super) const E_JOIN_PW: usize = 28;

/// The Remaster Multi page's own text fields (`multi_field` / `multi_edit_key`): the 20..=29 block and the ADD / EDIT SERVER
/// Port row (#721). A new field id outside the block must be listed here, or `Game::edit_field` sends its typing to the
/// player name.
pub(crate) fn multi_owns(row: usize) -> bool {
    (EDIT_FIRST..=EDIT_LAST).contains(&row) || row == E_BOOK_PORT
}

/// #707: a password field (drawn as dots): its text is not copied or cut to the clipboard.
pub(crate) fn is_password(row: usize) -> bool {
    matches!(row, E_HOST_PW | E_DIRECT_PW | E_CREATE_PW | E_JOIN_PW)
}

/// Rows of a session form (name, password, players to start, track, laps, data check, extra cars) and of Host on this PC (and
/// its port).
pub(super) const FORM_ROWS: usize = 7;
pub(super) const HOST_ROWS: usize = 8;
pub(super) const DIRECT_ROWS: usize = 2;
/// The form's limits (the server's: `SESSION_NAME_CHARS`, `PASSWORD_CHARS`).
pub(super) const SESSION_NAME_MAX: usize = motor_net::proto::SESSION_NAME_CHARS;
pub(super) const PW_MAX: usize = motor_net::proto::PASSWORD_CHARS;
/// Sessions the browser shows at once (the open server's header strip takes two rows of the old eight).
pub(super) const PAGE: usize = 6;
/// #578: the pinned weekly card's row for the mouse and the selection (after the session rows)
pub(super) const CARD_ROW: usize = menu_hits::BASE + 900;

/// What a typed character may be in a field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    /// printable ASCII
    Text,
    /// an address: no spaces
    Addr,
    Digits,
}

impl FieldKind {
    pub(crate) fn allows(self, c: char) -> bool {
        match self {
            FieldKind::Text => c.is_ascii_graphic() || c == ' ',
            FieldKind::Addr => c.is_ascii_graphic(),
            FieldKind::Digits => c.is_ascii_digit(),
        }
    }
}

/// A new room opens dry (#638 design choice): the weather is set in the room, not on the form.
const ROOM_OPENS_DRY: motor_net::proto::WeatherPick = motor_net::proto::WeatherPick::Dry;

/// A session as the Create requester and Host on this PC set it up.
#[derive(Clone, Debug)]
pub(crate) struct SessionForm {
    pub name: String,
    pub pw: String,
    /// players to start, 2..=8
    pub min: u8,
    /// the `.trk` number, 1..=8
    pub track: u8,
    pub laps: u8,
    /// DATA CHECK: REFUSE (true) keeps out a game whose track and car files or physics tuning differ from the
    /// owner's; WARN (false, the default) lets it in with a warning mark in the room
    pub strict: bool,
    /// EXTRA CARS (#705): ALLOWED (true, the default) or OFF keeps the patch 3.0 cars (11-14) out of the session
    pub extra_cars: bool,
}

impl Default for SessionForm {
    fn default() -> Self {
        SessionForm { name: String::new(), pw: String::new(), min: 0, track: 0, laps: 0, strict: false, extra_cars: true }
    }
}

/// What the connection in `Game::net` is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Goal {
    /// the Internet tab's list
    #[default]
    Browse,
    /// Host on this PC: the server on a thread, then its session
    Host,
    /// Direct: join the session at an address
    Direct,
    /// a LAN game's session from the Internet tab's list (#411): connect to that game, then join
    Lan,
}

/// The Internet tab's server line.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Status {
    /// no server set, or not asked yet
    #[default]
    Idle,
    Connecting,
    /// welcomed; the server's own name
    Online(String),
}

/// What a waiting requester says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Busy {
    Connecting(String),
    Joining(String),
}

/// A refusal or an end, in the game's voice (`Reason::text` for the log).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ErrView {
    pub icon: char,
    pub title: String,
    pub text: String,
    pub note: String,
    /// RETRY before OK
    pub retry: bool,
}

#[derive(Debug, Default)]
pub(crate) enum Modal {
    #[default]
    None,
    /// the Create session requester: the cursor on its rows (`FORM_ROWS`), CREATE and CANCEL
    Create(usize),
    /// #621: the ADD SERVER (`edit` None) or EDIT SERVER requester: the cursor on its rows (Name, Address), then its
    /// buttons; the draft is `classic.draft`
    Server { sel: usize, edit: Option<usize> },
    /// #621: REMOVE SERVER asks first: the entry, REMOVE (0) or CANCEL (1)
    Forget { idx: usize, sel: usize },
    /// the owner's REMOVE A PLAYER requester (K in the room): the cursor on the other players, then REMOVE (0) or
    /// CANCEL (1)
    Remove { sel: usize, button: usize },
    /// a locked session's password (typed at once); `wrong` after the server refused one
    Password { id: SessionId, name: String, wrong: bool },
    Error(ErrView, usize),
    Busy(Busy),
}

struct Resolving {
    rx: Receiver<Result<SocketAddr, String>>,
}

#[derive(Default)]
pub(crate) struct MultiUi {
    pub tab: usize,
    /// INTERNET: the session list has the cursor (else the left column)
    pub list_focus: bool,
    /// the left column's item (server, create, refresh) and the list row
    pub isel: usize,
    pub list: usize,
    /// #621: the first saved server the card shows, and what the page learnt about each (by `norm_addr`)
    pub srv_top: usize,
    pub seen: HashMap<String, Seen>,
    /// #621 phase 2: the other saved servers are to be asked for their status (`servers_tick` starts it), the round
    /// under way and its clock, and the servers it has not heard from yet (by `norm_addr`)
    pub(super) probe_due: bool,
    pub(super) probe: Option<(motor_net::query::Probe, Instant)>,
    pub asking: HashSet<String>,
    /// #578: the pinned weekly card has the cursor (with `list_focus`: the card is the list's first stop)
    pub card_focus: bool,
    /// #578: the weekly challenge's room (`weekly.rs`)
    pub weekly: super::weekly::WeeklyUi,
    pub hsel: usize,
    pub dsel: usize,
    pub host: SessionForm,
    pub create: SessionForm,
    pub port: String,
    pub direct_addr: String,
    /// #721: the ADD / EDIT SERVER requester's Port row (the draft's address holds the host only); empty = the default port
    pub srv_port: String,
    pub direct_pw: String,
    pub join_pw: String,
    pub modal: Modal,
    pub sessions: Vec<SessionEntry>,
    /// the clock at the last list
    pub list_at: Option<f32>,
    pub status: Status,
    pub goal: Goal,
    /// the address text the connection goes to (for NO ANSWER)
    pub target: String,
    /// Direct: the session list is still to come
    direct_wait: bool,
    /// a join sent and not answered: the session, its name, whether a password went with it
    pub(super) pending: Option<(SessionId, String, bool)>,
    /// this PC's address on its network, for the Host tab
    pub lan: Option<String>,
    /// `--multi-state`: the ping a preview shows (no connection to ask)
    pub demo_ping: Option<u32>,
    resolving: Option<Resolving>,
    /// `net_lost` is about to show its own page: no automatic connect on entering
    quiet: bool,
    /// the room, once the player is in a session (`multi_room.rs`)
    pub room: RoomUi,
    /// the version a server named when it refused ours (`net_poll`, before the connection is dropped)
    pub server_version: Option<String>,
    /// #865: the code a server that reserves names gave with NAME TAKEN (`net_poll`), for the player to give its admin
    pub refusal_code: Option<String>,
    /// CLASSIC (#7 phase 8): the server a list is asked from, instead of `NetServer` ("this PC" or an address-book
    /// entry); None on the Remaster page
    pub browse_to: Option<String>,
    /// CLASSIC create session on a server: the session is created once the connection is welcomed
    pub create_on_connect: bool,
    /// the Classic page's own state (`multi_classic.rs`)
    pub classic: super::multi_classic::ClassicLobby,
    /// LAN discovery (#411): the search while the page is up (only in the window: never in a headless shot) and its
    /// clock
    lan_search: Option<(Search, Instant)>,
    /// the games the search found, by name (`--multi-state lan` fills it with samples)
    pub lan_hosts: Vec<LanHost>,
    /// a LAN session to join once its game's connection is welcomed: id, name, password
    lan_join: Option<(SessionId, String, String)>,
    /// the password requester is for a LAN session at this game (not for the connected server's)
    lan_pick: Option<SocketAddr>,
}

/// One line of the Internet tab's session list: a LAN game's session (#411) above the server's.
pub(super) struct ListRow<'a> {
    pub lan: Option<&'a LanHost>,
    pub s: &'a SessionEntry,
}

impl MultiUi {
    /// Forget a name lookup under way (its answer is dropped).
    pub(super) fn resolving_clear(&mut self) {
        self.resolving = None;
    }
}

/// The address of this PC on its network: the interface a UDP socket would leave by (nothing is sent).
fn lan_ip() -> Option<String> {
    motor_net::lan::local_ip().map(|ip| ip.to_string())
}

/// The first letter capital, a full stop at the end.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>() + ".")
}

impl ErrView {
    fn new(icon: char, title: &str, text: impl Into<String>) -> ErrView {
        ErrView { icon, title: title.to_owned(), text: text.into(), note: String::new(), retry: false }
    }

    fn note(mut self, note: impl Into<String>) -> ErrView {
        self.note = note.into();
        self
    }

    fn retry(mut self) -> ErrView {
        self.retry = true;
        self
    }
}

impl Game {
    /// Entering the page from the main dial (not from a refused connection, `multi_lost`): the forms start from the
    /// game's choices, and the Internet tab asks its server for the list.
    pub(crate) fn multi_enter(&mut self) {
        let quiet = std::mem::take(&mut self.multi.quiet);
        // back from the Car screen or from a race's results with the lobby's connection still up: the page as it was
        if self.net_lobby_alive() {
            if matches!(self.multi.modal, Modal::Busy(_)) {
                self.multi.modal = Modal::None;
            }
            return;
        }
        let s = &self.settings;
        let room = format!("{}'s room", s.player_name);
        let form = SessionForm {
            name: room.chars().take(SESSION_NAME_MAX).collect(),
            pw: String::new(),
            min: 2,
            track: self.tracks.get(s.track).map_or(1, |t| t.n as u8),
            laps: s.laps.clamp(1, u32::from(motor_net::proto::LAPS_MAX)) as u8,
            strict: false,
            extra_cars: true,
        };
        // the install's hashes are asked for when the connection opens: start them now
        motorview::netplay::fingerprint_warm(&self.root);
        let classic = std::mem::take(&mut self.multi.classic).entered(quiet);
        // #621: what the page learnt about the saved servers outlives a visit
        let seen = std::mem::take(&mut self.multi.seen);
        self.multi = MultiUi { host: form.clone(), create: form, port: s.net_port.to_string(), lan: lan_ip(), classic, seen, ..Default::default() };
        // #411: games hosted on the network show by themselves (the window only: a shot shows no stranger's game)
        if self.lan_discovery {
            match Search::new(DISCOVERY_PORT) {
                Ok(search) => self.multi.lan_search = Some((search, Instant::now())),
                Err(e) => log::warn!(target: "net", "no LAN search: {e}"),
            }
        }
        // REMASTER (#621): `NetServer` is one of the saved servers, and the others are asked how they are
        if self.settings.view.modern_menu() {
            self.servers_sync();
            self.servers_probe();
        }
        // CLASSIC: the original connects only when the player searches (0x464ad4)
        if !quiet && self.settings.view.modern_menu() && !self.settings.net_server.is_empty() {
            self.multi_connect(Goal::Browse);
        }
    }

    /// The connection is the lobby's (a manual plan) and not over.
    pub(crate) fn net_lobby_alive(&self) -> bool {
        self.net.as_ref().is_some_and(|n| n.player.plan().manual && !matches!(n.player.stage(), NetStage::Gone(_)))
    }

    /// Open a connection for `goal` (Browse: `NetServer`, or the Classic page's `browse_to`; Direct: the Direct
    /// tab's address); the one before it ends. The name lookup runs on a thread, `multi_tick` goes on when it is back.
    pub(super) fn multi_connect(&mut self, goal: Goal) {
        self.net = None;
        let m = &mut self.multi;
        (m.sessions, m.list_at, m.goal, m.direct_wait, m.pending) = (Vec::new(), None, goal, false, None);
        let text = match goal {
            Goal::Direct => m.direct_addr.trim().to_owned(),
            _ => m.browse_to.clone().unwrap_or_else(|| self.settings.net_server.clone()).trim().to_owned(),
        };
        if text.is_empty() {
            (m.status, m.resolving) = (Status::Idle, None);
            return;
        }
        m.status = Status::Connecting;
        m.target = text.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(motor_net::query::resolve(&text));
        });
        m.resolving = Some(Resolving { rx });
        if goal == Goal::Direct {
            m.direct_wait = true;
            m.modal = Modal::Busy(Busy::Connecting(m.target.clone()));
        }
    }

    /// Once a frame on every screen (`net_poll`): the address looked up, and the room reached.
    pub(crate) fn multi_tick(&mut self) {
        if let Some(r) = &self.multi.resolving {
            let got = match r.rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("no address".to_owned())),
            };
            if let Some(got) = got {
                self.multi.resolving = None;
                match got {
                    Ok(addr) => self.multi_dial(addr, None),
                    Err(_) => {
                        // the typed address and its lookup error may name the server: not logged (#637)
                        log::warn!(target: "net", "the server address did not resolve");
                        self.multi_fail(Reason::Timeout, true);
                    }
                }
            }
        }
        // in the session's room: the waiting requester gives way to it, and the chat tells who came and went
        if self.screen == Screen::Multi && self.in_room() {
            if matches!(self.multi.modal, Modal::Busy(_)) {
                self.multi.modal = Modal::None;
            }
            self.room_watch();
        }
        // #411: the LAN games, while the page is up and the player not in a room
        if self.screen == Screen::Multi && !self.in_room() {
            if let Some((search, t0)) = &mut self.multi.lan_search {
                self.multi.lan_hosts = search.poll(t0.elapsed().as_millis() as u64).to_vec();
            }
            self.servers_tick();
            let n = self.list_rows().len();
            let card = self.weekly_card_shown();
            let m = &mut self.multi;
            m.list = m.list.min(n.saturating_sub(1));
            // #578: the weekly card gone (or never there): the cursor leaves it
            if m.card_focus && !card {
                (m.card_focus, m.list_focus) = (false, false);
            }
            if n == 0 && !m.card_focus {
                m.list_focus = false;
            }
            // a LAN game's connection with nothing left to do (refused, left its room, the wait cancelled): back to the
            // Internet tab's own server, so that game never stands in as "the server"
            if m.goal == Goal::Lan && matches!(m.modal, Modal::None) && self.editing.is_none() {
                self.multi_connect(Goal::Browse);
            }
        }
        // #578: the weekly challenge's card and room
        if self.screen == Screen::Multi {
            self.weekly_tick();
        }
        if !self.settings.view.modern_menu() {
            self.classic_tick();
        }
    }

    /// The Internet tab's list: the LAN games' sessions (not the game this page is connected to), then the server's
    /// while it is the connection.
    pub(super) fn list_rows(&self) -> Vec<ListRow<'_>> {
        let m = &self.multi;
        let here = |a: &SocketAddr| a.ip().is_loopback() || m.lan.as_ref().is_some_and(|l| *l == a.ip().to_string());
        let server = self.net.as_ref().map(|n| n.player.plan().server);
        let same = |h: &LanHost| server.is_some_and(|a| a == h.addr || (a.port() == h.addr.port() && here(&a) && here(&h.addr)));
        let mut rows: Vec<ListRow> = m.lan_hosts.iter().filter(|h| !same(h)).flat_map(|h| h.sessions.iter().map(move |s| ListRow { lan: Some(h), s })).collect();
        if self.multi_online() {
            rows.extend(m.sessions.iter().map(|s| ListRow { lan: None, s }));
        }
        rows
    }

    /// Enter on a LAN game's session: connect to that game; the join goes out once it welcomes us.
    fn lan_connect(&mut self, addr: SocketAddr, id: SessionId, name: String, pw: String) {
        self.net = None;
        let m = &mut self.multi;
        (m.sessions, m.list_at, m.goal, m.direct_wait, m.pending, m.resolving) = (Vec::new(), None, Goal::Lan, false, None, None);
        m.status = Status::Connecting;
        m.target = addr.to_string();
        m.lan_join = Some((id, name, pw));
        m.modal = Modal::Busy(Busy::Connecting(m.target.clone()));
        self.multi_dial(addr, None);
    }

    fn multi_dial(&mut self, addr: SocketAddr, host: Option<motor_net::server::ServerHandle>) {
        let s = &self.settings;
        // #554: a race keeps its seat in rejoin.cfg (not for Host on this PC, `NetGame::lobby`)
        match crate::net::NetGame::lobby(addr, &self.root, &s.player_name, s.player_colour, self.horn_name(), host, hiscore::seat_path(self.persist)) {
            Ok(n) => self.net = Some(n),
            Err(e) => {
                log::warn!(target: "net", "cannot connect: {e}");
                self.multi_error(ErrView::new(ui_font::icon::ALERT, "CAN'T CONNECT", e));
            }
        }
    }

    pub(super) fn multi_error(&mut self, e: ErrView) {
        self.multi.room = RoomUi::default();
        self.multi.weekly = super::weekly::WeeklyUi::default();
        self.multi.card_focus = false;
        self.multi.create_on_connect = false;
        self.multi.modal = Modal::Error(e, 0);
        (self.multi.status, self.multi.sessions, self.multi.list_at, self.multi.pending) = (Status::Idle, Vec::new(), None, None);
        self.net = None;
        self.multi.resolving = None;
        self.ev_override = Some(ev::SELECT_ERROR);
    }

    /// A refusal, an end or a connection that never came, as a requester. `connecting` = nothing was answered yet.
    fn multi_fail(&mut self, why: Reason, connecting: bool) {
        // #621: a server that does not answer is a red row and a panel, not a requester
        if (why == Reason::Timeout && self.server_unanswered(connecting)) || self.multi_unseen() {
            return;
        }
        let e = self.multi_err_of(why, connecting);
        self.multi_error(e);
    }

    /// The Internet tab's own connection failed while another tab is up: no requester over what the player is typing
    /// (the tab's server card says NOT CONNECTED when they come back). True when it was handled so.
    fn multi_unseen(&mut self) -> bool {
        let m = &mut self.multi;
        if m.goal != Goal::Browse || m.tab == INTERNET || !matches!(m.modal, Modal::None) {
            return false;
        }
        (m.status, m.sessions, m.list_at, m.resolving) = (Status::Idle, Vec::new(), None, None);
        self.net = None;
        true
    }

    pub(super) fn multi_err_of(&self, why: Reason, connecting: bool) -> ErrView {
        use ui_font::icon as ic;
        let m = &self.multi;
        let session = m.pending.as_ref().map(|p| p.1.to_uppercase()).unwrap_or_else(|| "The session".to_owned());
        match why {
            Reason::Version => {
                let theirs = m.server_version.as_ref().map_or(String::new(), |v| format!(" · SERVER · {}", v.to_uppercase()));
                ErrView::new(ic::ALERT, "CAN'T JOIN", "The server runs a different game version. Every player needs the same build.").note(format!("YOURS · {}{theirs}", motor_version::DISPLAY.to_uppercase()))
            }
            Reason::Proto => ErrView::new(ic::ALERT, "CAN'T JOIN", "The server speaks a different protocol version. Update the game or the server.").note(format!("PROTOCOL {}", motor_net::proto::PROTO)),
            Reason::Timeout if connecting => {
                let port = m.target.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).unwrap_or(DEFAULT_PORT);
                ErrView::new(ic::WIFI_OFF, "NO ANSWER", format!("{} did not answer within 10 s. Check the address and that the server runs; its firewall must let UDP port {port} in.", m.target)).retry()
            }
            Reason::Timeout => ErrView::new(ic::WIFI_OFF, "CONNECTION LOST", "The server stopped answering. You are back on the session list.").note("10 S WITHOUT AN ANSWER"),
            Reason::ServerFull => ErrView::new(ic::SERVER, "SERVER FULL", "The server has no room for another player right now.").retry(),
            Reason::SessionFull => {
                let n = m.sessions.iter().find(|s| m.pending.as_ref().is_some_and(|p| p.0 == s.id)).map(|s| s.players);
                let count = n.map_or("is full".to_owned(), |n| format!("has {n} of {MAX_PLAYERS} players"));
                ErrView::new(ic::USERS, "SESSION FULL", format!("{session} {count}. Try again after its race, or pick another session."))
            }
            Reason::SessionClosed => ErrView::new(ic::LOG_OUT, "SESSION CLOSED", "The session was closed. You are back on the session list."),
            Reason::Kicked => ErrView::new(ic::USER_X, "REMOVED", "The session owner removed you from the session."),
            Reason::DataDiffers => ErrView::new(ic::ALERT, "GAME DATA DIFFERS", "This session only takes games with the same track and car files and the same physics tuning as its owner's. Yours differ.").note("RESET YOUR TUNE.CFG, OR REINSTALL THE GAME FILES"),
            Reason::CarMissing => ErrView::new(ic::CAR, "CAR MISSING", "A player of the session picked a car your install does not have (the cars 11 to 14 come with patch 3.0). Everybody needs every car that is picked.").note("THE OWNER CAN SEE WHICH CAR IN THE ROOM"),
            Reason::CarNotAllowed => ErrView::new(ic::CAR, "CAR NOT ALLOWED", "The owner of the session keeps the Dominator, Python Menace, Venom and SuperBee out of it.").note("PICK ONE OF THE OTHER CARS"),
            // #865: a server with ReserveNames refuses a name another player key holds at connect
            // phase 2: with the server's code, a player who lost player.key can have the admin move the name to the new key
            Reason::NameTaken if connecting => match m.refusal_code.as_deref() {
                Some(code) => ErrView::new(ic::USER_X, "NAME TAKEN", format!("Another player already has the name {} on this server. Change your name on the Personal page. Lost your player.key? Give the server admin the code below to get the name back.", self.settings.player_name.to_uppercase())).note(format!("YOUR CODE · {code}")),
                None => ErrView::new(ic::USER_X, "NAME TAKEN", format!("Another player already has the name {} on this server. Change your name on the Personal page, or ask the server admin to hand the old name back.", self.settings.player_name.to_uppercase())).note("THIS SERVER KEEPS EACH NAME FOR ITS PLAYER"),
            },
            // #578: the weekly challenge's refusals (the mockup's wording)
            Reason::NameTaken => ErrView::new(ic::USER_X, "NAME TAKEN", format!("Another player already has the name {} in the weekly challenge. Change your name on the Personal page, or ask the server admin to hand the old name back.", self.settings.player_name.to_uppercase())).note("THE WEEKLY CHALLENGE ONLY · NORMAL ROOMS STILL WORK"),
            Reason::NoAttempts => ErrView::new(ic::TIMER, "NO ATTEMPTS LEFT", "You have used every attempt for today. You get new ones at 00:00 UTC; unused ones are banked up to 30."),
            Reason::DailyOff => ErrView::new(ic::SERVER, "NO WEEKLY CHALLENGE", "This server has no weekly challenge, or the game sent no player key. The other rooms work as usual."),
            Reason::TooFast => ErrView::new(ic::ALERT, "TOO FAST", "The server turned you down for sending too many requests. Wait a moment and try again."),
            Reason::Banned => ErrView::new(ic::USER_X, "BANNED", "The server does not let you in."),
            Reason::NotFound => ErrView::new(ic::ALERT, "NO SUCH SESSION", "The session closed before you could join. The list shows what is open now."),
            Reason::TooManySessions => ErrView::new(ic::SERVER, "SERVER BUSY", "The server has no room for another session.").retry(),
            Reason::BadName => ErrView::new(ic::USER_X, "NAME NOT USABLE", "The server refused your player name. Change it in Options, Personal."),
            Reason::ServerClosed => ErrView::new(ic::SERVER, "SERVER CLOSED", "The server shut down."),
            other => ErrView::new(ic::ALERT, "CAN'T JOIN", sentence(other.text())),
        }
    }

    /// `net_poll` for a connection that ended while the page is up (`Game::net_lost`): the reason as a requester, the
    /// page back on its entry state.
    pub(crate) fn multi_lost(&mut self, lost: Lost) {
        let connecting = self.multi.status == Status::Connecting;
        if matches!(lost, Lost::Gone(Reason::Timeout)) && self.server_unanswered(connecting) {
            return;
        }
        if matches!(lost, Lost::Gone(_)) && self.multi_unseen() {
            return;
        }
        let e = match lost {
            Lost::Gone(why) => self.multi_err_of(why, connecting),
            Lost::Dropped => ErrView::new(ui_font::icon::ALERT, "DROPPED", "Loading took too long, so the race went on without you."),
        };
        self.multi_error(e);
    }

    /// `net_lost` is about to bring the page up: no automatic connect.
    pub(crate) fn multi_quiet(&mut self) {
        self.multi.quiet = true;
    }

    /// The lobby's notes (`net_poll`): the welcome, the session list, a refusal.
    pub(crate) fn multi_note(&mut self, note: NetNote) {
        match note {
            NetNote::Connected { server_name } => {
                self.server_answered(&server_name);
                self.multi.status = Status::Online(server_name);
                if self.multi.goal == Goal::Lan {
                    if let Some((id, name, pw)) = self.multi.lan_join.take() {
                        self.multi_join(id, name, pw);
                    }
                }
                // Host on this PC, or the Classic page's create session on a server
                let create = std::mem::take(&mut self.multi.create_on_connect);
                if self.multi.goal == Goal::Host || create {
                    let f = if create { self.multi.create.clone() } else { self.multi.host.clone() };
                    let car = self.cars.get(self.settings.car).map_or(1, |c| c.id as u8);
                    if let Some(n) = &mut self.net {
                        n.player.create_session(&f.name, &f.pw, f.track, f.laps, f.min, car, f.strict, f.extra_cars, ROOM_OPENS_DRY);
                    }
                    self.multi.modal = Modal::Busy(Busy::Joining(f.name));
                }
            }
            NetNote::Sessions(list) => self.multi_sessions(list),
            NetNote::Refused(why) => self.multi_refused(why),
            NetNote::Chat { from, text } => self.room_say(from, text),
            NetNote::LeftRoom(why) => self.room_left(why),
            _ => {}
        }
    }

    fn multi_sessions(&mut self, list: Vec<SessionEntry>) {
        if self.multi.goal == Goal::Direct && std::mem::take(&mut self.multi.direct_wait) {
            // a friend's Host on this PC has one session: straight into its room; an address with none or several
            // goes on as the Internet tab's list [design choice, mockup question 1]
            if let [only] = list.as_slice() {
                let pw = self.multi.direct_pw.clone();
                self.multi.sessions = list.clone();
                return self.multi_join(only.id, only.name.clone(), pw);
            }
            self.settings.net_server = self.multi.target.clone();
            self.servers_sync();
            self.save_settings();
            (self.multi.tab, self.multi.goal, self.multi.modal, self.multi.list_focus) = (INTERNET, Goal::Browse, Modal::None, false);
        }
        self.multi.list = self.multi.list.min(list.len().saturating_sub(1));
        self.multi.list_at = Some(self.clock);
        self.multi.sessions = list;
    }

    fn multi_refused(&mut self, why: Reason) {
        // #578: a request of the weekly room (START RUN, a table)
        if self.in_weekly() {
            return self.weekly_refused(why);
        }
        // a request of the room (not now, not the owner): the refusing sound, nothing to read
        if self.in_room() {
            self.ev_override = Some(ev::SELECT_ERROR);
            // a refusal that has something to read: the room says it in its chat
            let line = match why {
                Reason::CarMissing => Some("THAT CAR IS NOT IN EVERYBODY'S GAME · PICK ANOTHER"),
                Reason::CarNotAllowed => Some("EXTRA CARS ARE OFF IN THIS ROOM · PICK ANOTHER"),
                Reason::TooFast => Some("TOO FAST · WAIT A MOMENT"),
                _ => None,
            };
            if let Some(line) = line {
                self.room_say(None, line.to_owned());
            }
            // #787: the car stepped to was not taken: back to the one the room has
            if matches!(why, Reason::CarMissing | Reason::CarNotAllowed) {
                self.room_car_refused();
            }
            return;
        }
        let pending = self.multi.pending.clone();
        if why == Reason::WrongPassword {
            if let Some((id, name, sent)) = pending {
                self.multi.pending = None;
                self.multi.join_pw.clear();
                self.multi.modal = Modal::Password { id, name, wrong: sent };
                self.multi_edit(E_JOIN_PW);
                return;
            }
        }
        let was_host = self.multi.goal == Goal::Host;
        // the Direct and Host paths have no list to fall back to; the refusal names the session it was about
        let e = self.multi_err_of(why, false);
        self.multi.pending = None;
        if was_host {
            self.multi_error(e);
        } else {
            self.multi.modal = Modal::Error(e, 0);
            self.ev_override = Some(ev::SELECT_ERROR);
        }
    }

    /// Send a join (the car is the game's selected one).
    fn multi_join(&mut self, id: SessionId, name: String, pw: String) {
        let car = self.cars.get(self.settings.car).map_or(1, |c| c.id as u8);
        if let Some(n) = &mut self.net {
            n.player.join_session(id, &pw, car);
        }
        self.multi.pending = Some((id, name.clone(), !pw.is_empty()));
        self.multi.modal = Modal::Busy(Busy::Joining(name));
    }

    /// START HOSTING: the server on a thread beside the game, then the player's own session on it.
    pub(super) fn multi_host(&mut self) {
        let port = match self.multi.port.parse::<u16>() {
            Ok(p) if p > 0 => p,
            _ => return self.multi_error(ErrView::new(ui_font::icon::SERVER, "CAN'T HOST", "The port has to be a number from 1 to 65535.")),
        };
        self.net = None;
        let cfg = motor_net::server::ServerConfig { name: format!("{}'s game", self.settings.player_name), ..Default::default() };
        let handle = motor_net::server::spawn((Ipv4Addr::UNSPECIFIED, port).into(), cfg, |l| {
            if !l.verbose {
                // the local server's lines carry names and addresses: debug only, redacted like every line (#637)
                log::debug!(target: "net", "[server] {}", l.text);
            }
        });
        match handle {
            Ok(mut h) => {
                // #411: other games on the network list it by themselves; without it they type the address
                if let Err(e) = h.answer_lan(DISCOVERY_PORT) {
                    log::warn!(target: "net", "no LAN discovery (UDP {DISCOVERY_PORT}): {e}");
                }
                self.settings.net_port = port;
                self.save_settings();
                let m = &mut self.multi;
                (m.sessions, m.list_at, m.goal, m.direct_wait, m.pending, m.resolving) = (Vec::new(), None, Goal::Host, false, None, None);
                m.status = Status::Connecting;
                m.target = format!("127.0.0.1:{port}");
                m.modal = Modal::Busy(Busy::Connecting("THIS PC".into()));
                let addr = (Ipv4Addr::LOCALHOST, h.addr().port()).into();
                self.multi_dial(addr, Some(h));
            }
            Err(e) => self.multi_error(ErrView::new(ui_font::icon::SERVER, "CAN'T HOST", format!("The server could not start on UDP port {port}: {e}. Another program may be using it."))),
        }
    }

    /// Leave the page for the main dial (the connection ends with it).
    pub(super) fn multi_leave(&mut self) {
        self.net = None;
        self.multi.resolving = None;
        (self.multi.lan_search, self.multi.lan_hosts) = (None, Vec::new());
        self.back_to_dial(Screen::Main, 1);
    }

    /// Q / E: the next tab. Back on the Internet tab the list is asked again if the connection is another one.
    pub(crate) fn multi_tab_step(&mut self, next: bool) {
        // #578: in the weekly room the tabs are its own
        if matches!(self.multi.modal, Modal::None) && self.in_weekly() {
            return self.weekly_tab_step(next);
        }
        if !matches!(self.multi.modal, Modal::None) || self.in_room() {
            return;
        }
        let at = self.multi.tab;
        let to = if next { (at + 1).min(TABS - 1) } else { at.saturating_sub(1) };
        if to == at {
            return;
        }
        self.multi.tab = to;
        self.t = 0.0;
        self.ev_override = Some(ev::SELECT);
        if to == INTERNET {
            self.servers_sync();
            self.servers_probe();
        }
        if to == INTERNET && (self.multi.goal != Goal::Browse || self.net.is_none()) && !self.settings.net_server.is_empty() {
            self.multi_connect(Goal::Browse);
        }
    }

    pub(super) fn multi_online(&self) -> bool {
        matches!(self.multi.status, Status::Online(_)) && self.multi.goal == Goal::Browse
    }

    // ------------------------------------------------------------ the text fields

    /// The text field with id `row` of `Game::editing`: the text, its limit and what may be typed.
    pub(crate) fn multi_field(&mut self, row: usize) -> Option<(&mut String, usize, FieldKind)> {
        let m = &mut self.multi;
        Some(match row {
            E_HOST_NAME => (&mut m.host.name, SESSION_NAME_MAX, FieldKind::Text),
            E_HOST_PW => (&mut m.host.pw, PW_MAX, FieldKind::Text),
            E_HOST_PORT => (&mut m.port, 5, FieldKind::Digits),
            E_DIRECT_ADDR => (&mut m.direct_addr, NET_ADDR_MAX, FieldKind::Addr),
            E_DIRECT_PW => (&mut m.direct_pw, PW_MAX, FieldKind::Text),
            E_CREATE_NAME => (&mut m.create.name, SESSION_NAME_MAX, FieldKind::Text),
            E_CREATE_PW => (&mut m.create.pw, PW_MAX, FieldKind::Text),
            E_JOIN_PW => (&mut m.join_pw, PW_MAX, FieldKind::Text),
            E_CHAT => (&mut m.room.text, motor_net::proto::CHAT_CHARS, FieldKind::Text),
            E_BOOK_DESC => (&mut m.classic.draft.desc, crate::front::BOOK_DESC_MAX, FieldKind::Text),
            E_BOOK_ADDR => (&mut m.classic.draft.addr, NET_ADDR_MAX, FieldKind::Addr),
            E_BOOK_PORT => (&mut m.srv_port, 5, FieldKind::Digits),
            _ => return None,
        })
    }

    /// The pad keyboard's target for field `row`: its title, icon, text and limit.
    pub(crate) fn multi_osk(&self, row: usize) -> Option<(&'static str, char, &str, usize)> {
        use ui_font::icon as ic;
        let m = &self.multi;
        Some(match row {
            E_BOOK_DESC => ("Name", ic::SERVER, &m.classic.draft.desc, crate::front::BOOK_DESC_MAX),
            E_BOOK_ADDR => ("Address", ic::GLOBE, &m.classic.draft.addr, NET_ADDR_MAX),
            E_BOOK_PORT => ("Port", ic::SERVER, &m.srv_port, 5),
            E_HOST_NAME | E_CREATE_NAME => ("Session name", ic::USERS, if row == E_HOST_NAME { &m.host.name } else { &m.create.name }, SESSION_NAME_MAX),
            E_HOST_PW | E_DIRECT_PW | E_CREATE_PW | E_JOIN_PW => ("Password", ic::LOCK, [&m.host.pw, &m.direct_pw, &m.create.pw, &m.join_pw][[E_HOST_PW, E_DIRECT_PW, E_CREATE_PW, E_JOIN_PW].iter().position(|&r| r == row)?], PW_MAX),
            E_HOST_PORT => ("Port", ic::SERVER, &m.port, 5),
            E_DIRECT_ADDR => ("Address", ic::PLUG, &m.direct_addr, NET_ADDR_MAX),
            E_CHAT => ("Chat", ic::MESSAGE_SQUARE, &m.room.text, motor_net::proto::CHAT_CHARS),
            _ => return None,
        })
    }

    /// Start typing into field `row` (a pad gets the keyboard sheet).
    pub(super) fn multi_edit(&mut self, row: usize) {
        let old = self.multi_field(row).map(|f| f.0.clone()).unwrap_or_default();
        self.editing = Some((row, old));
        self.osk_open();
    }

    /// An editing key for a Multi field (`Game::edit_key` hands them over, `old` = the text before the typing).
    pub(crate) fn multi_edit_key(&mut self, row: usize, old: String, k: KeyCode) {
        if row == E_CHAT {
            return self.room_chat_key(k);
        }
        match k {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let Some((f, _, _)) = self.multi_field(row) {
                    *f = f.trim().to_owned();
                    if row == E_HOST_PORT && f.is_empty() {
                        *f = old.clone();
                    }
                }
                if row == E_BOOK_ADDR && matches!(self.multi.modal, Modal::Server { .. }) {
                    // #721: a pasted host:port puts its port into the Port row
                    let (host, port) = super::multi_servers::split_port(&self.multi.classic.draft.addr);
                    if !port.is_empty() {
                        (self.multi.classic.draft.addr, self.multi.srv_port) = (host, port);
                    }
                }
                self.sfx.push(Sfx::Menu(ev::SELECT));
                self.multi_kept(row);
            }
            KeyCode::Escape => {
                if let Some((f, _, _)) = self.multi_field(row) {
                    *f = old;
                }
                self.sfx.push(Sfx::Menu(ev::ESCAPE));
                if row == E_JOIN_PW {
                    self.multi.modal = Modal::None;
                }
            }
            _ => self.editing = Some((row, old)),
        }
    }

    /// A field's text was kept: the password joins.
    fn multi_kept(&mut self, row: usize) {
        if row != E_JOIN_PW {
            return;
        }
        if let Modal::Password { id, name, .. } = std::mem::take(&mut self.multi.modal) {
            let pw = self.multi.join_pw.clone();
            match self.multi.lan_pick.take() {
                Some(addr) => self.lan_connect(addr, id, name, pw),
                None => self.multi_join(id, name, pw),
            }
        }
    }

    // ------------------------------------------------------------ the keys

    /// The keys of the page (not typing: `Game::key` hands those to `edit_key`).
    pub(crate) fn multi_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        if !matches!(self.multi.modal, Modal::None) {
            return self.multi_modal_key(up, down, left, right, enter, back);
        }
        if self.in_weekly() {
            return self.weekly_key(up, down, left, right, enter, back);
        }
        if self.in_room() {
            return self.room_key(up, down, left, right, enter, back);
        }
        if back {
            return self.multi_leave();
        }
        match self.multi.tab {
            INTERNET => self.internet_key(up, down, left, right, enter),
            HOST => self.host_key(up, down, left, right, enter),
            _ => self.direct_key(up, down, enter),
        }
    }

    /// Move `sel` by one inside 0..n; the end sound when it cannot.
    pub(super) fn step(sel: &mut usize, n: usize, down: bool) -> Option<u32> {
        let to = if down { Some(*sel + 1).filter(|&i| i < n) } else { sel.checked_sub(1) };
        match to {
            Some(i) => {
                *sel = i;
                Some(if down { ev::CURSOR_DOWN } else { ev::CURSOR_UP })
            }
            None => Some(ev::CURSOR_END),
        }
    }

    fn internet_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool) {
        let mut e = None;
        let n = self.list_rows().len();
        let card = self.weekly_card_shown();
        if self.multi.list_focus && self.multi.card_focus {
            // #578: the pinned weekly card is the list's first stop; Down goes on to the sessions, Enter opens its room
            if left {
                (self.multi.list_focus, self.multi.card_focus) = (false, false);
            } else if down && n > 0 {
                (self.multi.card_focus, self.multi.list) = (false, 0);
                e = Some(ev::CURSOR_DOWN);
            } else if up || down {
                e = Some(ev::CURSOR_END);
            } else if enter {
                self.weekly_join();
            }
        } else if self.multi.list_focus {
            if left || n == 0 {
                self.multi.list_focus = false;
            } else if up && self.multi.list == 0 && card {
                self.multi.card_focus = true;
                e = Some(ev::CURSOR_UP);
            } else if up || down {
                e = Self::step(&mut self.multi.list, n, down);
            } else if enter {
                self.multi_pick();
            }
        } else if up || down {
            // #621: the saved servers, then ADD SERVER, CREATE SESSION and REFRESH
            let items = self.settings.net_book.len() + 3;
            e = Self::step(&mut self.multi.isel, items, down);
        } else if right && (n > 0 || card) {
            (self.multi.list_focus, self.multi.card_focus) = (true, card);
        } else if enter {
            e = self.server_enter();
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    /// Enter on a session of the list: full is refused, a locked one asks for its password, else it joins. A LAN
    /// game's session (#411) connects to that game first; one of another version is refused.
    pub(super) fn multi_pick(&mut self) {
        let rows = self.list_rows();
        let Some(row) = rows.get(self.multi.list) else { return };
        let (s, lan) = (row.s.clone(), row.lan.map(|h| (h.addr, h.compatible)));
        self.multi.lan_pick = None;
        if let Some((_, false)) = lan {
            let e = ErrView::new(ui_font::icon::ALERT, "OTHER VERSION", "That game runs a different version of Motorhead. Every player needs the same build.").note(format!("YOURS · {}", motor_version::DISPLAY.to_uppercase()));
            self.multi.modal = Modal::Error(e, 0);
            self.ev_override = Some(ev::SELECT_ERROR);
        } else if usize::from(s.players) >= usize::from(s.max_players) {
            let e = match lan {
                // the count is the row's: the server's list may hold a session with the same id
                Some(_) => ErrView::new(ui_font::icon::USERS, "SESSION FULL", format!("{} has {} of {MAX_PLAYERS} players. Try again after its race, or pick another session.", s.name.to_uppercase(), s.players)),
                None => {
                    self.multi.pending = Some((s.id, s.name.clone(), false));
                    self.multi_err_of(Reason::SessionFull, false)
                }
            };
            self.multi.modal = Modal::Error(e, 0);
            self.ev_override = Some(ev::SELECT_ERROR);
        } else if s.locked {
            self.multi.lan_pick = lan.map(|l| l.0);
            self.multi.join_pw.clear();
            self.multi.modal = Modal::Password { id: s.id, name: s.name, wrong: false };
            self.multi_edit(E_JOIN_PW);
        } else if let Some((addr, _)) = lan {
            self.lan_connect(addr, s.id, s.name, String::new());
        } else {
            self.multi_join(s.id, s.name, String::new());
        }
    }

    /// A choice row of a session form, one step (`wrap`: Enter goes round the end, an arrow stops there).
    fn form_step(f: &mut SessionForm, row: usize, right: bool, wrap: bool) -> bool {
        // EXTRA CARS: ALLOWED | OFF (#705)
        if row == 6 {
            if !wrap && f.extra_cars == !right {
                return false;
            }
            f.extra_cars = if wrap { !f.extra_cars } else { !right };
            return true;
        }
        // DATA CHECK: WARN | REFUSE
        if row == 5 {
            if !wrap && f.strict == right {
                return false;
            }
            f.strict = if wrap { !f.strict } else { right };
            return true;
        }
        let (v, lo, hi) = match row {
            2 => (&mut f.min, 2, MAX_PLAYERS as u8),
            3 => (&mut f.track, 1, motor_net::proto::TRACK_MAX),
            _ => (&mut f.laps, 1, motor_net::proto::LAPS_MAX),
        };
        let to = if right { if *v >= hi { if wrap { lo } else { return false } } else { *v + 1 } } else if *v <= lo { if wrap { hi } else { return false } } else { *v - 1 };
        *v = to;
        true
    }

    fn host_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool) {
        let mut e = None;
        let row = self.multi.hsel;
        if up || down {
            e = Self::step(&mut self.multi.hsel, HOST_ROWS + 1, down);
        } else if row < HOST_ROWS && (left || right || enter) {
            match row {
                0 | 1 | 7 if enter => self.multi_edit([E_HOST_NAME, E_HOST_PW, 0, 0, 0, 0, 0, E_HOST_PORT][row]),
                2..=6 if left || right || enter => e = (!Self::form_step(&mut self.multi.host, row, right || enter, enter)).then_some(ev::CURSOR_END),
                _ => {}
            }
        } else if row == HOST_ROWS && enter {
            self.multi_host();
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    fn direct_key(&mut self, up: bool, down: bool, enter: bool) {
        let mut e = None;
        let row = self.multi.dsel;
        if up || down {
            e = Self::step(&mut self.multi.dsel, DIRECT_ROWS + 1, down);
        } else if enter {
            match row {
                0 => self.multi_edit(E_DIRECT_ADDR),
                1 => self.multi_edit(E_DIRECT_PW),
                _ if self.multi.direct_addr.trim().is_empty() => e = Some(ev::SELECT_ERROR),
                _ => self.multi_connect(Goal::Direct),
            }
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    fn multi_modal_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        if matches!(self.multi.modal, Modal::Remove { .. }) {
            return self.room_remove_key(up, down, left, right, enter, back);
        }
        // #621: the saved servers' requesters
        if matches!(self.multi.modal, Modal::Server { .. } | Modal::Forget { .. }) {
            if let Some(e) = self.server_modal_key(up, down, left, right, enter, back) {
                self.ev_override = Some(e);
            }
            return;
        }
        let mut e = None;
        match &mut self.multi.modal {
            Modal::Create(sel) => {
                let at = *sel;
                if up || down {
                    e = Self::step(sel, FORM_ROWS + 2, down);
                } else if back {
                    self.multi.modal = Modal::None;
                } else if at < FORM_ROWS && (left || right) {
                    if at >= 2 && !Self::form_step(&mut self.multi.create, at, right, false) {
                        e = Some(ev::CURSOR_END);
                    }
                } else if at >= FORM_ROWS && (left || right) {
                    *sel = if left { FORM_ROWS } else { FORM_ROWS + 1 };
                } else if enter {
                    match at {
                        0 => self.multi_edit(E_CREATE_NAME),
                        1 => self.multi_edit(E_CREATE_PW),
                        2..=6 => {
                            Self::form_step(&mut self.multi.create, at, true, true);
                        }
                        FORM_ROWS => self.multi_create(),
                        _ => self.multi.modal = Modal::None,
                    }
                }
            }
            Modal::Error(view, sel) => {
                let buttons = if view.retry { 2 } else { 1 };
                if left || right {
                    *sel = if right { (*sel + 1).min(buttons - 1) } else { sel.saturating_sub(1) };
                } else if enter || back {
                    let retry = enter && view.retry && *sel == 0;
                    self.multi.modal = Modal::None;
                    if retry {
                        self.multi_retry();
                    }
                }
            }
            // a waiting requester: Enter or Esc leaves (the connection ends)
            Modal::Remove { .. } | Modal::Server { .. } | Modal::Forget { .. } => {}
            Modal::Busy(_) => {
                if enter || back {
                    self.net = None;
                    self.multi.resolving = None;
                    self.multi.modal = Modal::None;
                    self.multi.pending = None;
                    self.multi.status = Status::Idle;
                    if !self.settings.net_server.is_empty() {
                        self.multi_connect(Goal::Browse);
                    }
                }
            }
            // typed at once: `multi_edit_key` handles it all
            Modal::Password { .. } | Modal::None => {}
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    /// CREATE: the session on the connected server.
    fn multi_create(&mut self) {
        let f = self.multi.create.clone();
        let car = self.cars.get(self.settings.car).map_or(1, |c| c.id as u8);
        if let Some(n) = &mut self.net {
            n.player.create_session(&f.name, &f.pw, f.track, f.laps, f.min, car, f.strict, f.extra_cars, ROOM_OPENS_DRY);
        }
        self.multi.modal = Modal::Busy(Busy::Joining(f.name));
    }

    /// RETRY of a refusal: the connection again.
    pub(super) fn multi_retry(&mut self) {
        match self.multi.goal {
            Goal::Host => self.multi_host(),
            // a LAN game that did not answer: that game again
            Goal::Lan => match (self.multi.target.parse::<SocketAddr>(), self.multi.lan_join.take()) {
                (Ok(addr), Some((id, name, pw))) => self.lan_connect(addr, id, name, pw),
                _ => self.multi_connect(Goal::Browse),
            },
            goal => self.multi_connect(goal),
        }
    }
}

impl Game {
    /// `--multi-state NAME` (a headless shot): the page as one of the mockup's states, with its sample data (the server
    /// SIN'S GARAGE and six sessions). `internet`, `list` (the cursor on the list), `connecting`, `none`, `empty`,
    /// `host`, `direct`, `create`, `password`, `wrong-password`, `no-answer`, `version`, `protocol`, `full`,
    /// `server-full`, `lost`, `differs`, `car-missing`, `create-strict`, `create-extras-off`, `lan` / `lan-only` (LAN games, #411); and the room: `room`, `room-ready`, `room-owner`,
    /// `room-countdown`, `room-chat`, `room-race-on`, `room-wait` (one player in it), `room-warn` (games that
    /// differ), `room-away` (a player not heard from), `room-reconnecting` (the own connection), `room-kick` (the
    /// owner's remove-a-player requester).
    /// `--multi-state lan`, `lan-only`, `classic-lan` (#411): games found on the network, the last of another version.
    pub(super) fn sample_lan_hosts() -> Vec<LanHost> {
        use motor_net::proto::Phase;
        let host = |ip: u8, id: u64, name: &str, compatible: bool, s: SessionEntry| LanHost { addr: SocketAddr::from((Ipv4Addr::new(192, 168, 1, ip), DEFAULT_PORT)), host_id: id, name: name.into(), compatible, sessions: vec![s], more: 0, seen_ms: 0 };
        let e = |track: u8, name: &str, laps: u8, players: u8, locked: bool| SessionEntry { id: 1, name: name.into(), track, laps, players, max_players: 8, locked, phase: Phase::Lobby };
        vec![
            host(31, 2, "Bob's game", true, e(1, "Bob's cup", 5, 3, true)),
            host(23, 1, "Kim's game", true, e(2, "Kim's room", 3, 1, false)),
            host(44, 3, "Old laptop's game", false, e(4, "Atlantika run", 5, 1, false)),
        ]
    }

    pub fn preview_multi(&mut self, state: &str) -> Result<(), String> {
        use motor_net::proto::Phase;
        let e = |track: u8, name: &str, laps: u8, players: u8, locked: bool, phase: Phase, id: u16| SessionEntry { id, name: name.to_owned(), track, laps, players, max_players: 8, locked, phase };
        let sessions = vec![
            e(8, "Friday Night", 5, 6, false, Phase::Lobby, 1),
            e(2, "Sin's room", 3, 1, true, Phase::Lobby, 2),
            e(5, "Okkun 10 laps", 10, 8, false, Phase::Racing, 3),
            e(3, "NeoCity nights", 3, 3, false, Phase::Racing, 4),
            e(4, "No cheats no mercy", 5, 5, true, Phase::Lobby, 5),
            e(1, "Practice", 3, 2, false, Phase::Lobby, 6),
        ];
        // `loading[:K]` (#552): the loading screen of a network race with K of 8 players loaded (the loading screen
        // itself is `--shot loading --load-progress P`)
        // `rejoin` (#554): the main menu's "Rejoin the race?" requester; `loading-rejoin`: the loading screen of a game that is
        // back in the running race
        if state == "rejoin" {
            self.rejoin_ask = Some(0);
            return Ok(());
        }
        if state == "loading-rejoin" {
            (self.load_demo, self.load_rejoin, self.game_type, self.net) = (Some(8), true, GameType::Multi, None);
            self.load_facts = Some(self.load_facts());
            return Ok(());
        }
        // #788 the shader line, quick and slow, over a network race's players
        if state == "loading-shaders" || state == "loading-compiling" {
            (self.load_demo, self.game_type, self.net) = (Some(3), GameType::Multi, None);
            self.shader_demo = Some(ShaderWait { cold: state == "loading-compiling", secs: 12 });
            self.load_facts = Some(self.load_facts());
            return Ok(());
        }
        // #788 a network race's players card with one player building its shaders (and this game's own load done)
        if state == "loading-peer-compiling" {
            (self.load_demo, self.load_demo_compiling, self.game_type, self.net) = (Some(6), true, GameType::Multi, None);
            self.load_facts = Some(self.load_facts());
            return Ok(());
        }
        if let Some(k) = state.strip_prefix("loading") {
            let k = k.strip_prefix(':').map_or(Ok(6), str::parse::<usize>).map_err(|_| format!("--multi-state {state}: loading:K needs a number"))?;
            (self.load_demo, self.game_type, self.net) = (Some(k.min(8)), GameType::Multi, None);
            self.load_facts = Some(self.load_facts());
            return Ok(());
        }
        self.settings.net_server = "game.sin.home:16000".into();
        // #621: the mockup's five saved servers (the Classic states bring their own address book)
        if !state.starts_with("classic-") {
            self.settings.net_book = Self::sample_servers();
        }
        self.multi_enter();
        self.multi.seen = Self::sample_seen();
        self.net = None;
        self.multi.resolving = None;
        // the sample servers are never asked (#621)
        (self.multi.probe_due, self.multi.probe) = (false, None);
        self.multi.asking.clear();
        if state.starts_with("room") {
            if !self.preview_room(state) {
                return Err(format!("--multi-state {state}: not a state of the Multi page"));
            }
            let m = &mut self.multi;
            (m.status, m.goal, m.demo_ping, m.lan) = (Status::Online("Sin's garage".into()), Goal::Browse, Some(38), Some("192.168.1.20".into()));
            return Ok(());
        }
        let m = &mut self.multi;
        (m.status, m.goal, m.demo_ping, m.lan) = (Status::Online("Sin's garage".into()), Goal::Browse, Some(38), Some("192.168.1.20".into()));
        (m.sessions, m.list_at) = (sessions, Some(self.clock - 2.0));
        m.direct_addr = "192.168.1.20:16000".into();
        for f in [&mut m.host, &mut m.create] {
            (f.name, f.track, f.laps) = ("Sin's room".into(), 2, 3);
        }
        m.target = "game.sin.home:16000".into();
        m.pending = Some((3, "Okkun 10 laps".into(), false));
        // the refusals as the page words them
        let refusal = |g: &Game, why: Reason, connecting: bool| Modal::Error(g.multi_err_of(why, connecting), 0);
        let modal = match state {
            "no-answer" => Some(refusal(self, Reason::Timeout, true)),
            "version" => {
                self.multi.server_version = Some("0.9.1-alpha 9c2e4f1".into());
                Some(refusal(self, Reason::Version, false))
            }
            "differs" => Some(refusal(self, Reason::DataDiffers, false)),
            "car-missing" => Some(refusal(self, Reason::CarMissing, false)),
            "protocol" => Some(refusal(self, Reason::Proto, false)),
            "full" => Some(refusal(self, Reason::SessionFull, false)),
            "server-full" => Some(refusal(self, Reason::ServerFull, false)),
            "name-taken" => Some(refusal(self, Reason::NameTaken, true)),
            "name-taken-code" => {
                self.multi.refusal_code = Some("3F9A-C21B".into());
                Some(refusal(self, Reason::NameTaken, true))
            }
            "lost" => Some(refusal(self, Reason::Timeout, false)),
            _ => None,
        };
        let m = &mut self.multi;
        m.pending = None;
        if let Some(modal) = modal {
            m.modal = modal;
        }
        // CLASSIC (#7 phase 8)
        if let Some(name) = state.strip_prefix("classic-") {
            return self.preview_classic(name);
        }
        let m = &mut self.multi;
        match state {
            "internet" | "version" | "protocol" | "full" | "server-full" | "name-taken" | "name-taken-code" | "lost" | "differs" | "car-missing" => {}
            "list" => {
                m.list_focus = true;
                m.list = 0;
            }
            "connecting" => (m.status, m.sessions, m.list_at) = (Status::Connecting, Vec::new(), None),
            "none" => {
                (m.status, m.sessions, m.list_at) = (Status::Idle, Vec::new(), None);
                self.settings.net_server.clear();
                self.settings.net_book.clear();
            }
            // #621: the saved servers (the mockup's states): the cursor on a server, switching, another server open, one
            // without sessions, one that does not answer, the add / edit / remove requesters
            "servers" => m.isel = 1,
            "switching" => {
                (m.isel, m.status, m.sessions, m.list_at, m.target) = (1, Status::Connecting, Vec::new(), None, "night.example.net:16000".into());
                self.settings.net_server = "night.example.net:16000".into();
            }
            "other-server" => {
                let night = vec![e(7, "Season 4 · round 6", 5, 7, false, Phase::Lobby, 1), e(6, "Warm-up laps", 3, 4, false, Phase::Racing, 2), e(1, "Invite only", 3, 2, true, Phase::Lobby, 3)];
                (m.isel, m.list_focus, m.demo_ping, m.status, m.sessions, m.target) = (1, true, Some(74), Status::Online("Night League EU".into()), night, "night.example.net:16000".into());
                self.settings.net_server = "night.example.net:16000".into();
            }
            "empty-server" => {
                (m.isel, m.demo_ping, m.status, m.sessions, m.target) = (3, Some(112), Status::Online("Dusty Tracks".into()), Vec::new(), "198.51.100.9:16000".into());
                self.settings.net_server = "198.51.100.9:16000".into();
            }
            "server-offline" => {
                (m.isel, m.status, m.sessions, m.list_at, m.target) = (4, Status::Idle, Vec::new(), None, "192.168.1.50:16000".into());
                self.settings.net_server = "192.168.1.50:16000".into();
            }
            "add-server" => {
                m.isel = 5;
                m.classic.draft = crate::front::BookEntry { addr: "play.example.org".into(), desc: "Friday league".into() };
                m.srv_port.clear();
                m.modal = Modal::Server { sel: 2, edit: None };
            }
            "edit-server" => {
                m.isel = 1;
                (m.classic.draft.addr, m.srv_port) = super::multi_servers::split_port(&self.settings.net_book[1].addr);
                m.classic.draft.desc = self.settings.net_book[1].desc.clone();
                m.modal = Modal::Server { sel: 1, edit: Some(1) };
            }
            "remove-server" => (m.isel, m.modal) = (1, Modal::Forget { idx: 1, sel: 1 }),
            "empty" => (m.sessions, m.list_at) = (Vec::new(), Some(self.clock)),
            "host" => (m.tab, m.hsel) = (HOST, HOST_ROWS),
            "direct" => (m.tab, m.dsel) = (DIRECT, 0),
            "create" => m.modal = Modal::Create(0),
            "create-extras-off" => {
                m.create.extra_cars = false;
                m.modal = Modal::Create(FORM_ROWS - 1);
            }
            "create-strict" => {
                m.create.strict = true;
                m.modal = Modal::Create(FORM_ROWS - 1);
            }
            "password" => (m.list_focus, m.list, m.modal) = (true, 1, Modal::Password { id: 2, name: "Sin's room".into(), wrong: false }),
            "wrong-password" => (m.list_focus, m.list, m.modal, m.join_pw) = (true, 1, Modal::Password { id: 2, name: "Sin's room".into(), wrong: true }, "fast".into()),
            "no-answer" => (m.status, m.sessions) = (Status::Idle, Vec::new()),
            // #411: three games on the network above the server's list; without a server set
            "lan" => (m.lan_hosts, m.list_focus, m.list) = (Self::sample_lan_hosts(), true, 0),
            "lan-only" => {
                (m.status, m.sessions, m.list_at, m.lan_hosts, m.list_focus, m.list) = (Status::Idle, Vec::new(), None, Self::sample_lan_hosts(), true, 1);
                self.settings.net_server.clear();
                self.settings.net_book.clear();
            }
            // #578: the weekly challenge's card, room and refusals
            w if w.starts_with("weekly-") => return self.preview_weekly(w),
            other => return Err(format!("--multi-state {other}: not a state of the Multi page")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod routing_tests {
    use super::super::multi_classic::{classic_owns, E_BOOK_ADDR, E_BOOK_DESC, E_BOOK_PORT};
    use super::*;

    /// Every field `multi_field` knows must be routed to it (the Port row of #721 was not: its typing went to the player name).
    #[test]
    fn every_multi_field_is_routed() {
        let ids = [E_HOST_NAME, E_HOST_PW, E_HOST_PORT, E_DIRECT_ADDR, E_DIRECT_PW, E_CREATE_NAME, E_CREATE_PW, E_JOIN_PW, E_BOOK_DESC, E_BOOK_ADDR, E_BOOK_PORT];
        for id in ids {
            assert!(multi_owns(id) || classic_owns(id), "field {id} is not routed to the Multi page");
        }
    }
}
