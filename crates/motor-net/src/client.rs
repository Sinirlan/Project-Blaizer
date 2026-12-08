//! The game's side of a connection (#7, our design). Poll-based: `poll(now_ms)` once per frame, on every screen,
//! reads what came, keeps the connection alive and returns what happened; nothing here blocks.
//!
//! Connecting: `Connect` (again every `CONNECT_RETRY_MS`) -> `Challenge` -> `Hello` -> `Welcome`, which is
//! `Event::Connected`. Whatever ends the connection, at any point, is one `Event::Disconnected` with the reason.
//! Messages `send` before the welcome wait for it.
//!
//! A connection that goes quiet is not given up at once (#7 phase 6): after `STALL_MS` it is `Event::Stalled` and
//! the client asks for a way back, `Connect` again from the same socket. The server's `Challenge` is for the
//! address the game has now; the client offers it in a `Rebind` (`transport`, a changed address) and goes on
//! under whichever offered cookie the server next uses. With a seat in a session it waits `SEAT_MS` for that,
//! as long as the server holds the seat; otherwise `TIMEOUT_MS`.
//!
//! The client also keeps the estimate of the server's clock (`server_now_ms`: the race clock is
//! `server_now_ms - StartAt.go_ms`) and a copy of the room it is in.
//!
//! A recorded race (#412): `fetch_tape(id)` after a `TapeReady`; the server pushes the parts, which come in order
//! (reliable channel) and are put together here: `Event::TapeProgress`, then `Event::Tape` or `Event::TapeFailed`.

use std::fs;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::Path;

use crate::clock::ClockSync;
use crate::proto::*;
use crate::transport::{self, Conditioner, Datagram, Endpoint, Link, LinkOptions, LinkStats, UdpLink, BYE_REPEAT, RECV_BUF, SEAT_MS, STALL_MS, TIMEOUT_MS};
use crate::wire::Rng;

const CONNECT_RETRY_MS: u64 = 500;
const REBIND_RETRY_MS: u64 = 250;
/// A Rebind is repeated this long; then the client asks for a new cookie (its address may have changed again).
const REBIND_TRY_MS: u64 = 3000;
/// An offered cookie may still become the connection's this long after (the server takes it for 10 to 20 s).
const OFFER_KEEP_MS: u64 = 25_000;
/// A recording larger than this is not taken (the server's `RecordMaxMb` goes to 256).
pub const TAPE_MAX: usize = 256 << 20;

/// A recording coming in.
struct Fetch {
    id: u32,
    data: Vec<u8>,
}

/// A cookie offered to the server in a Rebind.
struct Offer {
    cookie: u64,
    made_ms: u64,
    /// the server last handed it out (the Rebind is sent for `REBIND_TRY_MS` from then)
    tried_ms: u64,
}

/// Who the player is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub colour: [u8; 3],
    /// the game version, which has to be the server's: `motor_version::DISPLAY`
    pub version: String,
    /// what the game races with (all zero = not reported)
    pub fp: Fingerprint,
    /// the horn's `Name` (Sounds/CarHorns), sent so the others hear this player's own horn (#560)
    pub horn: String,
    /// the player key (#578, `player_key`); `NO_KEY` = none
    pub key: PlayerKey,
}

impl Identity {
    pub fn new(name: &str, colour: [u8; 3]) -> Identity {
        Identity { name: name.to_owned(), colour, version: motor_version::DISPLAY.to_owned(), fp: Fingerprint::default(), horn: String::new(), key: NO_KEY }
    }
}

