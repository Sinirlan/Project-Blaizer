//! The saved servers' status without joining (#621 phase 2, our design): the Multi page sends a status query
//! (`transport::query`) to every saved server and lists what came back: the dot, the ping and the server's own name.
//!
//! - A server answers with `Info` (name, counts, its protocol and version hash); a server of before the query answers
//!   the query as a Connect of another protocol, with `Reject`: it is up, it has a ping, its name is not known (`Old`).
//!   Nothing at all within `TRIES` tries and `GIVE_UP_MS` is `Silent`, and so is a name that does not resolve.
//! - The names are looked up on threads (one each, a lookup can wait); one socket per address family, each a
//!   stamped `UdpLink`, so a ping is the real round trip however rarely the game polls.
//! - An `Info` is matched by its nonce (one per try, from the OS's random source), a `Reject` by its sender address.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::lan::version_hash;
use crate::proto::{DEFAULT_PORT, PROTO};
use crate::transport::{self, Datagram, Link, UdpLink, RECV_BUF};
use crate::wire::Rng;

/// Queries sent to one server at most, this far apart.
pub const TRIES: usize = 3;
pub const RETRY_MS: u64 = 1000;
/// After the last try, an answer is waited for this long.
pub const GIVE_UP_MS: u64 = 1500;

/// `host[:port]` to an address; the port defaults to `DEFAULT_PORT`. A name lookup can wait: call it on a thread.
pub fn resolve(text: &str) -> Result<SocketAddr, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("no address".to_owned());
    }
    let full = if text.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { text.to_owned() } else { format!("{text}:{DEFAULT_PORT}") };
    full.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or_else(|| "no address".to_owned())
}

/// What a saved server said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// a server that knows the query
    Info { name: String, ping_ms: u32, sessions: u16, players: u16, weekly: bool, compatible: bool },
    /// a server of before the query: up, nothing more
    Old { ping_ms: u32 },
    /// no answer, or no address
    Silent,
}

struct Target {
    text: String,
    addr: Option<SocketAddr>,
    /// the tries sent: nonce, time
    sent: Vec<(u64, u64)>,
    done: bool,
}

/// One round of asking: every target is asked until it answers or `GIVE_UP_MS` after its last try.
pub struct Probe {
    targets: Vec<Target>,
    lookups: Option<Receiver<(usize, Result<SocketAddr, String>)>>,
    /// the IPv4 and the IPv6 socket, made when a target of that family needs one
    links: [Option<UdpLink>; 2],
    rng: Rng,
}

impl Probe {
    /// Ask the servers at these address texts (`host[:port]`); the names are looked up on threads.
    pub fn new(texts: Vec<String>) -> Probe {
        let (tx, rx) = channel();
        for (i, text) in texts.iter().enumerate() {
            let (tx, text) = (tx.clone(), text.clone());
            std::thread::spawn(move || {
                let _ = tx.send((i, resolve(&text)));
            });
        }
        let targets = texts.into_iter().map(|text| Target { text, addr: None, sent: Vec::new(), done: false }).collect();
        Probe { targets, lookups: Some(rx), links: [None, None], rng: Rng::from_os() }
    }

    /// Ask these addresses, already looked up (tests).
    pub fn with_addrs(addrs: Vec<(String, SocketAddr)>) -> Probe {
        let targets = addrs.into_iter().map(|(text, a)| Target { text, addr: Some(a), sent: Vec::new(), done: false }).collect();
        Probe { targets, lookups: None, links: [None, None], rng: Rng::from_os() }
    }

    /// Some target is still being asked (or looked up).
    pub fn pending(&self) -> bool {
        self.targets.iter().any(|t| !t.done)
    }

