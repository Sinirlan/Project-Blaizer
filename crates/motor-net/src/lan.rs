//! LAN discovery of "Host on this PC" games (#411, our design; nothing of the original's DirectPlay enumeration).
//!
//! A game on the Multi page broadcasts a small probe once a second to UDP `DISCOVERY_PORT`. A game that hosts
//! (`ServerHandle::answer_lan`) answers from that port with its server's name, its game port and up to
//! `REPLY_SESSIONS` sessions. The searching game lists them and connects to the game port as to any server.
//!
//! - **No amplification:** a probe is exactly `PROBE_BYTES` long and a reply is never longer than the probe that
//!   asked (`reply` checks it; the worst case is a test). Per address and in all, the answers are rate-limited.
//! - **Stable head:** magic, protocol number and nonce come first in both, and the reply's host id, game port,
//!   version hash and name follow in every protocol version; a game of another protocol is listed as incompatible
//!   with its name and no sessions.
//! - IPv4 only: the probe goes to 255.255.255.255, to the /24 broadcast of this PC's address (APPROX: std has no
//!   netmask, and a home network is a /24) and to 127.0.0.1 (a host on this PC).

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

use crate::limit::{AddrLimits, Bucket, Rate};
use crate::proto::{SessionEntry, MAX_PLAYERS, PROTO, SERVER_NAME_CHARS};
use crate::server::Snapshot;
use crate::wire::{Reader, Res, Writer};

/// The fixed port hosts listen on for probes (the game port is `NetPort`, 16000 by default).
pub const DISCOVERY_PORT: u16 = 16010;
/// A probe is exactly this long; a reply fits in it.
pub const PROBE_BYTES: usize = 512;
/// Sessions a reply names; `more` counts the rest.
pub const REPLY_SESSIONS: usize = 3;
/// A search probes this often.
pub const PROBE_EVERY_MS: u64 = 1000;
/// A host not heard from for this long leaves the list.
pub const FORGET_MS: u64 = 3500;
/// Answers to one address (by `limit::addr_key`) and to everybody.
pub const PER_ADDR: Rate = Rate::new(5.0, 10.0);
pub const IN_ALL: Rate = Rate::new(100.0, 100.0);

const PROBE_MAGIC: [u8; 4] = *b"MHLQ";
const REPLY_MAGIC: [u8; 4] = *b"MHLA";

/// FNV-1a of a version text: a reply carries the host's, the search compares it with its own.
pub fn version_hash(v: &str) -> u32 {
    v.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// The probe of a search with this nonce.
pub fn probe(nonce: u64) -> Vec<u8> {
    let mut w = Writer::new();
    w.bytes(&PROBE_MAGIC).u8(PROTO).u64(nonce);
    w.buf.resize(PROBE_BYTES, 0);
    w.buf
}

/// The nonce of a probe; None for anything that is not one (wrong length or magic). The protocol number is not
/// checked: a host answers every version, so a game of another one sees it as incompatible.
pub fn parse_probe(b: &[u8]) -> Option<u64> {
    if b.len() != PROBE_BYTES || b[..4] != PROBE_MAGIC {
        return None;
    }
    let mut r = Reader::new(&b[5..]);
    r.u64().ok()
}

/// What a host says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub proto: u8,
    pub nonce: u64,
    /// random per server start: one host heard on two addresses is one host
    pub host_id: u64,
    pub game_port: u16,
    pub version_hash: u32,
    pub name: String,
    pub sessions: Vec<SessionEntry>,
    /// sessions beyond `sessions`
    pub more: u8,
}

/// The reply bytes, at most `limit` long (the probe's length): sessions that do not fit become `more`.
pub fn reply(r: &Reply, limit: usize) -> Option<Vec<u8>> {
    let mut w = Writer::new();
    w.bytes(&REPLY_MAGIC).u8(r.proto).u64(r.nonce).u64(r.host_id).u16(r.game_port).u32(r.version_hash).str(&r.name, SERVER_NAME_CHARS);
    let mut tail = Writer::new();
    let mut n = 0;
    for s in r.sessions.iter().take(REPLY_SESSIONS) {
        let mut one = Writer::new();
        s.write(&mut one);
        if w.buf.len() + 2 + tail.buf.len() + one.buf.len() > limit {
            break;
        }
        tail.bytes(&one.buf);
        n += 1;
    }
    let more = ((r.sessions.len() - n).min(usize::from(u8::MAX)) as u8).saturating_add(r.more);
    w.u8(n as u8).u8(more).bytes(&tail.buf);
    (w.buf.len() <= limit).then_some(w.buf)
}

