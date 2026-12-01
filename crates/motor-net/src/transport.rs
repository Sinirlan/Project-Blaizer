//! The transport under the protocol (#7, our design): UDP datagrams, a cookie handshake, and per peer one
//! reliable-ordered and one unreliable channel. std only, no async, nothing blocks unless asked to.
//!
//! **Datagrams** (at most `MAX_DATAGRAM` bytes): `MH`, a kind byte, then
//!
//! | kind | body | |
//! |---|---|---|
//! | 0 Connect | proto u8, salt u64, zero padding to `CONNECT_BYTES` | game -> server; the first 4 bytes never change |
//! | 1 Challenge | salt, cookie u64 | the cookie is a keyed hash of the address, the salt and the time (`Cookies`) |
//! | 2 Reject | reason u8 | wrong protocol number, server full |
//! | 3 Data | salt, cookie, ack u16, items | both ways once connected |
//! | 4 Bye | salt, cookie, reason u8, a note of at most `NOTE_CHARS` | sent `BYE_REPEAT` times; the note is the server's version on a version refusal |
//! | 5 Rebind | salt, the connection's cookie, a new cookie | game -> server: the connection goes on from this address |
//! | 0 Query | a Connect with proto `QUERY_PROTO` (0), the salt is a nonce, zero padding to `QUERY_BYTES` | game -> server: how are you, without joining (#621) |
//! | 6 Info | nonce, proto u8, version hash u32, name, sessions u16, players u16, weekly bool | the answer to a Query, never longer than it |
//!
//! The server keeps nothing for an address until a Data datagram shows a valid cookie, so a forged sender address
//! costs it no memory, and what it answers to an unconnected address (Challenge, Reject, Info) is no longer than the
//! request. Salt and cookie then stay in every datagram: a third party that cannot read the traffic cannot inject.
//! Nothing is encrypted (a session password is a room lock, not a secret).
//!
//! **The status query** (#621 phase 2, our design): a saved server's dot, ping and name on the Multi page without a
//! connection. It has the layout of a Connect with protocol number 0, which no protocol ever had: a server of before
//! the query answers it as any Connect of another protocol, with `Reject(Proto)` (so the game still learns that it is
//! up, and its ping), a newer one with Info. Info's head (nonce, proto, version hash, name) stays in every version.
//!
//! **A changed address** (#7 phase 6; path validation as in QUIC, with the cookie we have anyway): a game that hears
//! nothing sends Connect again from the same socket. If its NAT mapping changed, the server sees a new address and
//! answers with a Challenge for that address; the game returns it in a Rebind next to the connection's own cookie,
//! which only it and the server know. The server moves the connection, queues and all, to the new address and
//! cookie. Until the game sees a datagram under the new cookie it keeps sending the Rebind and stamps its Data with
//! the old one, and the server never opens a second connection for a salt it has: a lost Rebind costs time only.
//!
//! **Items** of a Data datagram: a flag byte (0 unreliable, 1 reliable + id u16), a length u16, one message.
//! Reliable messages get ids from 0; `ack` is the next id the sender of the datagram expects (cumulative). Unacked
//! messages are sent again every `rto_ms`. The receiver hands them on in id order; one that comes early (a lost
//! or overtaken datagram before it) waits in a window of `AHEAD` ids, so only what was really lost is sent twice.
//! No selective acks: the traffic is lobby, chat and race events, a few messages a second at most.
//!
//! Time is a parameter everywhere (`now_ms`), so everything above a `Link` runs in virtual time in the tests:
//! `MemNet` is a network in memory, `Conditioner` adds lag, jitter, loss and duplicates to any link (also the
//! game's `--net-lag` / `--net-loss` debug option of phase 3).

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::proto::SERVER_NAME_CHARS;
use crate::wire::{Bad, Reader, Res, Rng, Writer};

/// Largest datagram sent or accepted: under the usual Internet path MTU with room for tunnels.
pub const MAX_DATAGRAM: usize = 1200;
/// Largest protocol message.
pub const MAX_MSG: usize = 1024;
/// Size of the Connect datagram: every answer to an unconnected address is smaller.
pub const CONNECT_BYTES: usize = 32;
/// Nothing heard from the peer for this long: the connection is gone.
pub const TIMEOUT_MS: u64 = 10_000;
/// Nothing heard for this long with a seat in a session: the seat is given up. Longer than `TIMEOUT_MS`, so a
/// drop or a changed address can be ridden out (the server's own value is `ServerConfig::seat_ms`).
pub const SEAT_MS: u64 = 30_000;
/// A racer's seat in a running race after its connection is gone (#554): held this long after the player was last
/// heard, for a `Rejoin` from the restarted game (the server's own value is `ServerConfig::rejoin_ms`).
pub const REJOIN_MS: u64 = 90_000;
/// Nothing heard for this long: a game starts asking for a way back (Connect again, then Rebind).
pub const STALL_MS: u64 = 2000;
/// A receive buffer for any datagram we accept (longer ones are cut and then refused by `parse`).
pub const RECV_BUF: usize = 2048;
pub const BYE_REPEAT: usize = 3;
/// The note of a Bye (`proto::VERSION_CHARS`).
pub const NOTE_CHARS: usize = 40;
/// The protocol number of a status query: never a protocol's own (they count from 1).
pub const QUERY_PROTO: u8 = 0;
/// A status query is at least this long (shorter, it is a Connect of protocol 0); an Info fits in it.
pub const QUERY_BYTES: usize = 192;

const MAGIC: [u8; 2] = *b"MH";
/// Data datagram: magic, kind, salt, cookie, ack.
const HEADER: usize = 2 + 1 + 8 + 8 + 2;
/// Reliable messages waiting for their ack before the peer counts as dead.
const MAX_UNACKED: usize = 1024;
const MAX_UNRELIABLE: usize = 64;
/// Reliable messages kept that arrived before an earlier one (64 KB per peer at the very most).
const AHEAD: u16 = 64;
/// Datagrams one `flush` may send.
const MAX_BURST: usize = 8;
const RTO_DEFAULT_MS: u64 = 150;
/// A datagram at least this often, so the peer's timeout and a NAT mapping stay alive.
const KEEPALIVE_MS: u64 = 1000;
const COOKIE_BUCKET_MS: u64 = 10_000;

