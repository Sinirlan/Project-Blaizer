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