/// The player key in the file at `path` (#578, `player.key` beside the game's settings.cfg): read when it is there,
/// made when it is not (16 bytes from the operating system, readable by the player only on Unix). A file of another
/// size, or all zeros, is an error and is left as it is: it may be a key the player wants back, and a new key is a new
/// identity (deleting the file is how the player asks for one).
pub fn player_key(path: &Path) -> Result<PlayerKey, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    match fs::read(path) {
        Ok(b) => match <PlayerKey>::try_from(b.as_slice()) {
            Ok(key) if key != NO_KEY => Ok(key),
            _ => Err(at(&format!("not a player key ({} bytes; delete the file to start again with a new identity)", b.len()))),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut key = NO_KEY;
            while key == NO_KEY {
                key = crate::users::random_bytes()?;
            }
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                fs::create_dir_all(dir).map_err(|e| at(&e))?;
            }
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let made = opts.open(path).and_then(|mut f| f.write_all(&key).and_then(|()| f.sync_all()));
            match made {
                Ok(()) => Ok(key),
                // another copy of the game made it first: that one is the key
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => player_key(path),
                Err(e) => {
                    let _ = fs::remove_file(path);
                    Err(at(&e))
                }
            }
        }
        Err(e) => Err(at(&e)),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected { player: PlayerId, server_name: String },
    /// the connection is over (also: it never came about)
    Disconnected(Reason),
    /// nothing heard for `STALL_MS` (true), heard again (false): the connection is still there
    Stalled(bool),
    /// everything else the server says, except `Pong` (kept for the clock) and `TapePart` / `TapeGone` of the
    /// recording being fetched (the events below)
    Msg(ServerMsg),
    /// bytes of recording `id` that have come, of `total`
    TapeProgress { id: u32, got: usize, total: usize },
    /// recording `id`, whole (`tape::Tape::decode` reads it)
    Tape { id: u32, data: Vec<u8> },
    /// recording `id` will not come: the server has no such one for this player, or what came does not fit
    TapeFailed(u32),
}

enum Stage {
    /// asking for a cookie since `since_ms`
    Connecting { since_ms: u64, next_try_ms: u64 },
    /// `Hello` is on its way
    Greeting,
    Ready,
    Closed,
}

pub struct Client {
    link: Box<dyn Link>,
    server: SocketAddr,
    id: Identity,
    stage: Stage,
    salt: u64,
    ep: Option<Endpoint>,
    clock: ClockSync,
    player: Option<PlayerId>,
    room: Option<Room>,
    /// sent before the connection was up
    waiting: Vec<ClientMsg>,
    closed: Option<Reason>,
    /// the `Disconnected` event has been given out
    told: bool,
    started: bool,
    stalled: bool,
    probe_at_ms: u64,
    rebind_at_ms: u64,
    offers: Vec<Offer>,
    /// what the server's goodbye said besides the reason: its version, when ours was refused; #865: a refused name's code
    note: String,
    /// the server records races (`Welcome`)
    records: bool,
    fetch: Option<Fetch>,
    /// the seat token of the session's place (`ServerMsg::Seat`, #554)
    seat: Option<u64>,
}

impl Client {
    /// A client on a UDP socket of its own. `opt` makes the link worse, for testing (`LinkOptions::default()` = as it is).
    pub fn connect(server: SocketAddr, id: Identity, opt: LinkOptions) -> io::Result<Client> {
        let udp = Box::new(UdpLink::for_server(server)?);
        let link: Box<dyn Link> = if opt.is_clean() { udp } else { Box::new(Conditioner::new(udp, opt)) };
        Ok(Client::with_link(link, server, id))
    }

    /// A client on any link (the tests' in-memory network).
    pub fn with_link(link: Box<dyn Link>, server: SocketAddr, id: Identity) -> Client {
        Client {
            link,
            server,
            id,
            stage: Stage::Connecting { since_ms: 0, next_try_ms: 0 },
            salt: Rng::from_os().next_u64(),
            ep: None,
            clock: ClockSync::new(),
            player: None,
            room: None,
            waiting: Vec::new(),
            closed: None,
            told: false,
            started: false,
            stalled: false,
            probe_at_ms: 0,
            rebind_at_ms: 0,
            offers: Vec::new(),
            note: String::new(),
            records: false,
            fetch: None,
            seat: None,
        }
    }

    /// The seat token of the player's place in its session (#554): what a restarted game shows in `Rejoin`.
    pub fn seat(&self) -> Option<u64> {
        self.seat
    }

    /// Nothing heard from the server for a while; the connection is still held and looks for a way back.
    pub fn stalled(&self) -> bool {
        self.stalled
    }

    /// The server's game version, if it refused ours (`Reason::Version`).
    pub fn server_version(&self) -> Option<&str> {
        (self.closed == Some(Reason::Version) && !self.note.is_empty()).then_some(self.note.as_str())
    }

