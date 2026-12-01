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