/// A received datagram: its length in the buffer, the sender, and how long before `now_ms` it arrived.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Got {
    pub len: usize,
    pub from: SocketAddr,
    /// ms; 0 when the link cannot tell (it then arrived "now")
    pub age_ms: f64,
}

/// Something that carries datagrams: a UDP socket, the in-memory test network, or a `Conditioner` around either.
pub trait Link: Send {
    fn send(&mut self, now_ms: u64, to: SocketAddr, data: &[u8]);
    /// The next datagram, if there is one. `wait_ms` > 0 lets a real socket block that long for it.
    fn recv(&mut self, now_ms: u64, buf: &mut [u8], wait_ms: u64) -> Option<Got>;
    fn local_addr(&self) -> Option<SocketAddr> {
        None
    }
}

type Stamped = Arc<Mutex<VecDeque<(Instant, SocketAddr, Vec<u8>)>>>;

/// A UDP socket. Plain, its owner reads it (the server, which blocks on it and so sees a datagram at once).
/// `stamped`, a thread reads it and notes when each datagram arrives, for an owner that only looks once per frame.
pub struct UdpLink {
    sock: UdpSocket,
    blocking: bool,
    /// the reader thread's queue and its stop flag
    stamped: Option<(Stamped, Arc<AtomicBool>)>,
}

impl UdpLink {
    pub fn bind(addr: SocketAddr) -> io::Result<UdpLink> {
        let sock = UdpSocket::bind(addr)?;
        sock.set_nonblocking(true)?;
        Ok(UdpLink { sock, blocking: false, stamped: None })
    }

    /// A game's socket: any free port, of the address family of `server`, `stamped`.
    pub fn for_server(server: SocketAddr) -> io::Result<UdpLink> {
        let any: SocketAddr = if server.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (Ipv6Addr::UNSPECIFIED, 0).into() };
        UdpLink::bind(any)?.stamped()
    }

    /// Read the socket on a thread that keeps every datagram with its arrival time, so `Got::age_ms` is exact
    /// however rarely `recv` is called. The clock estimate needs that: a reply that waited most of a frame to be
    /// read would otherwise look like a slower link, by a different amount on every game (`clock`).
    pub fn stamped(mut self) -> io::Result<UdpLink> {
        // the clone shares the socket, blocking mode included: from here on only the thread reads it
        let sock = self.sock.try_clone()?;
        sock.set_nonblocking(false)?;
        sock.set_read_timeout(Some(Duration::from_millis(250)))?;
        self.blocking = true;
        let queue = Stamped::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (q, halt) = (queue.clone(), stop.clone());
        std::thread::Builder::new().name("motor-net recv".into()).spawn(move || {
            let mut buf = [0u8; RECV_BUF];
            while !halt.load(Ordering::Relaxed) {
                match sock.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        let mut q = q.lock().unwrap_or_else(|e| e.into_inner());
                        if q.len() < 1024 {
                            q.push_back((Instant::now(), from, buf[..n].to_vec()));
                        }
                    }
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset | ErrorKind::Interrupted) => {}
                    // a broken socket must not spin
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        })?;
        self.stamped = Some((queue, stop));
        Ok(self)
    }
}