    /// #865: the code a server that reserves names gave with a `NameTaken` refusal at connect (`3F9A-C21B`): what the
    /// player gives the server's admin to get a name back after losing `player.key`.
    pub fn refusal_code(&self) -> Option<&str> {
        (self.closed == Some(Reason::NameTaken) && !self.note.is_empty()).then_some(self.note.as_str())
    }

    /// A cookie of this connection: the one in use, or one offered in a Rebind.
    fn knows(&self, cookie: u64) -> bool {
        self.ep.as_ref().is_some_and(|e| e.cookie == cookie) || self.offers.iter().any(|o| o.cookie == cookie)
    }

    /// Welcomed by the server and not closed.
    pub fn is_connected(&self) -> bool {
        matches!(self.stage, Stage::Ready)
    }

    /// Why the connection is over, if it is.
    pub fn closed(&self) -> Option<Reason> {
        self.closed
    }

    pub fn player(&self) -> Option<PlayerId> {
        self.player
    }

    /// The room the player is in, as the server last sent it.
    pub fn room(&self) -> Option<&Room> {
        self.room.as_ref()
    }

    /// The server's clock at local time `now_ms`, once a few pings are back.
    pub fn server_now_ms(&self, now_ms: u64) -> Option<f64> {
        if self.clock.synced() {
            self.clock.server_now(now_ms)
        } else {
            None
        }
    }

    /// The server records races (its `Record` setting, protocol 6).
    pub fn server_records(&self) -> bool {
        self.records
    }

    /// Ask for recording `id` (a `TapeReady`); one at a time, a new one replaces the one coming in.
    pub fn fetch_tape(&mut self, id: u32) {
        self.fetch = Some(Fetch { id, data: Vec::new() });
        self.send(ClientMsg::GetTape(id));
    }

    /// The recording being fetched: its id and the bytes that have come.
    pub fn fetching(&self) -> Option<(u32, usize)> {
        self.fetch.as_ref().map(|f| (f.id, f.data.len()))
    }

    pub fn ping_ms(&self) -> Option<u32> {
        self.clock.ping_ms()
    }

    pub fn stats(&self) -> LinkStats {
        self.ep.as_ref().map(|e| e.stats).unwrap_or_default()
    }

    /// Send a message. Reliable ones are kept until the server has them; before the welcome they wait.
    pub fn send(&mut self, msg: ClientMsg) {
        match (&self.stage, &mut self.ep) {
            (Stage::Ready, Some(ep)) => {
                if !msg.reliable() {
                    ep.send_unreliable(msg.encode());
                } else if !ep.send_reliable(msg.encode()) {
                    // the server has not acknowledged anything for a thousand messages
                    self.end(Reason::Timeout);
                }
            }
            (Stage::Closed, _) => {}
            _ if msg.reliable() => self.waiting.push(msg),
            _ => {}
        }
    }

    /// Send the own car's state (unreliable).
    pub fn send_state(&mut self, body: &StateBody) {
        self.send(ClientMsg::State(body.to_bytes()));
    }

    /// Leave: the server is told, the connection is over.
    pub fn close(&mut self, now_ms: u64) {
        if let (Some(ep), None) = (&self.ep, self.closed) {
            let d = transport::bye(ep.salt, ep.cookie, Reason::Left as u8, "");
            for _ in 0..BYE_REPEAT {
                self.link.send(now_ms, self.server, &d);
            }
        }
        self.end(Reason::Left);
    }

    fn end(&mut self, why: Reason) {
        if self.closed.is_none() {
            self.closed = Some(why);
            self.stage = Stage::Closed;
            self.room = None;
            self.stalled = false;
        }
    }