    /// Take the lookups and the answers that came, send the tries that are due. Never blocks. Returns the targets that
    /// settled in this call, by their address text.
    pub fn poll(&mut self, now_ms: u64) -> Vec<(String, Heard)> {
        let mut out = Vec::new();
        self.lookups(&mut out);
        self.answers(now_ms, &mut out);
        for i in 0..self.targets.len() {
            let t = &self.targets[i];
            let Some(addr) = t.addr.filter(|_| !t.done) else { continue };
            let last = t.sent.last().map(|s| s.1);
            if t.sent.len() >= TRIES {
                if last.is_some_and(|l| now_ms.saturating_sub(l) >= GIVE_UP_MS) {
                    self.settle(i, Heard::Silent, &mut out);
                }
                continue;
            }
            if last.is_some_and(|l| now_ms.saturating_sub(l) < RETRY_MS) {
                continue;
            }
            let nonce = self.rng.next_u64();
            let Some(link) = self.link(addr) else {
                self.settle(i, Heard::Silent, &mut out);
                continue;
            };
            link.send(now_ms, addr, &transport::query(nonce));
            self.targets[i].sent.push((nonce, now_ms));
        }
        out
    }

    fn settle(&mut self, i: usize, heard: Heard, out: &mut Vec<(String, Heard)>) {
        let t = &mut self.targets[i];
        if !t.done {
            t.done = true;
            out.push((t.text.clone(), heard));
        }
    }