impl Drop for UdpLink {
    fn drop(&mut self) {
        if let Some((_, stop)) = &self.stamped {
            // the thread ends at its next read timeout and closes its clone of the socket
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Link for UdpLink {
    fn send(&mut self, _now_ms: u64, to: SocketAddr, data: &[u8]) {
        // a full send buffer or an unreachable peer loses a datagram, as the network may anyway
        let _ = self.sock.send_to(data, to);
    }

    fn recv(&mut self, _now_ms: u64, buf: &mut [u8], wait_ms: u64) -> Option<Got> {
        if let Some((queue, _)) = &self.stamped {
            let (at, from, data) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()?;
            let len = data.len().min(buf.len());
            buf[..len].copy_from_slice(&data[..len]);
            return Some(Got { len, from, age_ms: at.elapsed().as_secs_f64() * 1000.0 });
        }
        let block = wait_ms > 0;
        if block {
            // a zero timeout is an error, and Windows rounds short ones up
            if self.sock.set_nonblocking(false).is_err() || self.sock.set_read_timeout(Some(Duration::from_millis(wait_ms))).is_err() {
                return None;
            }
            self.blocking = true;
        } else if self.blocking {
            self.sock.set_nonblocking(true).ok()?;
            self.blocking = false;
        }
        for _ in 0..8 {
            match self.sock.recv_from(buf) {
                Ok((len, from)) => return Some(Got { len, from, age_ms: 0.0 }),
                // Windows reports the ICMP "port unreachable" of an earlier send here: not an error of this socket
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::Interrupted) => continue,
                // WouldBlock, TimedOut (the name differs by platform), or a datagram longer than the buffer on Windows
                Err(_) => return None,
            }
        }
        None
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        self.sock.local_addr().ok()
    }
}

#[derive(Default)]
struct MemState {
    queues: HashMap<SocketAddr, VecDeque<(SocketAddr, Vec<u8>)>>,
    /// a link's first address -> where `rehome` put it
    moved: HashMap<SocketAddr, SocketAddr>,
}

impl MemState {
    fn now_at(&self, born: SocketAddr) -> SocketAddr {
        self.moved.get(&born).copied().unwrap_or(born)
    }
}

/// A network in memory: instant, lossless delivery between its links. For tests.
#[derive(Clone, Default)]
pub struct MemNet {
    state: Arc<Mutex<MemState>>,
}

impl MemNet {
    pub fn new() -> MemNet {
        MemNet::default()
    }

    /// A node at `addr`; datagrams sent to an address without a node vanish.
    pub fn link(&self, addr: SocketAddr) -> MemLink {
        self.lock().queues.entry(addr).or_default();
        MemLink { net: self.clone(), addr }
    }

    /// The link made at `born` is at `to` from now on, as behind a NAT that gave it a new mapping: what is still
    /// on its way to the old address is lost, and so is everything sent there later.
    pub fn rehome(&self, born: SocketAddr, to: SocketAddr) {
        let mut s = self.lock();
        let old = s.now_at(born);
        s.queues.remove(&old);
        s.queues.entry(to).or_default();
        s.moved.insert(born, to);
    }

    /// An address for node `n`, each on its own IP.
    pub fn addr(n: u16) -> SocketAddr {
        (Ipv4Addr::new(10, 0, (n >> 8) as u8, n as u8), 16000).into()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct MemLink {
    net: MemNet,
    addr: SocketAddr,
}

impl Link for MemLink {
    fn send(&mut self, _now_ms: u64, to: SocketAddr, data: &[u8]) {
        let mut s = self.net.lock();
        let from = s.now_at(self.addr);
        if let Some(q) = s.queues.get_mut(&to) {
            if q.len() < 4096 {
                q.push_back((from, data.to_vec()));
            }
        }
    }

    fn recv(&mut self, _now_ms: u64, buf: &mut [u8], _wait_ms: u64) -> Option<Got> {
        let mut s = self.net.lock();
        let at = s.now_at(self.addr);
        let (from, data) = s.queues.get_mut(&at)?.pop_front()?;
        drop(s);
        let len = data.len().min(buf.len());
        buf[..len].copy_from_slice(&data[..len]);
        Some(Got { len, from, age_ms: 0.0 })
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        Some(self.net.lock().now_at(self.addr))
    }
}

impl Drop for MemLink {
    fn drop(&mut self) {
        let mut s = self.net.lock();
        let at = s.now_at(self.addr);
        s.queues.remove(&at);
        s.moved.remove(&self.addr);
    }
}

/// A worse link, for tests and the game's debug flags.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LinkOptions {
    /// added round trip (ping): half on the way out, half on the way in
    pub lag_ms: u32,
    /// up to this much more, per datagram and direction (so datagrams also change order)
    pub jitter_ms: u32,
    /// share of datagrams lost, per direction (0..1)
    pub loss: f32,
    /// share of datagrams sent twice
    pub dup: f32,
    pub seed: u64,
    /// the link is dead from this time on (the link's own `now_ms`), for `cut_ms`: a drop to test the seat hold
    pub cut_at_ms: u64,
    /// 0 = no cut
    pub cut_ms: u64,
}

impl LinkOptions {
    pub fn is_clean(&self) -> bool {
        self.lag_ms == 0 && self.jitter_ms == 0 && self.loss <= 0.0 && self.dup <= 0.0 && self.cut_ms == 0
    }

    /// Nothing gets through at `now_ms`.
    pub fn cut(&self, now_ms: u64) -> bool {
        now_ms >= self.cut_at_ms && now_ms - self.cut_at_ms < self.cut_ms
    }
}

struct Held {
    /// ms, with the fraction an exact arrival time brings
    due: f64,
    seq: u64,
    peer: SocketAddr,
    data: Vec<u8>,
}

/// A link with `LinkOptions` applied. Held datagrams move on the next `send` or `recv`, so the owner has to keep
/// polling (a game does, every frame).
pub struct Conditioner {
    inner: Box<dyn Link>,
    opt: LinkOptions,
    rng: Rng,
    seq: u64,
    out: Vec<Held>,
    inq: Vec<Held>,
}

impl Conditioner {
    pub fn new(inner: Box<dyn Link>, opt: LinkOptions) -> Conditioner {
        Conditioner { inner, opt, rng: Rng::new(opt.seed), seq: 0, out: Vec::new(), inq: Vec::new() }
    }

    /// A datagram that got here at `at_ms` moves on after half the lag and its jitter, unless it is lost.
    fn hold(&mut self, at_ms: f64, peer: SocketAddr, data: &[u8]) -> Option<Held> {
        if self.opt.cut(at_ms.max(0.0) as u64) || (self.opt.loss > 0.0 && self.rng.unit() < f64::from(self.opt.loss)) {
            return None;
        }
        self.seq += 1;
        let due = at_ms + f64::from(self.opt.lag_ms) / 2.0 + self.rng.below(u64::from(self.opt.jitter_ms) + 1) as f64;
        Some(Held { due, seq: self.seq, peer, data: data.to_vec() })
    }

    /// The held datagram that is due first, if one is.
    fn take_due(q: &mut Vec<Held>, now_ms: u64) -> Option<Held> {
        let i = (0..q.len()).filter(|&i| q[i].due <= now_ms as f64).min_by(|&a, &b| q[a].due.total_cmp(&q[b].due).then(q[a].seq.cmp(&q[b].seq)))?;
        Some(q.swap_remove(i))
    }

    fn pump(&mut self, now_ms: u64) {
        while let Some(h) = Self::take_due(&mut self.out, now_ms) {
            self.inner.send(now_ms, h.peer, &h.data);
        }
    }
}

impl Link for Conditioner {
    fn send(&mut self, now_ms: u64, to: SocketAddr, data: &[u8]) {
        let copies = 1 + usize::from(self.opt.dup > 0.0 && self.rng.unit() < f64::from(self.opt.dup));
        for _ in 0..copies {
            if let Some(h) = self.hold(now_ms as f64, to, data) {
                self.out.push(h);
            }
        }
        self.pump(now_ms);
    }

    fn recv(&mut self, now_ms: u64, buf: &mut [u8], _wait_ms: u64) -> Option<Got> {
        self.pump(now_ms);
        let mut tmp = [0u8; RECV_BUF];
        while let Some(got) = self.inner.recv(now_ms, &mut tmp, 0) {
            if let Some(h) = self.hold(now_ms as f64 - got.age_ms, got.from, &tmp[..got.len]) {
                self.inq.push(h);
            }
        }
        let h = Self::take_due(&mut self.inq, now_ms)?;
        let len = h.data.len().min(buf.len());
        buf[..len].copy_from_slice(&h.data[..len]);
        // it "arrived" when it was due, however late it is read
        Some(Got { len, from: h.peer, age_ms: now_ms as f64 - h.due })
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        self.inner.local_addr()
    }
}

/// A datagram, parsed down to its kind.
#[derive(Debug, PartialEq, Eq)]
pub enum Datagram<'a> {
    Connect { proto: u8, salt: u64 },
    Challenge { salt: u64, cookie: u64 },
    Reject { reason: u8 },
    Data { salt: u64, cookie: u64, body: &'a [u8] },
    Bye { salt: u64, cookie: u64, reason: u8, note: String },
    Rebind { salt: u64, old: u64, new: u64 },
    /// a status query (a Connect of `QUERY_PROTO` of at least `QUERY_BYTES`)
    Query { nonce: u64 },
    Info(Info),
}

/// What a server says about itself to a status query (#621).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// the query's
    pub nonce: u64,
    /// the server's protocol number and `lan::version_hash` of its version: whether this game can join it
    pub proto: u8,
    pub version_hash: u32,
    pub name: String,
    pub sessions: u16,
    /// players connected (in a session or not)
    pub players: u16,
    /// it runs the weekly challenge
    pub weekly: bool,
}

pub fn parse(b: &[u8]) -> Res<Datagram<'_>> {
    if b.len() > MAX_DATAGRAM {
        return Err(Bad);
    }
    let mut r = Reader::new(b);
    if r.array::<2>()? != MAGIC {
        return Err(Bad);
    }
    let d = match r.u8()? {
        // a shorter Connect could be answered with more than it cost to send
        0 if b.len() >= CONNECT_BYTES => {
            let (proto, salt) = (r.u8()?, r.u64()?);
            return Ok(if proto == QUERY_PROTO && b.len() >= QUERY_BYTES { Datagram::Query { nonce: salt } } else { Datagram::Connect { proto, salt } });
        }
        1 => Datagram::Challenge { salt: r.u64()?, cookie: r.u64()? },
        2 => Datagram::Reject { reason: r.u8()? },
        3 => return Ok(Datagram::Data { salt: r.u64()?, cookie: r.u64()?, body: r.rest() }),
        4 => Datagram::Bye { salt: r.u64()?, cookie: r.u64()?, reason: r.u8()?, note: r.str(NOTE_CHARS)? },
        5 => Datagram::Rebind { salt: r.u64()?, old: r.u64()?, new: r.u64()? },
        6 => Datagram::Info(Info { nonce: r.u64()?, proto: r.u8()?, version_hash: r.u32()?, name: r.str(SERVER_NAME_CHARS)?, sessions: r.u16()?, players: r.u16()?, weekly: r.bool()? }),
        _ => return Err(Bad),
    };
    r.end()?;
    Ok(d)
}

fn start(kind: u8) -> Writer {
    let mut w = Writer::new();
    w.bytes(&MAGIC).u8(kind);
    w
}

pub fn connect(proto: u8, salt: u64) -> Vec<u8> {
    let mut w = start(0);
    w.u8(proto).u64(salt);
    w.buf.resize(CONNECT_BYTES, 0);
    w.buf
}

pub fn challenge(salt: u64, cookie: u64) -> Vec<u8> {
    let mut w = start(1);
    w.u64(salt).u64(cookie);
    w.buf
}

pub fn reject(reason: u8) -> Vec<u8> {
    let mut w = start(2);
    w.u8(reason);
    w.buf
}

pub fn bye(salt: u64, cookie: u64, reason: u8, note: &str) -> Vec<u8> {
    let mut w = start(4);
    w.u64(salt).u64(cookie).u8(reason).str(note, NOTE_CHARS);
    w.buf
}

pub fn rebind(salt: u64, old: u64, new: u64) -> Vec<u8> {
    let mut w = start(5);
    w.u64(salt).u64(old).u64(new);
    w.buf
}

/// A status query with this nonce.
pub fn query(nonce: u64) -> Vec<u8> {
    let mut w = start(0);
    w.u8(QUERY_PROTO).u64(nonce);
    w.buf.resize(QUERY_BYTES, 0);
    w.buf
}

/// The Info datagram, if it is at most `limit` long (the query's length): an answer never amplifies.
pub fn info(i: &Info, limit: usize) -> Option<Vec<u8>> {
    let mut w = start(6);
    w.u64(i.nonce).u8(i.proto).u32(i.version_hash).str(&i.name, SERVER_NAME_CHARS).u16(i.sessions).u16(i.players).bool(i.weekly);
    (w.buf.len() <= limit).then_some(w.buf)
}

/// The server's cookies: a keyed hash (std's SipHash with a random key per `Cookies`) of the asking address, its
/// salt and the 10 s time bucket. Whoever returns it can receive at that address; it is good for 10 to 20 s.
pub struct Cookies {
    key: RandomState,
}

impl Default for Cookies {
    fn default() -> Cookies {
        Cookies { key: RandomState::new() }
    }
}

impl Cookies {
    fn at(&self, addr: SocketAddr, salt: u64, bucket: u64) -> u64 {
        self.key.hash_one((addr, salt, bucket))
    }