    /// Once per frame: read, keep alive, send. Returns what happened since the last call.
    pub fn poll(&mut self, now_ms: u64) -> Vec<Event> {
        let mut events = Vec::new();
        if let (Stage::Connecting { since_ms, next_try_ms }, false) = (&mut self.stage, self.started) {
            (*since_ms, *next_try_ms, self.started) = (now_ms, now_ms, true);
        }
        let mut buf = [0u8; RECV_BUF];
        while let Some(got) = self.link.recv(now_ms, &mut buf, 0) {
            if got.from == self.server && self.closed.is_none() {
                self.on_datagram(now_ms, now_ms as f64 - got.age_ms, &buf[..got.len], &mut events);
            }
        }
        match &mut self.stage {
            Stage::Connecting { since_ms, next_try_ms } => {
                if now_ms.saturating_sub(*since_ms) > TIMEOUT_MS {
                    self.end(Reason::Timeout);
                } else if now_ms >= *next_try_ms {
                    *next_try_ms = now_ms + CONNECT_RETRY_MS;
                    self.link.send(now_ms, self.server, &transport::connect(PROTO, self.salt));
                }
            }
            Stage::Greeting | Stage::Ready => {
                if let Some(ep) = &mut self.ep {
                    let silent = now_ms.saturating_sub(ep.last_heard_ms);
                    // with a seat in a session there is something to wait for: the server holds it as long
                    if silent > if self.room.is_some() { SEAT_MS } else { TIMEOUT_MS } {
                        self.end(Reason::Timeout);
                    } else {
                        let stalled = silent > STALL_MS;
                        if stalled != self.stalled {
                            self.stalled = stalled;
                            events.push(Event::Stalled(stalled));
                        }
                        self.offers.retain(|o| now_ms.saturating_sub(o.made_ms) < OFFER_KEEP_MS);
                        if stalled {
                            // a way back: a cookie for wherever we are now, then that cookie to the server
                            match self.offers.iter().rev().find(|o| now_ms.saturating_sub(o.tried_ms) < REBIND_TRY_MS) {
                                Some(o) if now_ms >= self.rebind_at_ms => {
                                    self.rebind_at_ms = now_ms + REBIND_RETRY_MS;
                                    self.link.send(now_ms, self.server, &transport::rebind(self.salt, ep.cookie, o.cookie));
                                }
                                None if now_ms >= self.probe_at_ms => {
                                    self.probe_at_ms = now_ms + CONNECT_RETRY_MS;
                                    self.link.send(now_ms, self.server, &transport::connect(PROTO, self.salt));
                                }
                                _ => {}
                            }
                        }
                        if let Some(t) = self.clock.ping_due(now_ms) {
                            let rtt = self.clock.ping_ms().unwrap_or(0).min(u32::from(u16::MAX)) as u16;
                            ep.send_unreliable(ClientMsg::Ping { t, rtt }.encode());
                        }
                        let (link, server) = (&mut self.link, self.server);
                        ep.flush(now_ms, &mut |d| link.send(now_ms, server, d));
                    }
                }
            }
            Stage::Closed => {}
        }
        if let (Some(why), false) = (self.closed, self.told) {
            self.told = true;
            events.push(Event::Disconnected(why));
        }
        events
    }

    fn on_datagram(&mut self, now_ms: u64, arrived_ms: f64, data: &[u8], events: &mut Vec<Event>) {
        let Ok(d) = transport::parse(data) else { return };
        match (d, &self.stage) {
            (Datagram::Challenge { salt, cookie }, Stage::Connecting { .. }) if salt == self.salt => {
                let mut ep = Endpoint::new(salt, cookie, now_ms);
                let hello = ClientMsg::Hello { version: self.id.version.clone(), name: self.id.name.clone(), colour: self.id.colour, fp: self.id.fp, horn: self.id.horn.clone(), key: self.id.key };
                // a fresh queue takes these
                let _ = ep.send_reliable(hello.encode());
                self.ep = Some(ep);
                self.stage = Stage::Greeting;
            }
            // the answer to a stalled connection's question: a cookie to offer, unless it is the one we have
            (Datagram::Challenge { salt, cookie }, Stage::Greeting | Stage::Ready) if salt == self.salt && self.stalled => {
                if let Some(o) = self.offers.iter_mut().find(|o| o.cookie == cookie) {
                    o.tried_ms = now_ms;
                } else if self.ep.as_ref().is_some_and(|e| e.cookie != cookie) {
                    self.offers.push(Offer { cookie, made_ms: now_ms, tried_ms: now_ms });
                    self.rebind_at_ms = now_ms;
                }
            }
            (Datagram::Reject { reason }, Stage::Connecting { .. }) => self.end(Reason::from_u8(reason).unwrap_or(Reason::Protocol)),
            (Datagram::Bye { salt, cookie, reason, note }, Stage::Greeting | Stage::Ready) => {
                if salt == self.salt && self.knows(cookie) {
                    self.note = note;
                    self.end(Reason::from_u8(reason).unwrap_or(Reason::Protocol));
                }
            }
            (Datagram::Data { salt, cookie, body }, Stage::Greeting | Stage::Ready) => {
                if salt != self.salt || !self.knows(cookie) {
                    return;
                }
                let Some(ep) = self.ep.as_mut() else { return };
                // the server says which cookie counts: one we offered is the connection's from here on
                ep.cookie = cookie;
                let mut msgs = Vec::new();
                if ep.receive(now_ms, body, &mut msgs).is_err() {
                    return;
                }
                for m in msgs {
                    if self.closed.is_some() {
                        break;
                    }
                    match ServerMsg::decode(&m) {
                        Ok(msg) => self.on_msg(arrived_ms, msg, events),
                        Err(_) => self.end(Reason::Protocol),
                    }
                }
            }
            _ => {}
        }
    }