/// A reply; its sessions only when it is of our protocol.
pub fn parse_reply(b: &[u8]) -> Res<Reply> {
    let mut r = Reader::new(b);
    if r.array::<4>()? != REPLY_MAGIC {
        return Err(crate::wire::Bad);
    }
    let (proto, nonce, host_id, game_port, version_hash) = (r.u8()?, r.u64()?, r.u64()?, r.u16()?, r.u32()?);
    let name = r.str(SERVER_NAME_CHARS)?;
    let mut sessions = Vec::new();
    let mut more = 0;
    if proto == PROTO {
        let n = usize::from(r.u8()?);
        more = r.u8()?;
        if n > REPLY_SESSIONS {
            return Err(crate::wire::Bad);
        }
        for _ in 0..n {
            sessions.push(SessionEntry::read(&mut r)?);
        }
        r.end()?;
    }
    Ok(Reply { proto, nonce, host_id, game_port, version_hash, name, sessions, more })
}

/// The answering half, without a socket: which probe gets which bytes back.
pub struct Responder {
    pub host_id: u64,
    pub game_port: u16,
    addrs: AddrLimits,
    all: Option<Bucket>,
}

impl Responder {
    pub fn new(host_id: u64, game_port: u16) -> Responder {
        Responder { host_id, game_port, addrs: AddrLimits::default(), all: None }
    }

    /// The answer to a datagram from `from`, if it is a probe and the limits let it through.
    pub fn answer(&mut self, now_ms: u64, from: SocketAddr, b: &[u8], snap: &Snapshot) -> Option<Vec<u8>> {
        let nonce = parse_probe(b)?;
        if !self.addrs.take(now_ms, from.ip(), PER_ADDR) || !self.all.get_or_insert_with(|| Bucket::full(IN_ALL, now_ms)).take(now_ms, IN_ALL) {
            return None;
        }
        let sessions: Vec<SessionEntry> = snap
            .sessions
            .iter()
            .map(|s| SessionEntry { id: s.id, name: s.name.clone(), track: s.track, laps: s.laps, players: s.members.len() as u8, max_players: MAX_PLAYERS as u8, locked: s.locked, phase: s.phase })
            .collect();
        let r = Reply { proto: PROTO, nonce, host_id: self.host_id, game_port: self.game_port, version_hash: version_hash(&snap.version), name: snap.name.clone(), sessions, more: 0 };
        reply(&r, b.len())
    }
}

/// This PC's address on its network: the interface a UDP socket would leave by (nothing is sent).
pub fn local_ip() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

/// A game found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanHost {
    /// where to connect: the reply's sender with the game port
    pub addr: SocketAddr,
    pub host_id: u64,
    pub name: String,
    /// same protocol and same game version: it can be joined
    pub compatible: bool,
    pub sessions: Vec<SessionEntry>,
    pub more: u8,
    pub seen_ms: u64,
}

/// The searching half: one socket, a probe a second, the hosts that answered.
pub struct Search {
    sock: UdpSocket,
    nonce: u64,
    targets: Vec<SocketAddr>,
    next_probe_ms: u64,
    hosts: Vec<LanHost>,
}