    pub fn make(&self, addr: SocketAddr, salt: u64, now_ms: u64) -> u64 {
        self.at(addr, salt, now_ms / COOKIE_BUCKET_MS)
    }

    pub fn check(&self, addr: SocketAddr, salt: u64, cookie: u64, now_ms: u64) -> bool {
        let bucket = now_ms / COOKIE_BUCKET_MS;
        cookie == self.at(addr, salt, bucket) || (bucket > 0 && cookie == self.at(addr, salt, bucket - 1))
    }

    /// Seat token `n` (#554): the same keyed hash over a counter, in a domain of its own (a `u8` tag first), never 0.
    /// Unlike the crate's xorshift (`wire::Rng`), nobody can tell the next token from the ones seen.
    pub fn token(&self, n: u64) -> u64 {
        self.key.hash_one((b'S', n)).max(1)
    }
}

/// Traffic counters of one endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkStats {
    pub datagrams_in: u64,
    pub datagrams_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// reliable messages sent again
    pub resends: u64,
}

struct Pending {
    id: u16,
    data: Vec<u8>,
    sent_ms: Option<u64>,
}

/// One side of a connection: queues messages, builds and reads Data datagrams. The owner does the socket I/O and
/// checks salt and cookie before `receive`.
pub struct Endpoint {
    pub salt: u64,
    pub cookie: u64,
    next_id: u16,
    unacked: VecDeque<Pending>,
    unreliable: Vec<Vec<u8>>,
    /// the next reliable id to take: our ack
    expect: u16,
    /// messages that came before `expect` did, by id
    ahead: HashMap<u16, Vec<u8>>,
    ack_due: bool,
    pub last_heard_ms: u64,
    last_sent_ms: u64,
    pub rto_ms: u64,
    pub stats: LinkStats,
}