    fn on_msg(&mut self, arrived_ms: f64, msg: ServerMsg, events: &mut Vec<Event>) {
        match msg {
            ServerMsg::Pong { t, server_ms } => {
                self.clock.on_pong(arrived_ms, t, server_ms);
                if let (Some(ep), Some(ping)) = (&mut self.ep, self.clock.ping_ms()) {
                    ep.set_rtt(u64::from(ping));
                }
            }
            ServerMsg::Welcome { player, server_name, record } => {
                if matches!(self.stage, Stage::Greeting) {
                    self.stage = Stage::Ready;
                    (self.player, self.records) = (Some(player), record);
                    events.push(Event::Connected { player, server_name });
                    for m in std::mem::take(&mut self.waiting) {
                        self.send(m);
                    }
                }
            }
            ServerMsg::TapePart { id, offset, total, data } => {
                let Some(f) = self.fetch.as_mut().filter(|f| f.id == id) else { return };
                let total = total as usize;
                // the parts come in order and add up to the total, or the recording is no good
                if offset as usize != f.data.len() || total > TAPE_MAX || f.data.len() + data.len() > total || (data.is_empty() && total > 0) {
                    self.fetch = None;
                    events.push(Event::TapeFailed(id));
                    return;
                }
                f.data.extend_from_slice(&data);
                if f.data.len() == total {
                    let data = self.fetch.take().map(|f| f.data).unwrap_or_default();
                    events.push(Event::Tape { id, data });
                } else {
                    events.push(Event::TapeProgress { id, got: f.data.len(), total });
                }
            }
            ServerMsg::TapeGone(id) => {
                if self.fetch.as_ref().is_some_and(|f| f.id == id) {
                    self.fetch = None;
                    events.push(Event::TapeFailed(id));
                }
            }
            msg => {
                match &msg {
                    ServerMsg::Room(room) => self.room = Some(room.clone()),
                    ServerMsg::Left(_) => (self.room, self.seat) = (None, None),
                    ServerMsg::Seat { token } => self.seat = Some(*token),
                    // a rejoin (#554): the player is who it was before the restart
                    ServerMsg::Resync { player, .. } => self.player = Some(*player),
                    _ => {}
                }
                events.push(Event::Msg(msg));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #578: the key is made once, read back the same, and a file that is not a key is refused and left alone.
    #[test]
    fn the_player_key_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("motor-net-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("sub").join("player.key");
        let key = player_key(&path).unwrap();
        assert_ne!(key, NO_KEY);
        assert_eq!(fs::read(&path).unwrap(), key);
        assert_eq!(player_key(&path).unwrap(), key, "read back, not made again");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        // another file's key differs
        assert_ne!(player_key(&dir.join("other.key")).unwrap(), key);
        for bad in [&b"short"[..], &[0u8; KEY_BYTES][..], &[7u8; KEY_BYTES + 1][..]] {
            fs::write(&path, bad).unwrap();
            assert!(player_key(&path).unwrap_err().contains("not a player key"));
            assert_eq!(fs::read(&path).unwrap(), bad, "left as it was");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