impl Search {
    /// Search the network for hosts on `port` (`DISCOVERY_PORT`).
    pub fn new(port: u16) -> io::Result<Search> {
        let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, port))];
        if let Some(ip) = local_ip() {
            let [a, b, c, _] = ip.octets();
            targets.push(SocketAddr::from((Ipv4Addr::new(a, b, c, 255), port)));
        }
        targets.push(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        Search::with_targets(targets)
    }

    /// Probe exactly these addresses (tests).
    pub fn with_targets(targets: Vec<SocketAddr>) -> io::Result<Search> {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        sock.set_broadcast(true)?;
        sock.set_nonblocking(true)?;
        let nonce = crate::wire::Rng::from_os().next_u64();
        Ok(Search { sock, nonce, targets, next_probe_ms: 0, hosts: Vec::new() })
    }

    /// Probe when it is time, take the replies that came, forget the silent hosts. Never blocks.
    pub fn poll(&mut self, now_ms: u64) -> &[LanHost] {
        if now_ms >= self.next_probe_ms {
            let p = probe(self.nonce);
            for t in &self.targets {
                // an address that cannot be reached (no network, no broadcast route) is no error for the search
                let _ = self.sock.send_to(&p, t);
            }
            self.next_probe_ms = now_ms + PROBE_EVERY_MS;
        }
        let mut buf = [0u8; PROBE_BYTES + 64];
        while let Ok((n, from)) = self.sock.recv_from(&mut buf) {
            if let Ok(r) = parse_reply(&buf[..n]) {
                if r.nonce == self.nonce {
                    self.take(now_ms, from, r);
                }
            }
        }
        self.hosts.retain(|h| now_ms.saturating_sub(h.seen_ms) < FORGET_MS);
        &self.hosts
    }

    /// The hosts as the last `poll` left them.
    pub fn hosts(&self) -> &[LanHost] {
        &self.hosts
    }

    fn take(&mut self, now_ms: u64, from: SocketAddr, r: Reply) {
        let IpAddr::V4(ip) = from.ip() else { return };
        let addr = SocketAddr::V4(SocketAddrV4::new(ip, r.game_port));
        let compatible = r.proto == PROTO && r.version_hash == version_hash(motor_version::DISPLAY);
        let host = LanHost { addr, host_id: r.host_id, name: r.name, compatible, sessions: r.sessions, more: r.more, seen_ms: now_ms };
        match self.hosts.iter_mut().find(|h| h.host_id == host.host_id) {
            Some(h) => {
                // heard on loopback and on its network address: the network address is what others see
                let keep = if ip.is_loopback() && !h.addr.ip().is_loopback() { h.addr } else { host.addr };
                *h = LanHost { addr: keep, ..host };
            }
            None => {
                self.hosts.push(host);
                self.hosts.sort_by(|a, b| a.name.cmp(&b.name).then(a.host_id.cmp(&b.host_id)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Phase, SESSION_NAME_CHARS};
    use crate::server::{MemberInfo, SessionInfo};

    fn entry(id: u16, name: &str) -> SessionEntry {
        SessionEntry { id, name: name.into(), track: 2, laps: 3, players: 1, max_players: 8, locked: id.is_multiple_of(2), phase: Phase::Lobby }
    }

    fn snapshot(n: u16, name: &str, session_name: &str) -> Snapshot {
        let member = MemberInfo { id: 1, name: "a".into(), car: 1, ready: false, ping_ms: 0, slot: None, loaded: false, lap: 0, keys: 0, laps_done: 0, best_lap_ms: 0, finished_ms: None };
        let sessions = (1..=n)
            .map(|id| SessionInfo { id, name: session_name.into(), locked: false, track: 3, laps: 5, min_players: 2, owner: 1, phase: Phase::Lobby, start_at: None, go_ms: None, races: 0, members: vec![member.clone()], record: false })
            .collect();
        Snapshot { name: name.into(), version: motor_version::DISPLAY.into(), sessions, ..Default::default() }
    }

    #[test]
    fn probe_and_reply_round_trip() {
        let p = probe(77);
        assert_eq!(p.len(), PROBE_BYTES);
        assert_eq!(parse_probe(&p), Some(77));
        let r = Reply { proto: PROTO, nonce: 77, host_id: 9, game_port: 16000, version_hash: 5, name: "Sin's game".into(), sessions: vec![entry(1, "a"), entry(2, "b")], more: 0 };
        let b = reply(&r, PROBE_BYTES).unwrap();
        assert_eq!(parse_reply(&b), Ok(r));
    }

    #[test]
    fn a_reply_is_never_longer_than_its_probe() {
        // the longest names in 4-byte characters, more sessions than a reply holds
        let wide = "𝕎".repeat(SESSION_NAME_CHARS);
        let snap = snapshot(10, &"𝕎".repeat(SERVER_NAME_CHARS), &wide);
        let mut resp = Responder::new(1, 16000);
        let b = resp.answer(0, "10.0.0.2:5000".parse().unwrap(), &probe(3), &snap).unwrap();
        assert!(b.len() <= PROBE_BYTES, "{} bytes", b.len());
        let r = parse_reply(&b).unwrap();
        assert_eq!(r.sessions.len(), REPLY_SESSIONS);
        assert_eq!(usize::from(r.more), 10 - REPLY_SESSIONS);
        assert_eq!(r.sessions[0].players, 1);
        // a tight limit drops sessions into `more`, never past the limit
        let full = Reply { proto: PROTO, nonce: 1, host_id: 1, game_port: 1, version_hash: 1, name: "x".into(), sessions: vec![entry(1, &wide); 3], more: 0 };
        let small = reply(&full, 150).unwrap();
        assert!(small.len() <= 150);
        assert_eq!(parse_reply(&small).unwrap().more, 2);
    }

    #[test]
    fn only_a_whole_probe_is_answered() {
        let snap = snapshot(1, "h", "s");
        let mut resp = Responder::new(1, 16000);
        let from: SocketAddr = "10.0.0.2:5000".parse().unwrap();
        let p = probe(1);
        assert!(resp.answer(0, from, &p[..PROBE_BYTES - 1], &snap).is_none(), "short");
        let mut long = p.clone();
        long.push(0);
        assert!(resp.answer(0, from, &long, &snap).is_none(), "long");
        let mut bad = p.clone();
        bad[0] = b'X';
        assert!(resp.answer(0, from, &bad, &snap).is_none(), "magic");
        // another protocol is answered (the head is stable), so that game can say "other version"
        let mut other = p.clone();
        other[4] = PROTO.wrapping_add(1);
        let r = parse_reply(&resp.answer(0, from, &other, &snap).unwrap()).unwrap();
        assert_eq!(r.name, "h");
    }

    #[test]
    fn answers_are_rate_limited() {
        let snap = snapshot(1, "h", "s");
        let mut resp = Responder::new(1, 16000);
        let a: SocketAddr = "10.0.0.2:5000".parse().unwrap();
        let answered = (0..50).filter(|_| resp.answer(0, a, &probe(1), &snap).is_some()).count();
        assert_eq!(answered, PER_ADDR.burst as usize);
        // a second later the address has 5 more
        let later = (0..50).filter(|_| resp.answer(1000, a, &probe(1), &snap).is_some()).count();
        assert_eq!(later, PER_ADDR.per_s as usize);
        // every address together: at most the global burst
        let mut resp = Responder::new(1, 16000);
        let all = (0..500u32).filter(|i| resp.answer(5000, SocketAddr::from((Ipv4Addr::from(0x0a00_0000 + i), 1)), &probe(1), &snap).is_some()).count();
        assert_eq!(all, IN_ALL.burst as usize);
    }

    #[test]
    fn a_hosted_server_is_found_on_loopback_and_forgotten_after_it_stops() {
        let cfg = crate::server::ServerConfig { name: "LAN test".into(), ..Default::default() };
        let mut h = crate::server::spawn((Ipv4Addr::LOCALHOST, 0).into(), cfg, |_| {}).unwrap();
        let port = h.answer_lan(0).unwrap();
        let mut s = Search::with_targets(vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]).unwrap();
        let start = std::time::Instant::now();
        let ms = || start.elapsed().as_millis() as u64;
        let mut found = None;
        while ms() < 3000 && found.is_none() {
            found = s.poll(ms()).first().cloned();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let host = found.expect("the host answers");
        assert_eq!(host.name, "LAN test");
        assert_eq!(host.addr.port(), h.addr().port());
        assert!(host.compatible);
        assert!(host.sessions.is_empty());
        h.stop();
        // nothing answers any more: the host is gone after FORGET_MS
        let gone = ms() + FORGET_MS + 200;
        assert!(s.poll(gone).is_empty());
    }
}