impl Endpoint {
    pub fn new(salt: u64, cookie: u64, now_ms: u64) -> Endpoint {
        Endpoint { salt, cookie, next_id: 0, unacked: VecDeque::new(), unreliable: Vec::new(), expect: 0, ahead: HashMap::new(), ack_due: false, last_heard_ms: now_ms, last_sent_ms: now_ms, rto_ms: RTO_DEFAULT_MS, stats: LinkStats::default() }
    }

    /// Queue a reliable message. `false`: it is too long, or the peer has not acked for so long that the queue is
    /// full; the owner should drop the connection.
    #[must_use]
    pub fn send_reliable(&mut self, msg: Vec<u8>) -> bool {
        if msg.len() > MAX_MSG || self.unacked.len() >= MAX_UNACKED {
            return false;
        }
        self.unacked.push_back(Pending { id: self.next_id, data: msg, sent_ms: None });
        self.next_id = self.next_id.wrapping_add(1);
        true
    }

    /// Queue an unreliable message for the next `flush`; dropped if it is too long or the queue is full.
    pub fn send_unreliable(&mut self, msg: Vec<u8>) {
        if msg.len() <= MAX_MSG && self.unreliable.len() < MAX_UNRELIABLE {
            self.unreliable.push(msg);
        }
    }

    /// Reliable messages not yet acked.
    pub fn unacked(&self) -> usize {
        self.unacked.len()
    }

    /// The peer's measured round trip: resends wait twice that.
    pub fn set_rtt(&mut self, rtt_ms: u64) {
        self.rto_ms = (2 * rtt_ms).clamp(60, 500);
    }

    /// The body of a Data datagram (after salt and cookie): the messages it delivers go to `out`, reliable ones
    /// in order and once.
    pub fn receive(&mut self, now_ms: u64, body: &[u8], out: &mut Vec<Vec<u8>>) -> Res<()> {
        let mut r = Reader::new(body);
        let ack = r.u16()?;
        let mut items = Vec::new();
        while r.left() > 0 {
            let id = match r.u8()? {
                0 => None,
                1 => Some(r.u16()?),
                _ => return Err(Bad),
            };
            let n = usize::from(r.u16()?);
            if n > MAX_MSG {
                return Err(Bad);
            }
            items.push((id, r.bytes(n)?));
        }
        // the datagram is whole: now it counts
        self.last_heard_ms = now_ms;
        self.stats.datagrams_in += 1;
        self.stats.bytes_in += (HEADER - 2 + body.len()) as u64;
        if let Some(first) = self.unacked.front().map(|p| p.id) {
            let acked = usize::from(ack.wrapping_sub(first));
            if acked <= self.unacked.len() {
                self.unacked.drain(..acked);
            }
        }
        for (id, data) in items {
            match id {
                None => out.push(data.to_vec()),
                Some(id) => {
                    // also for a repeat: our ack got lost
                    self.ack_due = true;
                    // how far past the next one; a repeat of an old id wraps to a large number
                    let early = id.wrapping_sub(self.expect);
                    if early == 0 {
                        out.push(data.to_vec());
                        self.expect = self.expect.wrapping_add(1);
                        while let Some(next) = self.ahead.remove(&self.expect) {
                            out.push(next);
                            self.expect = self.expect.wrapping_add(1);
                        }
                    } else if early < AHEAD {
                        self.ahead.entry(id).or_insert_with(|| data.to_vec());
                    }
                }
            }
        }
        Ok(())
    }

    fn emit(&mut self, now_ms: u64, dg: &mut Vec<u8>, send: &mut dyn FnMut(&[u8])) {
        send(dg);
        self.stats.datagrams_out += 1;
        self.stats.bytes_out += dg.len() as u64;
        self.last_sent_ms = now_ms;
        self.ack_due = false;
        dg.truncate(HEADER);
    }