    fn lookups(&mut self, out: &mut Vec<(String, Heard)>) {
        let Some(rx) = &self.lookups else { return };
        let mut got = Vec::new();
        let gone = loop {
            match rx.try_recv() {
                Ok(r) => got.push(r),
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        for (i, r) in got {
            match r {
                Ok(a) => self.targets[i].addr = Some(a),
                Err(_) => self.settle(i, Heard::Silent, out),
            }
        }
        if gone {
            // every lookup has answered: a target without an address has none
            self.lookups = None;
            for i in 0..self.targets.len() {
                if self.targets[i].addr.is_none() {
                    self.settle(i, Heard::Silent, out);
                }
            }
        }
    }

    /// The socket for `addr`'s family, made the first time; None if it cannot be.
    fn link(&mut self, addr: SocketAddr) -> Option<&mut UdpLink> {
        let slot = &mut self.links[usize::from(addr.is_ipv6())];
        if slot.is_none() {
            *slot = UdpLink::for_server(addr).ok();
        }
        slot.as_mut()
    }

    fn answers(&mut self, now_ms: u64, out: &mut Vec<(String, Heard)>) {
        let mut buf = [0u8; RECV_BUF];
        let mut got = Vec::new();
        for link in self.links.iter_mut().flatten() {
            while let Some(g) = link.recv(now_ms, &mut buf, 0) {
                if let Ok(d) = transport::parse(&buf[..g.len]) {
                    got.push((g.from, g.age_ms, owned(d)));
                }
            }
        }
        let ping = |sent: u64, age: f64| (now_ms.saturating_sub(sent) as f64 - age).max(0.0).round() as u32;
        for (from, age, d) in got {
            let heard = match d {
                Some(Datagram::Info(info)) => self.targets.iter().position(|t| !t.done && t.sent.iter().any(|s| s.0 == info.nonce)).map(|i| {
                    let sent = self.targets[i].sent.iter().find(|s| s.0 == info.nonce).map_or(now_ms, |s| s.1);
                    let compatible = info.proto == PROTO && info.version_hash == version_hash(motor_version::DISPLAY);
                    (i, Heard::Info { name: info.name, ping_ms: ping(sent, age), sessions: info.sessions, players: info.players, weekly: info.weekly, compatible })
                }),
                // APPROX: measured from the latest try (a Reject carries no nonce)
                Some(Datagram::Reject { .. }) => self.targets.iter().position(|t| !t.done && t.addr == Some(from) && !t.sent.is_empty()).map(|i| (i, Heard::Old { ping_ms: ping(self.targets[i].sent.last().map_or(now_ms, |s| s.1), age) })),
                _ => None,
            };
            if let Some((i, h)) = heard {
                self.settle(i, h, out);
            }
        }
    }
}

/// The kinds a probe takes, without the borrow of the buffer.
fn owned(d: Datagram<'_>) -> Option<Datagram<'static>> {
    match d {
        Datagram::Info(i) => Some(Datagram::Info(i)),
        Datagram::Reject { reason } => Some(Datagram::Reject { reason }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Reason;
    use crate::server::{spawn, ServerConfig};
    use std::net::{Ipv4Addr, UdpSocket};
    use std::time::{Duration, Instant};

    /// Poll in real time until every target settled (at most 5 s).
    fn settle(p: &mut Probe) -> Vec<(String, Heard)> {
        let t0 = Instant::now();
        let mut all = Vec::new();
        while p.pending() && t0.elapsed() < Duration::from_secs(5) {
            all.extend(p.poll(t0.elapsed().as_millis() as u64));
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn a_server_answers_with_its_name_and_counts_without_a_connection() {
        let cfg = ServerConfig { name: "Probe test".into(), ..Default::default() };
        let mut h = spawn((Ipv4Addr::LOCALHOST, 0).into(), cfg, |_| {}).unwrap();
        let mut p = Probe::with_addrs(vec![("here".into(), h.addr())]);
        let got = settle(&mut p);
        let [(text, Heard::Info { name, ping_ms, sessions, players, weekly, compatible })] = &got[..] else { panic!("{got:?}") };
        assert_eq!((text.as_str(), name.as_str(), *sessions, *players, *weekly, *compatible), ("here", "Probe test", 0, 0, false, true));
        assert!(*ping_ms < 1000, "{ping_ms}");
        let snap = h.snapshot();
        assert!(snap.players.is_empty());
        assert_eq!(snap.counters.queries, 1);
        assert_eq!(snap.counters.connects, 0);
        h.stop();
    }

    #[test]
    fn a_server_of_before_the_query_is_up_without_a_name() {
        // what every older server does with a Connect of another protocol
        let old = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        old.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let at = old.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; RECV_BUF];
            let (n, from) = old.recv_from(&mut buf).unwrap();
            assert!(matches!(transport::parse(&buf[..n]), Ok(Datagram::Query { .. })));
            old.send_to(&transport::reject(Reason::Proto as u8), from).unwrap();
        });
        let mut p = Probe::with_addrs(vec![("old".into(), at)]);
        let got = settle(&mut p);
        t.join().unwrap();
        assert!(matches!(&got[..], [(t, Heard::Old { ping_ms })] if t == "old" && *ping_ms < 1000), "{got:?}");
    }

    #[test]
    fn silence_is_given_up_after_the_last_try() {
        let mute = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = mute.local_addr().unwrap();
        let mut p = Probe::with_addrs(vec![("mute".into(), at)]);
        let last = (TRIES as u64 - 1) * RETRY_MS;
        for now in (0..last + GIVE_UP_MS).step_by(100) {
            assert!(p.poll(now).is_empty(), "settled early at {now}");
        }
        assert_eq!(p.poll(last + GIVE_UP_MS), vec![("mute".to_owned(), Heard::Silent)]);
        assert!(!p.pending());
        // the tries all went out
        mute.set_nonblocking(true).unwrap();
        let mut buf = [0u8; RECV_BUF];
        let mut tries = 0;
        while let Ok((n, _)) = mute.recv_from(&mut buf) {
            assert_eq!(n, transport::QUERY_BYTES);
            tries += 1;
        }
        assert_eq!(tries, TRIES);
    }

    #[test]
    fn no_address_is_silent_at_once() {
        let mut p = Probe::new(vec![" ".into()]);
        assert_eq!(settle(&mut p), vec![(" ".to_owned(), Heard::Silent)]);
        assert_eq!(resolve("127.0.0.1"), Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT))));
        assert_eq!(resolve(" 127.0.0.1:16100 "), Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, 16100))));
    }
}