    /// Send what is due: new and timed-out reliable messages, the queued unreliable ones, or a bare ack / keepalive.
    pub fn flush(&mut self, now_ms: u64, send: &mut dyn FnMut(&[u8])) {
        let mut w = start(3);
        w.u64(self.salt).u64(self.cookie).u16(self.expect);
        let mut dg = w.buf;
        let mut sent = 0;
        for i in 0..self.unacked.len() {
            let p = &self.unacked[i];
            if p.sent_ms.is_some_and(|t| now_ms.saturating_sub(t) < self.rto_ms) {
                continue;
            }
            if dg.len() + 5 + p.data.len() > MAX_DATAGRAM {
                self.emit(now_ms, &mut dg, send);
                sent += 1;
                if sent >= MAX_BURST {
                    break;
                }
            }
            let p = &mut self.unacked[i];
            dg.push(1);
            dg.extend_from_slice(&p.id.to_le_bytes());
            dg.extend_from_slice(&(p.data.len() as u16).to_le_bytes());
            dg.extend_from_slice(&p.data);
            self.stats.resends += u64::from(p.sent_ms.is_some());
            p.sent_ms = Some(now_ms);
        }
        for m in std::mem::take(&mut self.unreliable) {
            if dg.len() + 3 + m.len() > MAX_DATAGRAM {
                self.emit(now_ms, &mut dg, send);
            }
            dg.push(0);
            dg.extend_from_slice(&(m.len() as u16).to_le_bytes());
            dg.extend_from_slice(&m);
        }
        if dg.len() > HEADER || self.ack_due || now_ms.saturating_sub(self.last_sent_ms) >= KEEPALIVE_MS {
            self.emit(now_ms, &mut dg, send);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything `from` has to send goes over a bad wire to `to`: lost, doubled, out of order.
    fn carry(from: &mut Endpoint, to: &mut Endpoint, now: u64, rng: &mut Rng, loss: f64, got: &mut Vec<Vec<u8>>) {
        let mut wire: Vec<Vec<u8>> = Vec::new();
        from.flush(now, &mut |d| wire.push(d.to_vec()));
        for i in (1..wire.len()).rev() {
            wire.swap(i, rng.below(i as u64 + 1) as usize);
        }
        for d in wire {
            assert!(d.len() <= MAX_DATAGRAM);
            if rng.unit() < loss {
                continue;
            }
            for _ in 0..1 + usize::from(rng.unit() < 0.1) {
                let Ok(Datagram::Data { salt, cookie, body }) = parse(&d) else { panic!("not a data datagram") };
                assert_eq!((salt, cookie), (to.salt, to.cookie));
                to.receive(now, body, got).unwrap();
            }
        }
    }

    fn msg(i: u32, rng: &mut Rng) -> Vec<u8> {
        let mut m = i.to_le_bytes().to_vec();
        m.resize(4 + rng.below(300) as usize, i as u8);
        m
    }

    fn exchange(first_id: u16, loss: f64, count: u32) -> (Endpoint, Endpoint) {
        let mut rng = Rng::new(u64::from(first_id) + 1);
        let (mut a, mut b) = (Endpoint::new(1, 2, 0), Endpoint::new(1, 2, 0));
        (a.next_id, b.expect, b.next_id, a.expect) = (first_id, first_id, first_id, first_id);
        let (mut sent_a, mut sent_b, mut got_a, mut got_b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut now = 0;
        while (got_a.len() < sent_b.len() || got_b.len() < sent_a.len() || sent_a.len() < count as usize) && now < 600_000 {
            now += 10;
            // bursts of new messages each way, and unreliable noise that must not disturb the order
            if sent_a.len() < count as usize && rng.unit() < 0.3 {
                for _ in 0..=rng.below(12) {
                    let m = msg(sent_a.len() as u32, &mut rng);
                    assert!(a.send_reliable(m.clone()));
                    sent_a.push(m);
                }
            }
            if sent_b.len() < count as usize / 2 && rng.unit() < 0.2 {
                let m = msg(sent_b.len() as u32, &mut rng);
                assert!(b.send_reliable(m.clone()));
                sent_b.push(m);
            }
            a.send_unreliable(vec![0xee; 70]);
            let mut noise = Vec::new();
            carry(&mut a, &mut b, now, &mut rng, loss, &mut noise);
            got_b.extend(noise.into_iter().filter(|m| m[..] != [0xee; 70][..]));
            carry(&mut b, &mut a, now, &mut rng, loss, &mut got_a);
        }
        assert_eq!(got_b.len(), sent_a.len(), "after {now} ms");
        assert!(got_b == sent_a, "a -> b arrived changed or out of order");
        assert!(got_a == sent_b, "b -> a arrived changed or out of order");
        // the last acks are still on their way: nothing new may come out of that
        for now in (now..now + 5000).step_by(10) {
            carry(&mut a, &mut b, now, &mut rng, loss, &mut got_b);
            carry(&mut b, &mut a, now, &mut rng, loss, &mut got_a);
        }
        assert_eq!((got_b.len(), got_a.len()), (sent_a.len(), sent_b.len()), "a late repeat was delivered again");
        (a, b)
    }

    #[test]
    fn reliable_messages_arrive_once_and_in_order_under_loss() {
        let (a, b) = exchange(0, 0.10, 2000);
        assert!(a.stats.resends > 0, "10 % loss must have cost resends");
        assert_eq!((a.unacked(), b.unacked()), (0, 0));
        // and it also works when a third of the datagrams are lost
        exchange(0, 0.33, 300);
    }

    #[test]
    fn a_clean_link_never_resends() {
        let (a, b) = exchange(0, 0.0, 500);
        assert_eq!((a.stats.resends, b.stats.resends), (0, 0));
    }

    #[test]
    fn reliable_ids_wrap() {
        let (a, _) = exchange(65_400, 0.10, 600);
        assert!(a.next_id < 1000, "the ids went round");
    }

    #[test]
    fn a_dead_peer_fills_the_queue_and_an_idle_one_gets_keepalives() {
        let mut a = Endpoint::new(1, 2, 0);
        for _ in 0..MAX_UNACKED {
            assert!(a.send_reliable(vec![1]));
        }
        assert!(!a.send_reliable(vec![1]));
        assert!(!Endpoint::new(1, 2, 0).send_reliable(vec![0; MAX_MSG + 1]));
        // one flush sends a bounded burst
        let mut n = 0;
        a.flush(0, &mut |_| n += 1);
        assert!((1..=MAX_BURST + 1).contains(&n), "{n}");
        let mut idle = Endpoint::new(1, 2, 0);
        let mut n = 0;
        for now in (0..5000).step_by(10) {
            idle.flush(now, &mut |d| {
                assert_eq!(d.len(), HEADER);
                n += 1;
            });
        }
        assert_eq!(n, 4, "one keepalive a second");
    }

    #[test]
    fn datagrams_parse_back_and_noise_is_refused() {
        assert_eq!(connect(9, 77).len(), CONNECT_BYTES);
        assert_eq!(parse(&connect(9, 77)), Ok(Datagram::Connect { proto: 9, salt: 77 }));
        assert_eq!(parse(&connect(9, 77)[..CONNECT_BYTES - 1]), Err(Bad));
        assert_eq!(parse(&challenge(5, 6)), Ok(Datagram::Challenge { salt: 5, cookie: 6 }));
        assert_eq!(parse(&reject(4)), Ok(Datagram::Reject { reason: 4 }));
        assert_eq!(parse(&bye(5, 6, 15, "")), Ok(Datagram::Bye { salt: 5, cookie: 6, reason: 15, note: String::new() }));
        assert_eq!(parse(&bye(5, 6, 2, "0.9.0-alpha 34e5aaf")), Ok(Datagram::Bye { salt: 5, cookie: 6, reason: 2, note: "0.9.0-alpha 34e5aaf".into() }));
        assert_eq!(parse(&rebind(5, 6, 7)), Ok(Datagram::Rebind { salt: 5, old: 6, new: 7 }));
        assert_eq!(parse(&rebind(5, 6, 7)[..26]), Err(Bad));
        // the answers to an address that has shown no cookie are smaller than what it sent
        assert!(challenge(5, 6).len() < CONNECT_BYTES && reject(4).len() < CONNECT_BYTES);
        assert_eq!(parse(b"XY\x03"), Err(Bad));
        assert_eq!(parse(&[&bye(5, 6, 15, "")[..], &[0]].concat()), Err(Bad));
        assert_eq!(parse(&[&rebind(5, 6, 7)[..], &[0]].concat()), Err(Bad));
        assert_eq!(parse(&vec![b'M'; MAX_DATAGRAM + 1]), Err(Bad));
        // noise, and valid data datagrams with bytes changed: nothing panics, and a refused datagram changes nothing
        let mut rng = Rng::new(3);
        let mut a = Endpoint::new(1, 2, 0);
        assert!(a.send_reliable(vec![7; 40]));
        a.send_unreliable(vec![8; 70]);
        let mut good = Vec::new();
        a.flush(0, &mut |d| good = d.to_vec());
        for i in 0..200_000 {
            let mut d: Vec<u8> = if i % 2 == 0 { (0..rng.below(64)).map(|_| rng.next_u64() as u8).collect() } else { good.clone() };
            if i % 2 == 1 {
                let at = HEADER - 2 + rng.below((d.len() - HEADER + 2) as u64) as usize;
                d[at] = rng.next_u64() as u8;
                d.truncate(d.len() - rng.below(4) as usize);
            }
            if let Ok(Datagram::Data { body, .. }) = parse(&d) {
                let mut b = Endpoint::new(1, 2, 0);
                let mut out = Vec::new();
                if b.receive(5, body, &mut out).is_err() {
                    assert!(out.is_empty() && b.last_heard_ms == 0 && b.expect == 0);
                }
            }
        }
    }

    #[test]
    fn a_status_query_is_a_connect_of_protocol_0_and_its_info_never_amplifies() {
        let q = query(42);
        assert_eq!(q.len(), QUERY_BYTES);
        assert_eq!(parse(&q), Ok(Datagram::Query { nonce: 42 }));
        // shorter: a Connect of protocol 0, which every server refuses as another protocol (4 bytes)
        assert_eq!(parse(&q[..QUERY_BYTES - 1]), Ok(Datagram::Connect { proto: QUERY_PROTO, salt: 42 }));
        assert_eq!(parse(&q[..CONNECT_BYTES]), Ok(Datagram::Connect { proto: QUERY_PROTO, salt: 42 }));
        // longer is still a query, and a real protocol's Connect of any length stays a Connect
        assert_eq!(parse(&[&q[..], &[0; 8]].concat()), Ok(Datagram::Query { nonce: 42 }));
        let mut c = connect(8, 5);
        c.resize(QUERY_BYTES, 0);
        assert_eq!(parse(&c), Ok(Datagram::Connect { proto: 8, salt: 5 }));
        let i = Info { nonce: 42, proto: 8, version_hash: 0xdead_beef, name: "Sin's garage".into(), sessions: 3, players: 11, weekly: true };
        let b = info(&i, QUERY_BYTES).unwrap();
        assert_eq!(parse(&b), Ok(Datagram::Info(i.clone())));
        assert_eq!(parse(&b[..b.len() - 1]), Err(Bad));
        assert_eq!(parse(&[&b[..], &[0]].concat()), Err(Bad));
        // the longest name in 4-byte characters still fits in the query
        let wide = Info { name: "𝕎".repeat(SERVER_NAME_CHARS + 5), ..i.clone() };
        let b = info(&wide, QUERY_BYTES).unwrap();
        assert!(b.len() <= QUERY_BYTES, "{} bytes", b.len());
        assert_eq!(parse(&b).map(|d| matches!(d, Datagram::Info(Info { ref name, .. }) if name.chars().count() == SERVER_NAME_CHARS)), Ok(true));
        assert_eq!(info(&wide, b.len() - 1), None, "never past its limit");
    }

    #[test]
    fn cookies_bind_address_salt_and_time() {
        let c = Cookies::default();
        let (a, b) = (MemNet::addr(1), MemNet::addr(2));
        let k = c.make(a, 99, 25_000);
        assert!(c.check(a, 99, k, 25_000) && c.check(a, 99, k, 39_999));
        assert!(!c.check(a, 99, k, 40_000), "two buckets later it is stale");
        assert!(!c.check(b, 99, k, 25_000) && !c.check(a, 98, k, 25_000) && !c.check(a, 99, k ^ 1, 25_000));
        assert!(!Cookies::default().check(a, 99, k, 25_000), "another server's key");
    }

    #[test]
    fn the_conditioner_delays_loses_and_doubles() {
        let net = MemNet::new();
        let (a, b) = (MemNet::addr(1), MemNet::addr(2));
        let mut far = net.link(b);
        let mut buf = [0u8; RECV_BUF];
        // out: half the lag, about a fifth lost
        let mut near = Conditioner::new(Box::new(net.link(a)), LinkOptions { lag_ms: 100, loss: 0.2, seed: 1, ..Default::default() });
        let mut got = 0;
        for now in 0..2000u64 {
            if now < 1000 {
                near.send(now, b, &now.to_le_bytes());
            }
            near.recv(now, &mut buf, 0);
            while let Some(g) = far.recv(now, &mut buf, 0) {
                let sent = u64::from_le_bytes(buf[..g.len].try_into().unwrap());
                assert_eq!((g.from, now - sent, g.age_ms), (a, 50, 0.0));
                got += 1;
            }
        }
        assert!((740..=860).contains(&got), "{got} of 1000 arrived");
        // in: the other half, with jitter, and doubles on the way out
        let mut near = Conditioner::new(Box::new(net.link(a)), LinkOptions { lag_ms: 100, jitter_ms: 20, dup: 1.0, seed: 2, ..Default::default() });
        let (mut back, mut late) = (0, 0);
        for now in 0..2000u64 {
            if now < 500 {
                near.send(now, b, &now.to_le_bytes());
            }
            while let Some(g) = far.recv(now, &mut buf, 0) {
                far.send(now, a, &buf[..g.len]);
            }
            while let Some(g) = near.recv(now, &mut buf, 0) {
                let trip = now - u64::from_le_bytes(buf[..g.len].try_into().unwrap());
                assert!(g.from == b && g.age_ms == 0.0 && (100..=140).contains(&trip), "{trip}");
                late += u64::from(trip > 100);
                back += 1;
            }
        }
        assert_eq!(back, 1000, "every datagram twice");
        assert!(late > 500);
        // read late, as a game between two frames: the age says when it came (50 ms of lag and 0..20 of jitter in)
        far.send(3000, a, b"late");
        assert!(near.recv(3000, &mut buf, 0).is_none());
        let g = near.recv(3100, &mut buf, 0).unwrap();
        assert!((30.0..=50.0).contains(&g.age_ms), "{}", g.age_ms);
        assert!(LinkOptions::default().is_clean() && !LinkOptions { loss: 0.1, ..Default::default() }.is_clean());
        // a cut: nothing either way for its length, then the link is back
        let cut = LinkOptions { cut_at_ms: 100, cut_ms: 50, ..Default::default() };
        assert!(!cut.is_clean() && !cut.cut(99) && cut.cut(100) && cut.cut(149) && !cut.cut(150));
        let mut near = Conditioner::new(Box::new(net.link(MemNet::addr(3))), cut);
        let (mut out, mut back) = (Vec::new(), Vec::new());
        for now in (0..300u64).step_by(10) {
            near.send(now, b, &now.to_le_bytes());
            far.send(now, MemNet::addr(3), &now.to_le_bytes());
            while let Some(g) = far.recv(now, &mut buf, 0) {
                out.push(u64::from_le_bytes(buf[..g.len].try_into().unwrap()));
            }
            while let Some(g) = near.recv(now, &mut buf, 0) {
                back.push(u64::from_le_bytes(buf[..g.len].try_into().unwrap()));
            }
        }
        let kept: Vec<u64> = (0..300).step_by(10).filter(|t| !(100..150).contains(t)).collect();
        assert_eq!((out, back), (kept.clone(), kept));
    }

    #[test]
    fn a_rehomed_mem_link_talks_from_its_new_address() {
        let net = MemNet::new();
        let (a, b, c) = (MemNet::addr(1), MemNet::addr(2), MemNet::addr(3));
        let (mut one, mut two) = (net.link(a), net.link(b));
        let mut buf = [0u8; RECV_BUF];
        one.send(0, b, b"lost");
        net.rehome(b, c);
        assert_eq!(two.local_addr(), Some(c));
        assert!(two.recv(0, &mut buf, 0).is_none(), "what was on its way to the old address is gone");
        one.send(0, b, b"old");
        one.send(0, c, b"new");
        let g = two.recv(0, &mut buf, 0).unwrap();
        assert_eq!((&buf[..g.len], g.from), (&b"new"[..], a));
        assert!(two.recv(0, &mut buf, 0).is_none());
        two.send(0, a, b"hi");
        assert_eq!(one.recv(0, &mut buf, 0).map(|g| g.from), Some(c));
        drop(two);
        one.send(0, c, b"gone");
        assert!(net.link(c).recv(0, &mut buf, 0).is_none());
    }

    #[test]
    fn a_dropped_mem_link_is_off_the_network() {
        let net = MemNet::new();
        let (mut a, b) = (net.link(MemNet::addr(1)), net.link(MemNet::addr(2)));
        assert_eq!(b.local_addr(), Some(MemNet::addr(2)));
        drop(b);
        a.send(0, MemNet::addr(2), b"x");
        let mut b = net.link(MemNet::addr(2));
        assert!(b.recv(0, &mut [0u8; 8], 0).is_none());
    }

    fn until<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let t0 = Instant::now();
        loop {
            let got = f();
            if got.is_some() || t0.elapsed() > Duration::from_secs(5) {
                return got;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn udp_links_talk_on_loopback() {
        // a: the server's kind, read by its owner; b: a game's, read by its thread
        let mut a = UdpLink::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let to = a.local_addr().unwrap();
        let mut b = UdpLink::for_server(to).unwrap();
        let mut buf = [0u8; RECV_BUF];
        assert!(a.recv(0, &mut buf, 0).is_none());
        assert!(a.recv(0, &mut buf, 20).is_none(), "a wait that times out");
        b.send(0, to, b"hello");
        let g = a.recv(0, &mut buf, 2000).expect("a datagram within the wait");
        assert_eq!((&buf[..g.len], g.age_ms), (&b"hello"[..], 0.0));
        assert!(a.recv(0, &mut buf, 0).is_none(), "back to not waiting");
        // b is bound to 0.0.0.0: answer to its port on loopback; it is read 40 ms late and knows it
        a.send(0, SocketAddr::from((Ipv4Addr::LOCALHOST, g.from.port())), b"hi");
        std::thread::sleep(Duration::from_millis(40));
        let g = until(|| b.recv(0, &mut buf, 0)).expect("the reader thread's datagram");
        assert!(g.len == 2 && (30.0..2000.0).contains(&g.age_ms), "{}", g.age_ms);
    }
}
