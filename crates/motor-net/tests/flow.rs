//! The whole of `motor-net` together (#7): a server, fake players and the protocol between them, in virtual time on
//! the in-memory network (instant, repeatable), and once on real sockets.

use std::time::{Duration, Instant};

use motor_net::client::{Client, Event, Identity};
use motor_net::daily::calendar::Day;
use motor_net::archive;
use motor_net::daily::{store, DailyCfg};
use motor_net::fake::{DailyPlan, FakePlan, FakeRacer, FakeStage};
use motor_net::limit::{Limits, Rate};
use motor_net::proto::*;
use motor_net::server::{spawn, Admin, PlayerFiles, Server, ServerConfig};
use motor_net::session::Timing;
use motor_net::transport::{self, Conditioner, Datagram, Link, LinkOptions, MemNet, RECV_BUF};
use motor_net::upload;
use motor_net::wire::Rng;

/// A server at node 0 and fake players at nodes 1.., all on one clock.
struct World {
    net: MemNet,
    server: Server,
    racers: Vec<FakeRacer>,
    now: u64,
    /// UTC (ms since 1970) at `now` = 0, for the weekly challenge (#578); 0 = the server is not told the time
    utc: u64,
}

fn cfg() -> ServerConfig {
    // the fake players lap in 3 s; `implausible_times_are_not_taken` has the floor
    ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { min_lap_ms: 0, ..Timing::default() }, ..Default::default() }
}

/// The test asks for sessions faster than a player would.
fn many_joins() -> Limits {
    Limits { joins: Rate::new(100.0, 100.0), ..Limits::default() }
}

fn who(name: &str) -> Identity {
    Identity { version: "test".into(), ..Identity::new(name, [9, 8, 7]) }
}

impl World {
    fn new(cfg: ServerConfig) -> World {
        let net = MemNet::new();
        let server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        World { net, server, racers: Vec::new(), now: 1000, utc: 0 }
    }

    /// A client at node `n`.
    fn client(&self, n: u16, id: Identity, opt: LinkOptions) -> Client {
        let link: Box<dyn Link> = Box::new(self.net.link(MemNet::addr(n)));
        let link = if opt.is_clean() { link } else { Box::new(Conditioner::new(link, opt)) };
        Client::with_link(link, MemNet::addr(0), id)
    }

    /// A fake player "P<n>" at the next node.
    fn add(&mut self, plan: FakePlan, opt: LinkOptions) -> usize {
        let n = self.racers.len() as u16 + 1;
        let client = self.client(n, who(&format!("P{n}")), opt);
        self.racers.push(FakeRacer::new(client, plan));
        self.racers.len() - 1
    }

    /// A fake player with its own identity at the next node.
    fn add_as(&mut self, id: Identity, plan: FakePlan) -> usize {
        let n = self.racers.len() as u16 + 1;
        let client = self.client(n, id, LinkOptions::default());
        self.racers.push(FakeRacer::new(client, plan));
        self.racers.len() - 1
    }

    /// 4 ms pass: the server and every fake player take a step.
    fn step(&mut self) {
        self.now += 4;
        if self.utc > 0 {
            self.server.set_unix_ms(self.utc + self.now);
        }
        self.server.step(self.now);
        for r in &mut self.racers {
            r.step(self.now);
        }
    }

    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.step();
        }
    }

    fn run_until(&mut self, max_ms: u64, done: impl Fn(&World) -> bool) -> bool {
        let end = self.now + max_ms;
        while self.now < end && !done(self) {
            self.step();
        }
        done(self)
    }

    /// Step the world and a client of the test's own for `ms`; what the client was told.
    fn pump(&mut self, c: &mut Client, ms: u64) -> Vec<Event> {
        let end = self.now + ms;
        let mut events = Vec::new();
        while self.now < end {
            self.step();
            events.extend(c.poll(self.now));
        }
        events
    }

    fn stages(&self) -> Vec<FakeStage> {
        self.racers.iter().map(|r| r.stage).collect()
    }

    fn log(&mut self) -> String {
        self.server.drain_log().iter().map(|l| format!("{}\n", l.text)).collect()
    }
}

/// Player `i` of `n`: the first opens "night" for all of them; each a bit slower than the one before.
fn plan(i: usize, n: usize) -> FakePlan {
    FakePlan { create: i == 0, session: "night".into(), min_players: n as u8, car: 1 + i as u8, lap_ms: 3000 + 100 * i as u32, ..Default::default() }
}

fn msgs(events: &[Event]) -> Vec<ServerMsg> {
    events.iter().filter_map(|e| if let Event::Msg(m) = e { Some(m.clone()) } else { None }).collect()
}

/// The messages that are not rooms or seat tokens.
fn said(events: &[Event]) -> Vec<ServerMsg> {
    msgs(events).into_iter().filter(|m| !matches!(m, ServerMsg::Room(_) | ServerMsg::Seat { .. })).collect()
}

/// Everybody got the same results, in the order of the lap times, with the times the cars reported.
fn check_results(w: &World, n: usize) {
    let rows = w.racers[0].results.clone().expect("results");
    assert_eq!(rows.len(), n);
    for (i, r) in w.racers.iter().enumerate() {
        assert_eq!(r.stage, FakeStage::Done, "P{}", i + 1);
        assert_eq!(r.results.as_ref(), Some(&rows), "P{} got other results", i + 1);
        let lap = 3000 + 100 * i as u32;
        let row = &rows[i];
        assert_eq!((row.player, row.slot, row.name.as_str(), row.car), (r.player.unwrap(), r.slot.unwrap(), format!("P{}", i + 1).as_str(), 1 + i as u8));
        assert_eq!((row.outcome, row.ms, row.laps, row.best_lap_ms), (Outcome::Finished, 3 * lap, 3, lap));
        // the same grid and the same start for everybody
        assert_eq!((&r.grid, r.go_ms), (&w.racers[0].grid, w.racers[0].go_ms));
        assert_eq!((r.laps_seen.len(), r.finishes_seen.len(), r.outs_seen.len()), (3 * n, n, 0));
    }
    let mut slots: Vec<u8> = rows.iter().map(|r| r.slot).collect();
    slots.sort_unstable();
    assert_eq!(slots, (0..n as u8).collect::<Vec<_>>());
}

#[test]
fn eight_players_race_from_lobby_to_results() {
    let mut w = World::new(cfg());
    for i in 0..8 {
        w.add(plan(i, 8), LinkOptions::default());
    }
    // lobby: connect, open / find the session, ready, the 5 s to the start, loading, StartAt
    assert!(w.run_until(30_000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Driving)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert!(go > w.now + 12_000 && go <= w.now + 13_000, "GO is the start lead away: {} at {}", go, w.now);
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.sessions.len(), snap.sessions[0].phase, snap.sessions[0].go_ms), (1, Phase::Countdown, Some(go)));
    assert_eq!(snap.sessions[0].members.iter().filter(|m| m.slot.is_some() && m.loaded).count(), 8);
    // every game has the server's clock (here the same as its own) to a few ms
    assert!(w.run_until(20_000, |w| w.now >= go));
    for r in &w.racers {
        let err = r.race_clock(w.now).unwrap() - (w.now - go) as f64;
        assert!(err.abs() <= 3.0, "race clock off by {err} ms");
        assert_eq!(r.client.room().map(|room| room.phase), Some(Phase::Racing));
    }
    // five seconds of racing: what a player downloads, and that every other car's states keep coming
    let before: Vec<_> = w.racers.iter().map(|r| (r.client.stats(), r.states_seen)).collect();
    w.run(5000);
    for (i, r) in w.racers.iter().enumerate() {
        let (stats, seen) = before[i];
        let bytes_per_s = (r.client.stats().bytes_in - stats.bytes_in) / 5;
        assert!((12_000..20_000).contains(&bytes_per_s), "{bytes_per_s} B/s down");
        // the race's 8 slots (8 and 9 are a weekly run's ghosts)
        for (slot, was) in seen.iter().enumerate().take(MAX_PLAYERS) {
            let got = r.states_seen[slot] - was;
            if Some(slot as u8) == r.slot {
                assert_eq!(got, 0, "no echo of the own car");
            } else {
                // the fake sends every 33 ms, which is 36 at this test's 4 ms steps
                assert!((130..=155).contains(&got), "{got} states of slot {slot} in 5 s at about 30 Hz");
                assert!(r.newest_clock[slot] > (w.now - go) as f64 - 80.0, "slot {slot} is stale");
            }
        }
    }
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_results(&w, 8);
    // the race took as long as the slowest car, not the finish timeout
    assert!(w.now < go + 3 * 3700 + 500, "ended {} ms after GO", w.now - go);
    w.run(200);
    let snap = w.server.snapshot(w.now);
    let c = snap.counters;
    assert_eq!((c.connects, c.sessions_created, c.races_started, c.races_finished), (8, 1, 1, 1));
    assert_eq!((c.bad_datagrams, c.refused, c.timeouts, c.resends), (0, 0, 0, 0), "a clean link");
    assert!(c.states_relayed > 8 * 7 * 500);
    let s = &snap.sessions[0];
    assert_eq!((s.phase, s.races, s.members.len()), (Phase::Lobby, 1, 8));
    assert!(s.members.iter().all(|m| !m.ready && m.slot.is_none()));
    assert!(snap.players.iter().all(|p| p.session == Some(s.id) && p.ping_ms <= 8 && p.idle_ms <= 1100));
    let text = snap.to_string();
    assert!(text.contains("8 players, 1 sessions") && text.contains("P1") && text.contains("(owner)"), "{text}");
    let log = w.log();
    for line in ["P1 (1) connected", "opened session 1 \"night\": track 2, 3 laps", "P8 (8) joined session 1", "race 1: track 2, 3 laps, weather dry, 8 cars; loading", "everybody has loaded: GO in 13.0 s", "P1 finished in 0:09.000", "race 1 results: P1 0:09.000, P2 0:09.300"] {
        assert!(log.contains(line), "no \"{line}\" in the log:\n{log}");
    }
}

#[test]
fn the_same_race_over_a_bad_link() {
    let mut w = World::new(cfg());
    for i in 0..8 {
        w.add(plan(i, 8), LinkOptions { lag_ms: 100, jitter_ms: 20, loss: 0.10, dup: 0.02, seed: 40 + i as u64, ..Default::default() });
    }
    assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_results(&w, 8);
    let go = w.racers[0].go_ms.unwrap();
    for r in &w.racers {
        // 100 ms of ping (and up to 40 more), a tenth of the datagrams lost each way
        let ping = r.client.ping_ms().unwrap();
        assert!((100..=140).contains(&ping), "{ping}");
        let err = r.race_clock(w.now).unwrap() - (w.now - go) as f64;
        assert!(err.abs() <= 12.0, "race clock off by {err} ms");
        for slot in (0..8).filter(|&s| Some(s as u8) != r.slot) {
            assert!(r.states_seen[slot] > 350, "{} states of slot {slot}", r.states_seen[slot]);
        }
    }
    // both sides had to repeat reliable messages, and nobody was given up on
    assert!(w.racers.iter().map(|r| r.client.stats().resends).sum::<u64>() > 0);
    let c = w.server.snapshot(w.now).counters;
    assert!(c.resends > 0 && c.timeouts == 0 && c.races_finished == 1, "{c:?}");
}

#[test]
fn who_is_not_let_in() {
    let mut w = World::new(ServerConfig { max_clients: 3, ..cfg() });
    // another game version
    let mut old = w.client(1, Identity { version: "0.0.1".into(), ..who("Old") }, LinkOptions::default());
    assert_eq!(w.pump(&mut old, 500), [Event::Disconnected(Reason::Version)]);
    assert_eq!(old.server_version(), Some("test"), "the goodbye says which version the server has");
    assert_eq!(old.closed(), Some(Reason::Version));
    // no name
    let mut blank = w.client(2, who(" \t "), LinkOptions::default());
    assert_eq!(w.pump(&mut blank, 500), [Event::Disconnected(Reason::BadName)]);
    // another protocol number: turned away at the first datagram, with an answer smaller than the question
    let mut raw = w.net.link(MemNet::addr(3));
    raw.send(w.now, MemNet::addr(0), &transport::connect(PROTO + 1, 5));
    w.step();
    let mut buf = [0u8; RECV_BUF];
    let got = raw.recv(w.now, &mut buf, 0).expect("an answer");
    assert_eq!(transport::parse(&buf[..got.len]), Ok(transport::Datagram::Reject { reason: Reason::Proto as u8 }));
    assert!(got.len < transport::CONNECT_BYTES);
    // a short Connect, noise, and data with a made-up cookie get no answer at all
    raw.send(w.now, MemNet::addr(0), &transport::connect(PROTO, 5)[..20]);
    raw.send(w.now, MemNet::addr(0), b"MH\x03 what is this");
    raw.send(w.now, MemNet::addr(0), &[0u8; 700]);
    w.run(100);
    assert!(raw.recv(w.now, &mut buf, 0).is_none());
    // the server takes three connections
    let mut ins: Vec<Client> = (4..7).map(|n| w.client(n, who(&format!("In{n}")), LinkOptions::default())).collect();
    for c in &mut ins {
        assert!(matches!(w.pump(c, 300)[..], [Event::Connected { .. }]));
    }
    let mut late = w.client(7, who("Late"), LinkOptions::default());
    let mut events = Vec::new();
    for _ in 0..50 {
        events.extend(w.pump(&mut late, 20));
        for c in &mut ins {
            c.poll(w.now);
        }
    }
    assert_eq!(events, [Event::Disconnected(Reason::ServerFull)]);
    let c = w.server.snapshot(w.now).counters;
    assert_eq!((c.connects, c.refused), (3, 4), "{c:?}");
    assert!(c.bad_datagrams >= 3);
    let log = w.log();
    assert!(log.contains("refused: game version 0.0.1, this server is test"), "{log}");
}

#[test]
fn sessions_passwords_and_the_browser() {
    let mut w = World::new(ServerConfig { max_sessions: 10, limits: many_joins(), ..cfg() });
    // ten players open a session each (the tenth with a password); an eleventh session is one too many
    let mut owners: Vec<Client> = (1..=11).map(|n| w.client(n, who(&format!("Owner{n}")), LinkOptions::default())).collect();
    for (i, c) in owners.iter_mut().enumerate() {
        let password = if i == 9 { "secret" } else { "" }.to_owned();
        c.send(ClientMsg::CreateSession { name: format!("room {i}"), password, track: 1 + i as u8 % 8, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
        let got = said(&w.pump(c, 200));
        if i < 10 {
            assert!(got.is_empty() && c.room().is_some_and(|r| r.name == format!("room {i}") && r.owner == c.player().unwrap()), "{got:?}");
        } else {
            assert_eq!(got, [ServerMsg::Refuse(Reason::TooManySessions)]);
        }
    }
    let poll_owners = |w: &mut World, owners: &mut Vec<Client>| owners.iter_mut().for_each(|c| drop(c.poll(w.now)));
    // values out of range, and a second session while in one
    let mut c = w.client(20, who("Guest"), LinkOptions::default());
    for bad in [
        ClientMsg::CreateSession { name: "x".into(), password: String::new(), track: 9, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry },
        ClientMsg::CreateSession { name: "x".into(), password: String::new(), track: 1, laps: 0, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry },
        ClientMsg::CreateSession { name: "x".into(), password: String::new(), track: 1, laps: 3, min_players: 9, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry },
        ClientMsg::CreateSession { name: "x".into(), password: String::new(), track: 1, laps: 3, min_players: 2, car: 15, strict: false, extra_cars: true, weather: WeatherPick::Dry },
        ClientMsg::CreateSession { name: "  ".into(), password: String::new(), track: 1, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry },
        ClientMsg::JoinSession { id: 1, password: String::new(), car: 0 },
    ] {
        c.send(bad.clone());
        assert_eq!(said(&w.pump(&mut c, 100)), [ServerMsg::Refuse(Reason::BadValue)], "{bad:?}");
    }
    owners[0].send(ClientMsg::JoinSession { id: 2, password: String::new(), car: 1 });
    assert_eq!(said(&w.pump(&mut owners[0], 100)), [ServerMsg::Refuse(Reason::NotNow)]);
    // the browser: ten sessions come as two pages
    poll_owners(&mut w, &mut owners);
    c.send(ClientMsg::ListSessions);
    let pages = said(&w.pump(&mut c, 100));
    let [ServerMsg::Sessions { last: false, entries: first }, ServerMsg::Sessions { last: true, entries: second }] = &pages[..] else { panic!("{pages:?}") };
    assert_eq!((first.len(), second.len()), (SESSIONS_PER_MSG, 10 - SESSIONS_PER_MSG));
    let all: Vec<&SessionEntry> = first.iter().chain(second).collect();
    assert!(all.iter().enumerate().all(|(i, e)| e.name == format!("room {i}") && e.players == 1 && e.max_players == 8 && e.phase == Phase::Lobby && e.locked == (i == 9)));
    let locked = all[9].id;
    // joining: no such session, the wrong password, then the right one
    c.send(ClientMsg::JoinSession { id: 999, password: String::new(), car: 1 });
    assert_eq!(said(&w.pump(&mut c, 100)), [ServerMsg::Refuse(Reason::NotFound)]);
    c.send(ClientMsg::JoinSession { id: locked, password: "guess".into(), car: 1 });
    assert_eq!(said(&w.pump(&mut c, 100)), [ServerMsg::Refuse(Reason::WrongPassword)]);
    assert!(c.room().is_none());
    c.send(ClientMsg::JoinSession { id: locked, password: "secret".into(), car: 5 });
    assert!(said(&w.pump(&mut c, 100)).is_empty());
    let room = c.room().expect("in the room").clone();
    assert_eq!((room.id, room.players.len(), room.players[1].name.as_str(), room.players[1].car, room.players[1].colour), (locked, 2, "Guest", 5, [9, 8, 7]));
    // chat reaches both, with who said it
    poll_owners(&mut w, &mut owners);
    c.send(ClientMsg::Chat("  hello there\n".into()));
    let line = ServerMsg::Chat { from: c.player(), text: "hello there".into() };
    assert_eq!(said(&w.pump(&mut c, 100)), std::slice::from_ref(&line));
    assert!(msgs(&owners[9].poll(w.now)).contains(&line));
    // the owner leaves: the guest has the room; the guest leaves: it is gone from the browser
    owners[9].send(ClientMsg::LeaveSession);
    assert_eq!(said(&w.pump(&mut owners[9], 100)), [ServerMsg::Left(Reason::Left)]);
    assert!(owners[9].room().is_none());
    w.pump(&mut c, 100);
    assert_eq!(c.room().map(|r| (r.owner, r.players.len())), Some((c.player().unwrap(), 1)));
    c.send(ClientMsg::LeaveSession);
    c.send(ClientMsg::LeaveSession);
    assert_eq!(said(&w.pump(&mut c, 100)), [ServerMsg::Left(Reason::Left), ServerMsg::Refuse(Reason::NotNow)]);
    assert_eq!(w.server.snapshot(w.now).sessions.len(), 9);
    // #708: both leaves and the new owner are in the log, the last leave before the room closes
    let (o, g, log) = (owners[9].player().unwrap(), c.player().unwrap(), w.log());
    let handed = format!("({o}) left session {locked}\nsession {locked}: Guest is now the owner\n");
    let closed = format!("Guest ({g}) left session {locked}\nsession {locked} \"room 9\" is empty and closed");
    assert!(log.contains(&handed) && log.contains(&closed), "{log}");
    // a ninth player does not fit a room of eight
    poll_owners(&mut w, &mut owners);
    let mut crowd: Vec<Client> = (30..38).map(|n| w.client(n, who(&format!("C{n}")), LinkOptions::default())).collect();
    for (i, g) in crowd.iter_mut().enumerate() {
        g.send(ClientMsg::JoinSession { id: 1, password: String::new(), car: 1 });
        let got = said(&w.pump(g, 100));
        if i < 7 {
            assert!(got.is_empty() && g.room().is_some(), "{got:?}");
        } else {
            assert_eq!(got, [ServerMsg::Refuse(Reason::SessionFull)]);
        }
        poll_owners(&mut w, &mut owners);
    }
}

#[test]
fn leaving_and_dropping_out_mid_race() {
    // no hold for a rejoin beyond the seat timeout (#554: `a_held_seat_ends_with_its_time_or_the_race`)
    let mut w = World::new(ServerConfig { rejoin_ms: 30_000, ..cfg() });
    for i in 0..4 {
        w.add(plan(i, 4), LinkOptions::default());
    }
    // P3 leaves two seconds into the race; P4's connection dies after three, and the server holds its seat for 30 s
    w.racers[2].plan.quit_at_ms = Some(2000);
    w.racers[3].plan.vanish_at_ms = Some(3000);
    assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert_eq!(w.stages(), [FakeStage::Done, FakeStage::Done, FakeStage::Gone(Reason::Left), FakeStage::Gone(Reason::Timeout)]);
    let rows = w.racers[0].results.clone().unwrap();
    assert_eq!(w.racers[1].results.as_ref(), Some(&rows));
    let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.outcome, r.ms)).collect();
    // not finished, the one who got further first
    assert_eq!(got, [("P1", Outcome::Finished, 9000), ("P2", Outcome::Finished, 9300), ("P4", Outcome::Left, 0), ("P3", Outcome::Left, 0)]);
    let (left, dead) = (w.racers[2].slot.unwrap(), w.racers[3].slot.unwrap());
    assert_eq!(w.racers[0].outs_seen, [left, dead]);
    // the race waited for the dead connection's seat (30 s from its last datagram), not for the finish timeout
    assert!((go + 32_900..go + 33_300).contains(&w.now), "over {} ms after GO", w.now - go);
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.counters.timeouts, snap.counters.disconnects, snap.players.len(), snap.sessions[0].members.len()), (1, 2, 2, 2));
    let log = w.log();
    assert!(log.contains("P3 (3) is gone: left") && log.contains("P4 (4) is gone: connection timed out"), "{log}");
}

#[test]
fn the_loading_barrier_and_the_finish_timeout() {
    let timing = Timing { ready_delay_ms: 500, load_timeout_ms: 3000, start_lead_ms: 2000, finish_timeout_ms: 4000, race_timeout_ms: 600_000, min_lap_ms: 0, late_ms: 35_000 };
    let mut w = World::new(ServerConfig { timing, ..cfg() });
    for i in 0..3 {
        w.add(plan(i, 3), LinkOptions::default());
    }
    // P2 crawls; P3's game never finishes loading
    w.racers[1].plan.lap_ms = 60_000;
    w.racers[2].plan.load_ms = None;
    // while the barrier waits for P3 the rooms say who has loaded (protocol 4, #552)
    let marks = |w: &World, i: usize| w.racers[i].client.room().filter(|r| r.phase == Phase::Loading).map(|r| r.players.iter().map(|p| p.loaded()).collect::<Vec<_>>());
    assert!(w.run_until(2900, |w| marks(w, 0) == Some(vec![true, true, false])), "{:?}", marks(&w, 0));
    assert_eq!(marks(&w, 2), Some(vec![true, true, false]), "the one still loading is told as well");
    assert!(w.run_until(60_000, |w| w.racers[0].done() && w.racers[1].done()), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert_eq!(w.stages(), [FakeStage::Done, FakeStage::Done, FakeStage::InRoom]);
    let rows = w.racers[0].results.clone().unwrap();
    let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.outcome, r.ms, r.laps)).collect();
    assert_eq!(got, [("P1", Outcome::Finished, 9000, 3), ("P2", Outcome::Running, 0, 0), ("P3", Outcome::Left, 0, 0)]);
    assert_eq!(w.racers[2].outs_seen, [w.racers[2].slot.unwrap()], "told that it is out");
    assert!(w.racers[2].results.is_none() && w.racers[2].go_ms.is_none());
    // P1 finished 9 s after GO; the rest had 4 s
    assert!((go + 13_000..go + 13_100).contains(&w.now), "{} ms after GO", w.now - go);
    // all three are in the lobby again, and could go again
    w.run(100);
    let room = w.racers[2].client.room().unwrap();
    assert_eq!((room.phase, room.players.len(), room.players.iter().filter(|p| p.ready || p.racing).count()), (Phase::Lobby, 3, 0));
    let log = w.log();
    assert!(log.contains("P3 did not load in time and sits the race out") && log.contains("P2 (not finished), P3 (left)"), "{log}");
}

#[test]
fn the_operator_can_kick_close_ban_and_speak() {
    let mut w = World::new(cfg());
    let mut a = w.client(1, who("Ann"), LinkOptions::default());
    let mut b = w.client(2, who("Bob"), LinkOptions::default());
    a.send(ClientMsg::CreateSession { name: "room".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut a, 200);
    b.send(ClientMsg::JoinSession { id: 1, password: String::new(), car: 2 });
    w.pump(&mut b, 200);
    a.poll(w.now);
    let both = |w: &mut World, a: &mut Client, b: &mut Client| {
        let ea = w.pump(a, 100);
        (ea, b.poll(w.now))
    };
    // say
    assert_eq!(w.server.admin(w.now, Admin::Say("  server restarts at ten ".into())), Ok("said to 2 players: server restarts at ten".into()));
    let (ea, eb) = both(&mut w, &mut a, &mut b);
    let line = ServerMsg::Chat { from: None, text: "server restarts at ten".into() };
    assert!(said(&ea) == [line.clone()] && said(&eb) == [line]);
    assert!(w.server.admin(w.now, Admin::Say(" ".into())).is_err());
    // close the session: both are told and are back in the browser
    assert_eq!(w.server.admin(w.now, Admin::CloseSession(1)), Ok("closed session 1 \"room\"".into()));
    assert!(w.server.admin(w.now, Admin::CloseSession(1)).is_err());
    let (ea, eb) = both(&mut w, &mut a, &mut b);
    assert!(said(&ea) == [ServerMsg::Left(Reason::SessionClosed)] && said(&eb) == [ServerMsg::Left(Reason::SessionClosed)]);
    assert!(a.room().is_none() && a.is_connected() && w.server.snapshot(w.now).sessions.is_empty());
    a.send(ClientMsg::CreateSession { name: "again".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut a, 100);
    assert_eq!(a.room().map(|r| r.id), Some(2));
    // kick
    let bob = b.player().unwrap();
    assert_eq!(w.server.admin(w.now, Admin::Kick(bob)), Ok(format!("kicked Bob ({bob})")));
    assert!(w.server.admin(w.now, Admin::Kick(bob)).is_err());
    assert_eq!(w.pump(&mut b, 100), [Event::Disconnected(Reason::Kicked)]);
    // ban: Ann is thrown out, her room closes, and her address gets no answer any more
    let ip = MemNet::addr(1).ip();
    assert_eq!(w.server.admin(w.now, Admin::Ban(ip)), Ok(format!("banned {ip} (1 connections dropped)")));
    assert_eq!(w.pump(&mut a, 100), [Event::Disconnected(Reason::Banned)]);
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.players.len(), snap.sessions.len(), &snap.banned[..]), (0, 0, &[ip][..]));
    assert!(snap.to_string().contains(&format!("banned: {ip}")));
    drop(a);
    let mut again = w.client(1, who("Ann"), LinkOptions::default());
    assert_eq!(w.pump(&mut again, 11_000), [Event::Disconnected(Reason::Timeout)]);
    drop(again);
    assert!(w.server.admin(w.now, Admin::Unban(ip)).is_ok() && w.server.admin(w.now, Admin::Unban(ip)).is_err());
    let mut again = w.client(1, who("Ann"), LinkOptions::default());
    assert!(matches!(w.pump(&mut again, 300)[..], [Event::Connected { .. }]));
    assert!(w.log().contains("admin: kicked Bob"));
    // a ban given as the IPv6 form of an IPv4 address is that IPv4 address
    let mapped = std::net::Ipv4Addr::new(10, 0, 0, 1).to_ipv6_mapped();
    assert_eq!(w.server.admin(w.now, Admin::Ban(mapped.into())), Ok(format!("banned {ip} (1 connections dropped)")));
}

#[test]
fn a_client_survives_a_silent_server_only_for_the_timeout() {
    let mut w = World::new(cfg());
    let mut c = w.client(1, who("Ann"), LinkOptions::default());
    assert!(matches!(w.pump(&mut c, 300)[..], [Event::Connected { .. }]));
    // messages sent before the welcome wait for it
    let mut early = w.client(2, who("Bob"), LinkOptions::default());
    early.send(ClientMsg::CreateSession { name: "early".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut early, 300);
    assert_eq!(early.room().map(|r| r.name.as_str()), Some("early"));
    // the server goes away without a word
    let start = w.now;
    let mut events = Vec::new();
    while !events.contains(&Event::Disconnected(Reason::Timeout)) && w.now < start + 60_000 {
        w.now += 4;
        events.extend(c.poll(w.now));
    }
    // quiet after 2 s (from then on it asks for a way back), given up after 10: it has no seat to wait for
    assert_eq!(events, [Event::Stalled(true), Event::Disconnected(Reason::Timeout)]);
    assert!(!c.stalled());
    // 10 s from the last datagram, which came while the other client was being set up
    assert!((9_600..10_100).contains(&(w.now - start)), "{}", w.now - start);
    assert!(c.poll(w.now + 4).is_empty(), "told once");
    // a server that shuts down says so
    w.server.shutdown(w.now);
    assert_eq!(early.poll(w.now), [Event::Disconnected(Reason::ServerClosed)]);
    // and nobody at the address at all
    let mut lost = Client::with_link(Box::new(w.net.link(MemNet::addr(9))), MemNet::addr(99), who("Lost"));
    let mut events = Vec::new();
    let start = w.now;
    while events.is_empty() && w.now < start + 30_000 {
        w.now += 4;
        events = lost.poll(w.now);
    }
    assert_eq!(events, [Event::Disconnected(Reason::Timeout)]);
}

#[test]
fn real_sockets_on_loopback() {
    let timing = Timing { ready_delay_ms: 200, load_timeout_ms: 5000, start_lead_ms: 1200, finish_timeout_ms: 3000, race_timeout_ms: 60_000, min_lap_ms: 0, late_ms: 35_000 };
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let mut server = spawn("127.0.0.1:0".parse().unwrap(), ServerConfig { timing, ..cfg() }, move |l| sink.lock().unwrap().push(l.text.clone())).unwrap();
    let t0 = Instant::now();
    let now = || t0.elapsed().as_millis() as u64;
    // three games; the third on a link with 60 ms of added ping
    let mut racers: Vec<FakeRacer> = (0..3)
        .map(|i| {
            let opt = if i == 2 { LinkOptions { lag_ms: 60, ..Default::default() } } else { LinkOptions::default() };
            let client = Client::connect(server.addr(), who(&format!("P{}", i + 1)), opt).unwrap();
            FakeRacer::new(client, FakePlan { lap_ms: 300 + 100 * i as u32, laps: 2, ..plan(i, 3) })
        })
        .collect();
    // each reads its socket only every 16 ms, as a game at 60 fps does
    while !racers.iter().all(FakeRacer::done) && now() < 30_000 {
        for r in &mut racers {
            r.step(now());
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    let stages: Vec<FakeStage> = racers.iter().map(|r| r.stage).collect();
    assert_eq!(stages, [FakeStage::Done; 3], "after {} ms", now());
    let rows = racers[0].results.clone().unwrap();
    let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.outcome, r.ms)).collect();
    assert_eq!(got, [("P1", Outcome::Finished, 600), ("P2", Outcome::Finished, 800), ("P3", Outcome::Finished, 1000)]);
    assert!(racers.iter().all(|r| r.results.as_ref() == Some(&rows)));
    // the clocks: the server's against this test's, known exactly here, and what each game worked out
    let truth = server.now_ms() - t0.elapsed().as_secs_f64() * 1000.0;
    for (i, r) in racers.iter().enumerate() {
        let n = now();
        let err = r.client.server_now_ms(n).unwrap() - n as f64 - truth;
        let ping = r.client.ping_ms().unwrap();
        // the reader thread's arrival times: far better than the 16 ms between two reads
        assert!(err.abs() < 3.0, "P{}: clock off by {err:.2} ms (ping {ping})", i + 1);
        assert!(if i == 2 { (58..90).contains(&ping) } else { ping < 20 }, "P{}: ping {ping}", i + 1);
        assert!(r.states_seen.iter().sum::<u32>() > 20);
    }
    assert_eq!(server.admin(Admin::Say("gg".into())), Ok("said to 3 players: gg".into()));
    let snap = server.snapshot();
    assert_eq!((snap.players.len(), snap.sessions.len()), (3, 1));
    server.stop();
    let until = now() + 2000;
    while racers.iter().any(|r| r.client.closed().is_none()) && now() < until {
        for r in &mut racers {
            r.client.poll(now());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(racers.iter().all(|r| r.client.closed() == Some(Reason::ServerClosed)), "the server said goodbye");
    let log = lines.lock().unwrap().join("\n");
    assert!(log.contains("race 1 results: P1 0:00.600, P2 0:00.800, P3 0:01.000") && log.contains("server closed"), "{log}");
}

// ---- #7 phase 6: rate limits, the seat hold and the rebind, owner kick, join checks ----

#[test]
fn a_flood_is_throttled_and_the_race_goes_on() {
    let mut w = World::new(cfg());
    for i in 0..4 {
        w.add(plan(i, 4), LinkOptions::default());
    }
    assert!(w.run_until(30_000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Driving)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert!(w.run_until(20_000, |w| w.now >= go));
    // a connected player who floods, a second sender at its address, and noise from an address with no connection
    let mut pest = w.client(20, who("Pest"), LinkOptions::default());
    assert!(matches!(w.pump(&mut pest, 300)[..], [Event::Connected { .. }]));
    let mut pest_raw = w.net.link(MemNet::addr(20));
    let mut noise = w.net.link(MemNet::addr(21));
    // 200 chat lines at once: the burst of five is answered as it would be (no session), the rest of the first
    // sixty are told to slow down, and what is over the message rate is dropped without a word
    for _ in 0..200 {
        pest.send(ClientMsg::Chat("spam".into()));
    }
    let told = said(&w.pump(&mut pest, 400));
    let count = |why: Reason| told.iter().filter(|m| **m == ServerMsg::Refuse(why)).count();
    assert_eq!((count(Reason::NotNow), count(Reason::TooFast), told.len()), (5, 55, 60), "{told:?}");
    // six seconds of datagrams, a thousand per step: half on the pest's connection, half from nowhere
    let (mut rng, mut buf) = (Rng::new(9), [0u8; RECV_BUF]);
    let (mut sent, mut back, mut answers, mut events) = (0usize, 0usize, 0usize, Vec::new());
    let from = w.now;
    while w.now < from + 6000 {
        for i in 0..500u64 {
            let junk: Vec<u8> = (0..40).map(|_| rng.next_u64() as u8).collect();
            pest_raw.send(w.now, MemNet::addr(0), &junk);
            let d = if i % 2 == 0 { transport::connect(PROTO, rng.next_u64()) } else { junk };
            sent += d.len();
            noise.send(w.now, MemNet::addr(0), &d);
        }
        events.extend(w.pump(&mut pest, 4));
        while let Some(g) = noise.recv(w.now, &mut buf, 0) {
            back += g.len;
            answers += 1;
        }
    }
    // the connection that kept flooding is closed for it; the address without one got its trickle of answers,
    // far fewer bytes than it sent
    assert_eq!(events, [Event::Disconnected(Reason::TooFast)]);
    assert!((1..=40 + 20 * 6 + 2).contains(&answers), "{answers} answers");
    assert!(back * 100 < sent, "{back} bytes back for {sent}");
    // and the race never noticed
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_results(&w, 4);
    let snap = w.server.snapshot(w.now);
    let c = snap.counters;
    assert_eq!((c.flooders, c.timeouts, c.races_finished), (1, 0, 1), "{c:?}");
    assert!(c.limited > 1_000_000 && c.resends == 0, "{c:?}");
    assert!(snap.to_string().contains("1 closed for it"), "{snap}");
    let log = w.log();
    assert!(log.contains("keeps sending too fast") && log.contains("Pest (5) is gone: sending too fast"), "{log}");
}

#[test]
fn noise_from_everywhere_opens_nothing() {
    let mut w = World::new(cfg());
    let mut rng = Rng::new(5);
    let mut links: Vec<_> = (0..64).map(|n| w.net.link(MemNet::addr(100 + n))).collect();
    for i in 0..100_000 {
        // half of it noise, half nearly a datagram: the magic, a kind, then noise
        let mut d: Vec<u8> = (0..rng.below(80)).map(|_| rng.next_u64() as u8).collect();
        if i % 2 == 1 && d.len() >= 3 {
            d[..3].copy_from_slice(&[b'M', b'H', rng.below(7) as u8]);
        }
        let from = rng.below(64) as usize;
        links[from].send(w.now, MemNet::addr(0), &d);
        if i % 50 == 0 {
            w.step();
        }
    }
    w.run(100);
    let snap = w.server.snapshot(w.now);
    let c = snap.counters;
    assert!(snap.players.is_empty() && snap.sessions.is_empty() && c.connects == 0, "{snap}");
    assert_eq!(c.datagrams_in, 100_000);
    assert!(c.limited > 50_000 && c.bad_datagrams > 1000, "{c:?}");
    // a Connect of the right length gets a Challenge or a Reject, both smaller than it; nothing else is answered
    assert!(c.datagrams_out > 0 && c.bytes_out < c.datagrams_out * transport::CONNECT_BYTES as u64 && c.bytes_out * 20 < c.bytes_in, "{c:?}");
}

/// Send `d` from `link` to the server, step once: the datagrams that came back.
fn ask(w: &mut World, link: &mut dyn Link, d: &[u8]) -> Vec<Vec<u8>> {
    link.send(w.now, MemNet::addr(0), d);
    w.step();
    let mut buf = [0u8; RECV_BUF];
    let mut got = Vec::new();
    while let Some(g) = link.recv(w.now, &mut buf, 0) {
        got.push(buf[..g.len].to_vec());
    }
    got
}

#[test]
fn a_status_query_is_answered_without_a_seat_or_a_log_line() {
    // #621: one player in a session
    let mut w = World::new(cfg());
    w.add(plan(0, 2), LinkOptions::default());
    assert!(w.run_until(5000, |w| w.server.snapshot(w.now).sessions.first().is_some_and(|s| s.members.len() == 1)));
    w.log();
    let before = w.server.snapshot(w.now);
    let mut asker = w.net.link(MemNet::addr(50));
    let got = ask(&mut w, &mut asker, &transport::query(7));
    let [b] = &got[..] else { panic!("{} answers", got.len()) };
    assert!(b.len() <= transport::QUERY_BYTES);
    let want = transport::Info { nonce: 7, proto: PROTO, version_hash: motor_net::lan::version_hash("test"), name: "Motorhead server".into(), sessions: 1, players: 1, weekly: false };
    assert_eq!(transport::parse(b), Ok(Datagram::Info(want)));
    // nobody new is in, nothing was logged, the query is counted
    let after = w.server.snapshot(w.now);
    assert_eq!((after.players.len(), after.counters.connects, after.counters.queries), (before.players.len(), before.counters.connects, 1));
    assert_eq!(w.log(), "");
    // one address: a burst of `Limits::query`, then silence (counted as limited)
    let limited = after.counters.limited;
    for _ in 0..20 {
        asker.send(w.now, MemNet::addr(0), &transport::query(8));
    }
    let answered = ask(&mut w, &mut asker, &transport::query(8)).len();
    let burst = Limits::default().query.burst as usize;
    assert_eq!(answered, burst - 1, "the burst less the first query");
    assert_eq!(w.server.snapshot(w.now).counters.limited, limited + 21 - answered as u64);
    // a Connect of protocol 0 too short for a query is refused as another protocol, as by every older server
    let mut short = w.net.link(MemNet::addr(51));
    let got = ask(&mut w, &mut short, &transport::query(9)[..transport::CONNECT_BYTES]);
    assert_eq!(got.iter().map(|b| transport::parse(b)).collect::<Vec<_>>(), [Ok(Datagram::Reject { reason: Reason::Proto as u8 })]);
    // every address together: at most the shared burst
    let mut many: Vec<_> = (0..600).map(|n| w.net.link(MemNet::addr(1000 + n))).collect();
    for l in &mut many {
        l.send(w.now, MemNet::addr(0), &transport::query(10));
    }
    w.step();
    let mut buf = [0u8; RECV_BUF];
    let answered = many.iter_mut().map(|l| l.recv(w.now, &mut buf, 0)).filter(Option::is_some).count();
    let all = Limits::default().query_all.burst as usize;
    assert!((all - burst - 5..=all - burst + 5).contains(&answered), "{answered} of 600");
    assert_eq!(w.server.snapshot(w.now).players.len(), 1);
}

/// Four players, five laps of six seconds and a little more each, on a server with its own rules (no lap under
/// 5 s); the links as given. GO is about 19.6 s into the test.
fn long_race(link: impl Fn(usize) -> LinkOptions) -> World {
    long_race_on(ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() }, link)
}

fn long_race_on(cfg: ServerConfig, link: impl Fn(usize) -> LinkOptions) -> World {
    let mut w = World::new(cfg);
    for i in 0..4 {
        w.add(FakePlan { laps: 5, lap_ms: 6000 + 100 * i as u32, ..plan(i, 4) }, link(i));
    }
    w
}

/// The long race ended with everybody in, at their own times, and nobody was ever shown as out.
fn check_long(w: &World) {
    let rows = w.racers[0].results.clone().expect("results");
    let got: Vec<_> = rows.iter().map(|r| (r.name.clone(), r.outcome, r.ms, r.laps)).collect();
    let want: Vec<_> = (0..4u32).map(|i| (format!("P{}", i + 1), Outcome::Finished, 5 * (6000 + 100 * i), 5)).collect();
    assert_eq!(got, want);
    for r in &w.racers {
        assert_eq!((r.stage, r.results.as_ref(), r.outs_seen.len()), (FakeStage::Done, Some(&rows), 0));
    }
    // P1 never lost its link: it was told every lap of every car
    assert_eq!((w.racers[0].laps_seen.len(), w.racers[0].finishes_seen.len()), (20, 4));
}

#[test]
fn a_racer_that_goes_quiet_keeps_its_seat() {
    // P4's link is dead for 15 s in the middle of the race
    let mut w = long_race(|i| if i == 3 { LinkOptions { cut_at_ms: 25_000, cut_ms: 15_000, ..Default::default() } } else { LinkOptions::default() });
    assert!(w.run_until(24_000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Driving)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert!(go + 2000 < 25_000 && go + 30_000 > 41_000, "the cut is inside the race: GO at {go}");
    // five seconds into the silence: the room says so, the car is still in the race, the game knows it is cut off
    assert!(w.run_until(60_000, |w| w.now >= 30_000));
    let room = w.racers[0].client.room().unwrap().clone();
    assert_eq!(room.players.iter().map(|p| p.away()).collect::<Vec<_>>(), [false, false, false, true]);
    assert!(w.racers[3].client.stalled() && w.racers[3].stalls == 1 && w.racers[3].stage == FakeStage::Driving);
    let snap = w.server.snapshot(w.now);
    assert!(snap.player_named("P4").is_some_and(|p| p.away && p.idle_ms > 4000) && snap.to_string().contains("(away)"), "{snap}");
    // it is back: no longer away, and still on the grid
    assert!(w.run_until(60_000, |w| w.now >= 41_000));
    assert!(w.racers[0].client.room().unwrap().players.iter().all(|p| !p.away() && p.racing));
    assert!(!w.racers[3].client.stalled());
    // the laps it drove in the silence count, and it finishes with its own time
    assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_long(&w);
    let c = w.server.snapshot(w.now).counters;
    assert_eq!((c.timeouts, c.disconnects, c.races_finished), (0, 0, 1), "{c:?}");
    let log = w.log();
    assert!(log.contains("P4 (4) is not heard from: the seat is held") && log.contains("P4 (4) is back"), "{log}");
}

#[test]
fn a_racer_whose_address_changes_keeps_its_seat() {
    // on clean links, and on bad ones where the Rebind or its answer may be lost a few times
    for seed in 0..4u64 {
        let opt = if seed == 0 { LinkOptions::default() } else { LinkOptions { lag_ms: 60, jitter_ms: 20, loss: 0.2, seed, ..Default::default() } };
        let mut w = long_race(|i| LinkOptions { seed: opt.seed * 10 + i as u64, ..opt });
        assert!(w.run_until(60_000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Driving)), "seed {seed}: {:?}\n{}", w.stages(), w.log());
        let go = w.racers[0].go_ms.unwrap();
        assert!(w.run_until(60_000, |w| w.now >= go + 3000));
        // P4's router hands it a new mapping: the server's datagrams go nowhere, P4's come from a new address
        w.net.rehome(MemNet::addr(4), MemNet::addr(40));
        assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "seed {seed}: {:?}", w.stages());
        check_long(&w);
        let snap = w.server.snapshot(w.now);
        let c = snap.counters;
        assert!(c.rebinds >= 1 && c.timeouts == 0 && c.disconnects == 0, "seed {seed}: {c:?}");
        assert_eq!(snap.player_named("P4").map(|p| p.addr), Some(MemNet::addr(40)));
        assert!(w.racers[3].stalls >= 1);
        let log = w.log();
        assert!(log.contains(&format!("P4 moved from {} to {}", MemNet::addr(4), MemNet::addr(40))), "seed {seed}: {log}");
        if seed == 0 {
            // found after two seconds of silence, so the server never even showed it as away
            assert_eq!((c.rebinds, w.racers[3].stalls), (1, 1));
            assert!(!log.contains("is not heard from"), "{log}");
        }
    }
}

#[test]
fn a_seat_is_given_up_after_the_seat_timeout() {
    // P4's link dies in the race and does not come back in time (no hold for a rejoin beyond the seat timeout, #554)
    let mut w = long_race_on(ServerConfig { version: "test".into(), seed: Some(1), rejoin_ms: 30_000, ..Default::default() }, |i| if i == 3 { LinkOptions { cut_at_ms: 25_000, cut_ms: 60_000, ..Default::default() } } else { LinkOptions::default() });
    assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    assert_eq!(w.stages(), [FakeStage::Done, FakeStage::Done, FakeStage::Done, FakeStage::Gone(Reason::Timeout)]);
    let rows = w.racers[0].results.clone().unwrap();
    let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.outcome)).collect();
    assert_eq!(got, [("P1", Outcome::Finished), ("P2", Outcome::Finished), ("P3", Outcome::Finished), ("P4", Outcome::Left)]);
    assert_eq!(w.racers[0].outs_seen, [w.racers[3].slot.unwrap()]);
    // the others had finished; the race ended when the seat did, 30 s after the last word
    assert!((54_900..56_500).contains(&w.now) && w.now > go + 5 * 6200, "ended at {}", w.now);
    assert_eq!(w.server.snapshot(w.now).counters.timeouts, 1);
    // a Rebind for a connection the server does not have (any more): told at once, to an address that proved itself
    let mut raw = w.net.link(MemNet::addr(50));
    let mut buf = [0u8; RECV_BUF];
    raw.send(w.now, MemNet::addr(0), &transport::connect(PROTO, 77));
    w.step();
    let got = raw.recv(w.now, &mut buf, 0).expect("a challenge");
    let Ok(Datagram::Challenge { salt: 77, cookie }) = transport::parse(&buf[..got.len]) else { panic!("not a challenge") };
    raw.send(w.now, MemNet::addr(0), &transport::rebind(77, 1, cookie));
    w.step();
    let got = raw.recv(w.now, &mut buf, 0).expect("a goodbye");
    assert_eq!(transport::parse(&buf[..got.len]), Ok(Datagram::Bye { salt: 77, cookie, reason: Reason::Timeout as u8, note: String::new() }));
    // with a cookie that is not the server's: nothing
    raw.send(w.now, MemNet::addr(0), &transport::rebind(77, 1, cookie ^ 1));
    w.run(100);
    assert!(raw.recv(w.now, &mut buf, 0).is_none());
}

#[test]
fn the_start_waits_for_a_player_who_went_quiet() {
    let mut w = World::new(cfg());
    w.add(plan(0, 2), LinkOptions::default());
    // ready at about 1.03 s (so the race would load at 6.03 s), then dead from 1.5 s to 7.5 s
    w.add(plan(1, 2), LinkOptions { cut_at_ms: 1500, cut_ms: 6000, ..Default::default() });
    assert!(w.run_until(10_000, |w| w.now >= 6500));
    let room = w.racers[0].client.room().unwrap().clone();
    assert!(room.players[1].away() && room.players[1].ready && room.start_at.is_none() && room.phase == Phase::Lobby, "{room:?}");
    // back at 7.5 s and heard within a second (its next ping, or the Rebind it asks for): the full five seconds again
    assert!(w.run_until(10_000, |w| w.now >= 12_300));
    assert_eq!(w.stages(), [FakeStage::InRoom, FakeStage::InRoom]);
    let at = w.racers[0].client.room().unwrap().start_at.expect("a start time");
    assert!((12_500..13_600).contains(&at), "{at}");
    assert!(w.run_until(5000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Loading || r.stage == FakeStage::Driving)), "{:?}", w.stages());
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)));
    check_results(&w, 2);
}

/// #788: a game that builds its shaders at the loading barrier says so and then sends nothing for 45 s (its frame blocks,
/// it is not even polled): longer than the seat timeout. The room shows it compiling, the server keeps it up to the load
/// timeout, and it takes the start; its own client, polled again, carries on too.
#[test]
fn a_game_that_builds_its_shaders_keeps_its_seat_at_the_barrier() {
    let mut w = World::new(cfg());
    w.add(plan(0, 2), LinkOptions::default());
    w.add(FakePlan { compile_ms: Some(45_000), ..plan(1, 2) }, LinkOptions::default());
    assert!(w.run_until(20_000, |w| w.racers[1].stage == FakeStage::Loading));
    let loading_at = w.now;
    // 10 s into the freeze: P1 has loaded, P2 is flagged as compiling and as not heard from
    assert!(w.run_until(20_000, |w| w.now >= loading_at + 10_000));
    let room = w.racers[0].client.room().unwrap().clone();
    let p = &room.players;
    assert_eq!((room.phase, p[0].loaded(), p[0].compiling(), p[1].loaded(), p[1].compiling(), p[1].away()), (Phase::Loading, true, false, false, true, true), "{room:?}");
    // past the seat timeout: still in
    assert!(w.run_until(60_000, |w| w.now >= loading_at + 40_000));
    assert_eq!(w.stages(), [FakeStage::Loading, FakeStage::Loading]);
    assert!(w.run_until(90_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_results(&w, 2);
    let go = w.racers[0].go_ms.unwrap();
    assert!(go > loading_at + 45_000, "GO waited for P2: {go}, loading at {loading_at}");
    assert_eq!(w.server.snapshot(w.now).counters.timeouts, 0);
    let log = w.log();
    assert!(log.contains("P2 builds its shaders: it may go quiet, the loading barrier waits up to 60 s for it") && log.contains("P2 loaded after 45."), "{log}");
}

/// #788: the load timeout still ends the wait: a freeze longer than it sits the race out, and its connection, silent past
/// the seat timeout, is dropped.
#[test]
fn a_shader_build_longer_than_the_load_timeout_sits_the_race_out() {
    let mut w = World::new(ServerConfig { timing: Timing { min_lap_ms: 0, load_timeout_ms: 40_000, ..Timing::default() }, ..cfg() });
    w.add(plan(0, 2), LinkOptions::default());
    w.add(FakePlan { compile_ms: Some(45_000), ..plan(1, 2) }, LinkOptions::default());
    assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    assert_eq!(w.stages(), [FakeStage::Done, FakeStage::Gone(Reason::Timeout)]);
    let rows = w.racers[0].results.clone().unwrap();
    assert_eq!(rows.iter().map(|r| (r.name.as_str(), r.outcome)).collect::<Vec<_>>(), [("P1", Outcome::Finished), ("P2", Outcome::Left)]);
    assert_eq!(w.server.snapshot(w.now).counters.timeouts, 1);
    let log = w.log();
    assert!(log.contains("P2 did not load in time and sits the race out"), "{log}");
}

#[test]
fn the_owner_can_kick_and_the_kicked_stay_out() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    ann.send(ClientMsg::CreateSession { name: "room".into(), password: String::new(), track: 2, laps: 3, min_players: 3, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut ann, 200);
    let id = ann.room().unwrap().id;
    let (mut bob, mut cy) = (w.client(2, who("Bob"), LinkOptions::default()), w.client(3, who("Cy"), LinkOptions::default()));
    for c in [&mut bob, &mut cy] {
        c.send(ClientMsg::JoinSession { id, password: String::new(), car: 2 });
        assert!(said(&w.pump(c, 200)).is_empty() && c.room().is_some());
    }
    let (ann_id, bob_id, cy_id) = (ann.player().unwrap(), bob.player().unwrap(), cy.player().unwrap());
    // only the owner, and not itself or a stranger
    bob.send(ClientMsg::Kick(cy_id));
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::NotOwner)]);
    ann.send(ClientMsg::Kick(ann_id));
    ann.send(ClientMsg::Kick(999));
    assert_eq!(said(&w.pump(&mut ann, 100)), [ServerMsg::Refuse(Reason::BadValue), ServerMsg::Refuse(Reason::BadValue)]);
    // Bob is out of the room, not off the server
    ann.send(ClientMsg::Kick(bob_id));
    w.pump(&mut ann, 100);
    assert_eq!(said(&bob.poll(w.now)), [ServerMsg::Left(Reason::Kicked)]);
    assert!(bob.room().is_none() && bob.is_connected());
    assert_eq!(ann.room().unwrap().players.iter().map(|p| p.id).collect::<Vec<_>>(), [ann_id, cy_id]);
    // and does not get back in, but can go elsewhere
    bob.send(ClientMsg::JoinSession { id, password: String::new(), car: 2 });
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::Kicked)]);
    bob.send(ClientMsg::CreateSession { name: "bob's".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    assert!(said(&w.pump(&mut bob, 100)).is_empty() && bob.room().is_some_and(|r| r.name == "bob's"));
    assert!(w.log().contains("Bob (2) was kicked from session 1 by its owner"));
    // in a race: the car is out for the others, the kicked game is told
    let mut w = World::new(cfg());
    for i in 0..3 {
        w.add(plan(i, 3), LinkOptions::default());
    }
    assert!(w.run_until(30_000, |w| w.racers.iter().all(|r| r.stage == FakeStage::Driving)));
    let go = w.racers[0].go_ms.unwrap();
    assert!(w.run_until(30_000, |w| w.now >= go + 1000));
    let target = w.racers[2].player.unwrap();
    w.racers[0].client.send(ClientMsg::Kick(target));
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    assert_eq!(w.stages(), [FakeStage::Done, FakeStage::Done, FakeStage::Gone(Reason::Kicked)]);
    assert_eq!(w.racers[1].outs_seen, [w.racers[2].slot.unwrap()]);
    let rows = w.racers[0].results.clone().unwrap();
    assert_eq!(rows.iter().map(|r| (r.name.as_str(), r.outcome)).collect::<Vec<_>>(), [("P1", Outcome::Finished), ("P2", Outcome::Finished), ("P3", Outcome::Left)]);
}

#[test]
fn the_owner_sets_and_removes_the_password() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    ann.send(ClientMsg::CreateSession { name: "room".into(), password: "old".into(), track: 2, laps: 3, min_players: 3, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut ann, 200);
    let id = ann.room().unwrap().id;
    let (mut bob, mut cy) = (w.client(2, who("Bob"), LinkOptions::default()), w.client(3, who("Cy"), LinkOptions::default()));
    bob.send(ClientMsg::JoinSession { id, password: "old".into(), car: 2 });
    assert!(said(&w.pump(&mut bob, 200)).is_empty() && bob.room().is_some());
    let locked = |w: &mut World, c: &mut Client| {
        c.send(ClientMsg::ListSessions);
        let pages = said(&w.pump(c, 100));
        matches!(&pages[..], [ServerMsg::Sessions { entries, .. }] if entries.len() == 1 && entries[0].locked)
    };
    assert!(locked(&mut w, &mut cy));
    // only the owner
    bob.send(ClientMsg::SetPassword("mine".into()));
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::NotOwner)]);
    // a new password: the room is told, without the word; the old one no longer gets in, the new one does
    ann.send(ClientMsg::SetPassword("  new  ".into()));
    let told = ServerMsg::Chat { from: None, text: "PASSWORD CHANGED".into() };
    assert_eq!(said(&w.pump(&mut ann, 100)), std::slice::from_ref(&told));
    assert_eq!(said(&bob.poll(w.now)), std::slice::from_ref(&told));
    assert!(!w.log().contains("new"), "{}", w.log());
    cy.send(ClientMsg::JoinSession { id, password: "old".into(), car: 3 });
    assert_eq!(said(&w.pump(&mut cy, 100)), [ServerMsg::Refuse(Reason::WrongPassword)]);
    cy.send(ClientMsg::JoinSession { id, password: "new".into(), car: 3 });
    assert!(said(&w.pump(&mut cy, 100)).is_empty() && cy.room().is_some());
    // removed: the browser's lock goes and anybody joins
    ann.send(ClientMsg::SetPassword(String::new()));
    assert_eq!(said(&w.pump(&mut ann, 100)), [ServerMsg::Chat { from: None, text: "PASSWORD REMOVED".into() }]);
    let mut dan = w.client(4, who("Dan"), LinkOptions::default());
    assert!(!locked(&mut w, &mut dan));
    dan.send(ClientMsg::JoinSession { id, password: String::new(), car: 4 });
    assert!(said(&w.pump(&mut dan, 100)).is_empty() && dan.room().is_some());
}

/// A game with this tuning and this car 5, with or without the patch 3.0 cars.
fn game(tune: u32, car5: u32, patch_cars: bool) -> Fingerprint {
    let mut f = Fingerprint { tune, tracks: [7; 8], cars: [9; 14] };
    f.cars[4] = car5;
    if !patch_cars {
        f.cars[10..].fill(0);
    }
    f
}

#[test]
fn differing_games_are_flagged_or_refused_at_the_door() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    let player = |w: &World, n: u16, name: &str, fp: Fingerprint| w.client(n, Identity { fp, ..who(name) }, LinkOptions::default());
    let create = |name: &str, car: u8, strict: bool| ClientMsg::CreateSession { name: name.into(), password: String::new(), track: 2, laps: 3, min_players: 2, car, strict, extra_cars: true, weather: WeatherPick::Dry };
    let join = |id: SessionId, car: u8| ClientMsg::JoinSession { id, password: String::new(), car };
    let flags = |c: &Client| c.room().unwrap().players.iter().map(|p| p.flags).collect::<Vec<_>>();
    // an open session: everybody gets in, and the room shows who differs from its creator
    let mut ann = player(&w, 1, "Ann", game(1, 9, true));
    ann.send(create("open", 1, false));
    w.pump(&mut ann, 200);
    let open = ann.room().unwrap().id;
    let mut bob = player(&w, 2, "Bob", game(2, 9, true));
    let mut cy = player(&w, 3, "Cy", game(1, 3, false));
    bob.send(join(open, 1));
    cy.send(join(open, 5));
    w.pump(&mut bob, 100);
    w.pump(&mut cy, 100);
    w.pump(&mut ann, 20);
    assert_eq!(flags(&ann), [0, RoomPlayer::TUNE, RoomPlayer::DATA]);
    assert!(!ann.room().unwrap().strict);
    // Cy's game has no patch 3.0 cars: nobody picks one while Cy is in the room
    ann.send(ClientMsg::SetCar(12));
    assert_eq!(said(&w.pump(&mut ann, 100)), [ServerMsg::Refuse(Reason::CarMissing)]);
    cy.send(ClientMsg::LeaveSession);
    w.pump(&mut cy, 100);
    ann.send(ClientMsg::SetCar(12));
    assert!(said(&w.pump(&mut ann, 100)).is_empty());
    assert_eq!(ann.room().unwrap().players[0].car, 12);
    // and Cy cannot come back while one is driven; the room hears why
    cy.send(join(open, 5));
    assert_eq!(said(&w.pump(&mut cy, 100)), [ServerMsg::Refuse(Reason::CarMissing)]);
    let heard = said(&ann.poll(w.now));
    assert_eq!(heard, [ServerMsg::Chat { from: None, text: "Cy could not join: not every game has the cars driven here".into() }]);
    // a strict session: only the creator's game (fewer cars is the same game)
    let mut dee = player(&w, 4, "Dee", game(1, 9, true));
    dee.send(create("strict", 1, true));
    w.pump(&mut dee, 200);
    let strict = dee.room().unwrap().id;
    assert!(dee.room().unwrap().strict);
    bob.send(ClientMsg::LeaveSession);
    w.pump(&mut bob, 100);
    for (c, car, want) in [(&mut bob, 1, Some(Reason::DataDiffers)), (&mut cy, 5, Some(Reason::DataDiffers)), (&mut player(&w, 5, "Eve", Fingerprint::default()), 1, Some(Reason::DataDiffers)), (&mut player(&w, 6, "Fay", game(1, 9, false)), 1, None)] {
        w.pump(c, 100);
        c.send(join(strict, car));
        let got: Vec<_> = said(&w.pump(c, 100)).into_iter().filter(|m| matches!(m, ServerMsg::Refuse(_))).collect();
        assert_eq!(got, want.map(ServerMsg::Refuse).into_iter().collect::<Vec<_>>());
        assert_eq!(c.room().is_some(), want.is_none());
    }
    // a game that reports nothing cannot open a strict session, and nobody opens one with a car they lack
    let mut gus = player(&w, 7, "Gus", Fingerprint::default());
    gus.send(create("mine", 1, true));
    assert_eq!(said(&w.pump(&mut gus, 200)), [ServerMsg::Refuse(Reason::DataDiffers)]);
    let mut hal = player(&w, 8, "Hal", game(1, 9, false));
    hal.send(create("mine", 12, false));
    assert_eq!(said(&w.pump(&mut hal, 200)), [ServerMsg::Refuse(Reason::CarMissing)]);
    let log = w.log();
    assert!(log.contains("opened session 2 \"strict\", strict: track 2, 3 laps"), "{log}");
}

/// #864: a 1998 game and a patch 3.0 game have other track and car 6 hashes, both allowed: a strict room of one takes
/// the other, and an open room flags neither; a third hash for car 6 is still a different game.
#[test]
fn allowed_installs_play_strict_rooms_together() {
    let k = motor_net::known::Known::get();
    let (old, patched) = (k.install(DEFAULT_TUNE, 0), k.install(DEFAULT_TUNE, usize::MAX));
    assert_ne!((old.tracks, old.cars[5]), (patched.tracks, patched.cars[5]), "the table holds both installs");
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    let player = |w: &World, n: u16, name: &str, fp: Fingerprint| w.client(n, Identity { fp, ..who(name) }, LinkOptions::default());
    let mut ann = player(&w, 1, "Ann", old);
    ann.send(ClientMsg::CreateSession { name: "strict".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 6, strict: true, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut ann, 200);
    let id = ann.room().unwrap().id;
    let mut bob = player(&w, 2, "Bob", patched);
    bob.send(ClientMsg::JoinSession { id, password: String::new(), car: 6 });
    let refused: Vec<_> = said(&w.pump(&mut bob, 100)).into_iter().filter(|m| matches!(m, ServerMsg::Refuse(_))).collect();
    assert!(refused.is_empty() && bob.room().is_some(), "{refused:?}");
    w.pump(&mut ann, 20);
    assert_eq!(ann.room().unwrap().players.iter().map(|p| p.flags).collect::<Vec<_>>(), [0, 0]);
    let mut odd = patched;
    odd.cars[5] = 0x1234_5678;
    let mut cy = player(&w, 3, "Cy", odd);
    cy.send(ClientMsg::JoinSession { id, password: String::new(), car: 6 });
    assert!(said(&w.pump(&mut cy, 100)).contains(&ServerMsg::Refuse(Reason::DataDiffers)));
}

/// #705: a session created with the extra cars off keeps the patch 3.0 cars out, whatever the games send.
#[test]
fn a_session_without_the_extra_cars_swaps_and_refuses_them() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    let player = |w: &World, n: u16, name: &str| w.client(n, Identity { fp: game(1, 9, true), ..who(name) }, LinkOptions::default());
    let create = |name: &str, car: u8, extra_cars: bool| ClientMsg::CreateSession { name: name.into(), password: String::new(), track: 2, laps: 3, min_players: 2, car, strict: false, extra_cars, weather: WeatherPick::Dry };
    // the creator asks for car 13 in a room without them: it gets the Kobra X3
    let mut ann = player(&w, 1, "Ann");
    ann.send(create("plain", 13, false));
    w.pump(&mut ann, 200);
    let plain = ann.room().unwrap().id;
    assert!(!ann.room().unwrap().extra_cars);
    assert_eq!(ann.room().unwrap().players[0].car, 1);
    // a joiner with car 14 selected is let in, in car 1; a pick of one later is refused
    let mut bob = player(&w, 2, "Bob");
    bob.send(ClientMsg::JoinSession { id: plain, password: String::new(), car: 14 });
    assert!(said(&w.pump(&mut bob, 100)).is_empty());
    assert_eq!(bob.room().unwrap().players.iter().map(|p| p.car).collect::<Vec<_>>(), [1, 1]);
    bob.send(ClientMsg::SetCar(11));
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::CarNotAllowed)]);
    // only the owner switches them on, and then the pick works
    bob.send(ClientMsg::SetExtraCars(true));
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::NotOwner)]);
    ann.send(ClientMsg::SetExtraCars(true));
    w.pump(&mut ann, 100);
    bob.send(ClientMsg::SetCar(11));
    w.pump(&mut bob, 100);
    assert!(bob.room().unwrap().extra_cars);
    assert_eq!(bob.room().unwrap().players[1].car, 11);
    // another session on the server is not affected
    let mut cy = player(&w, 3, "Cy");
    cy.send(create("open", 12, true));
    w.pump(&mut cy, 200);
    assert!(cy.room().unwrap().extra_cars);
    assert_eq!(cy.room().unwrap().players[0].car, 12);
    assert!(w.log().contains("\"plain\", no extra cars"), "{}", w.log());
}

#[test]
fn a_rebind_needs_the_connections_own_cookie() {
    let mut w = World::new(cfg());
    let (home, away, server) = (MemNet::addr(1), MemNet::addr(2), MemNet::addr(0));
    let (mut a, mut b) = (w.net.link(home), w.net.link(away));
    let mut buf = [0u8; RECV_BUF];
    // a connection made by hand, so the test knows its salt and cookie
    let mut challenge = |w: &mut World, link: &mut dyn Link| {
        link.send(w.now, server, &transport::connect(PROTO, 9));
        w.step();
        let got = link.recv(w.now, &mut buf, 0).expect("a challenge");
        let Ok(Datagram::Challenge { salt: 9, cookie }) = transport::parse(&buf[..got.len]) else { panic!("not a challenge") };
        cookie
    };
    let first = challenge(&mut w, &mut a);
    let mut ep = transport::Endpoint::new(9, first, w.now);
    assert!(ep.send_reliable(ClientMsg::Hello { version: "test".into(), name: "Ann".into(), colour: [0; 3], fp: Fingerprint::default(), horn: String::new(), key: NO_KEY }.encode()));
    ep.flush(w.now, &mut |d| a.send(w.now, server, d));
    w.step();
    assert_eq!(w.server.snapshot(w.now).player_named("Ann").map(|p| p.addr), Some(home));
    // from another address, with a cookie of the server's for that address but not the connection's own: no
    // answer (a goodbye would end a connection that lives), and the connection stays where it is
    let second = challenge(&mut w, &mut b);
    let mut none = [0u8; RECV_BUF];
    b.send(w.now, server, &transport::rebind(9, first ^ 1, second));
    w.run(40);
    assert!(b.recv(w.now, &mut none, 0).is_none());
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.player_named("Ann").map(|p| p.addr), snap.counters.rebinds), (Some(home), 0));
    // Data under the new cookie before the Rebind opens no second connection either
    let mut early = transport::Endpoint::new(9, second, w.now);
    early.flush(w.now + 2000, &mut |d| b.send(w.now, server, d));
    w.run(40);
    assert_eq!(w.server.snapshot(w.now).players.len(), 1);
    // with the connection's cookie it moves, once; a repeat changes nothing
    for _ in 0..2 {
        b.send(w.now, server, &transport::rebind(9, first, second));
        w.run(40);
        let snap = w.server.snapshot(w.now);
        assert_eq!((snap.player_named("Ann").map(|p| p.addr), snap.counters.rebinds, snap.players.len()), (Some(away), 1, 1));
    }
    // the server now talks to the new address under the new cookie
    let got = b.recv(w.now, &mut none, 0).expect("data at the new address");
    assert!(matches!(transport::parse(&none[..got.len]), Ok(Datagram::Data { salt: 9, cookie, .. }) if cookie == second));
    assert!(w.log().contains(&format!("Ann moved from {home} to {away}")));
}

// ---- #7 phase 6b: the message of the day, the ban file, log levels ----

/// A folder of the test's own, gone with it.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!("motor-net-flow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create(name: &str) -> ClientMsg {
    ClientMsg::CreateSession { name: name.into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry }
}

fn motd(text: &str) -> ServerMsg {
    ServerMsg::Chat { from: None, text: text.into() }
}

/// The room comes first in `m`, and the line after it, once.
fn room_then_line(m: &[ServerMsg], line: &ServerMsg) -> bool {
    let (room, at) = (m.iter().position(|m| matches!(m, ServerMsg::Room(_))), m.iter().position(|m| m == line));
    matches!((room, at), (Some(r), Some(l)) if r < l) && m.iter().filter(|m| *m == line).count() == 1
}

#[test]
fn the_message_of_the_day_comes_after_the_room_once_for_each_player() {
    let mut w = World::new(ServerConfig { motd: "Welcome, drive clean!".into(), ..cfg() });
    let line = motd("Welcome, drive clean!");
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    let mut bob = w.client(2, who("Bob"), LinkOptions::default());
    let mut cat = w.client(3, who("Cat"), LinkOptions::default());
    // only looking at the list: nothing yet
    assert!(msgs(&w.pump(&mut ann, 200)).is_empty());
    ann.send(create("room"));
    let m = msgs(&w.pump(&mut ann, 200));
    assert!(room_then_line(&m, &line), "the room, then the line: {m:?}");
    // a player who joins gets it too, and the one already there does not get it again
    bob.send(ClientMsg::JoinSession { id: 1, password: String::new(), car: 2 });
    let m = msgs(&w.pump(&mut bob, 200));
    assert!(room_then_line(&m, &line), "{m:?}");
    assert!(!msgs(&ann.poll(w.now)).contains(&line));
    // a join that is refused gets no greeting
    cat.send(ClientMsg::JoinSession { id: 1, password: "wrong".into(), car: 3 });
    let m = msgs(&w.pump(&mut cat, 200));
    assert_eq!(m, [ServerMsg::Refuse(Reason::WrongPassword)]);
}

#[test]
fn no_message_of_the_day_by_default() {
    let mut w = World::new(cfg());
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    ann.send(create("room"));
    let m = msgs(&w.pump(&mut ann, 200));
    assert!(m.iter().any(|m| matches!(m, ServerMsg::Room(_))) && !m.iter().any(|m| matches!(m, ServerMsg::Chat { .. })), "{m:?}");
}

#[test]
fn bans_are_kept_in_the_ban_file_and_read_back_by_the_next_server() {
    use motor_net::bans;
    let dir = TempDir::new("bans");
    let path = dir.0.join("bans.txt");
    let (one, two) = (MemNet::addr(1).ip(), MemNet::addr(2).ip());
    let mut w = World::new(ServerConfig { ban_file: Some(path.clone()), ..cfg() });
    assert_eq!(w.server.admin(w.now, Admin::Ban(one)), Ok(format!("banned {one} (0 connections dropped)")));
    assert_eq!(bans::load(&path).unwrap(), [one]);
    assert!(w.server.admin(w.now, Admin::Ban(two)).is_ok());
    assert_eq!(bans::load(&path).unwrap(), [one, two]);
    assert!(w.server.admin(w.now, Admin::Unban(two)).is_ok());
    assert_eq!(bans::load(&path).unwrap(), [one]);
    // an unban that is refused changes nothing
    assert!(w.server.admin(w.now, Admin::Unban(two)).is_err());
    // the next server starts from the file: the banned address gets no answer, another does
    let mut next = World::new(ServerConfig { bans: bans::load(&path).unwrap(), ban_file: Some(path.clone()), ..cfg() });
    assert_eq!(next.server.snapshot(next.now).banned, [one]);
    let mut banned = next.client(1, who("Ann"), LinkOptions::default());
    assert_eq!(next.pump(&mut banned, 11_000), [Event::Disconnected(Reason::Timeout)]);
    let mut free = next.client(2, who("Bob"), LinkOptions::default());
    assert!(matches!(next.pump(&mut free, 300)[..], [Event::Connected { .. }]));
}

#[test]
fn a_ban_that_cannot_be_saved_still_holds_and_says_so() {
    let dir = TempDir::new("nosave");
    let mut w = World::new(ServerConfig { ban_file: Some(dir.0.join("no-such-folder").join("bans.txt")), ..cfg() });
    let ip = MemNet::addr(1).ip();
    let answer = w.server.admin(w.now, Admin::Ban(ip)).unwrap();
    assert!(answer.starts_with(&format!("banned {ip} (0 connections dropped); WARNING: the ban list could not be written to ")), "{answer}");
    assert_eq!(w.server.snapshot(w.now).banned, [ip], "the ban is in force");
    let lines = w.server.drain_log();
    assert!(lines.iter().any(|l| l.warn && l.text.contains("the ban list could not be written")), "{lines:?}");
}

#[test]
fn log_lines_say_how_loud_they_are() {
    let mut w = World::new(cfg());
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    ann.send(create("room"));
    w.pump(&mut ann, 200);
    assert!(w.server.admin(w.now, Admin::Say("hello".into())).is_ok());
    let lines = w.server.drain_log();
    let level = |needle: &str| lines.iter().find(|l| l.text.contains(needle)).map(|l| (l.verbose, l.warn)).unwrap_or_else(|| panic!("no line with {needle}: {lines:?}"));
    // who connects and what the rooms do is the normal log; the operator's commands show in a quiet one too
    assert_eq!(level("Ann (1) connected from"), (false, false));
    assert_eq!(level("opened session 1"), (false, false));
    assert_eq!(level("admin: said to 1 players"), (false, true));
    assert_eq!(level("passed the handshake"), (true, false));
}

/// #412: the owner records, a player fetches the recording after the results: the parts come paced, in order, and
/// make up a tape with every car.
#[test]
fn a_recorded_race_is_fetched_whole_and_paced() {
    use motor_net::tape::Tape;
    let rate = 32 * 1024;
    let mut w = World::new(ServerConfig { tape_rate: rate, ..cfg() });
    for i in 0..3 {
        let p = plan(i, 3);
        w.add(FakePlan { record: (i == 0).then(|| "night run".into()), fetch_tape: i == 2, ..p }, LinkOptions::default());
    }
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    check_results(&w, 3);
    // the owner was told when switching; everybody sees it in the room
    assert!(w.racers[0].chat.iter().any(|(from, t)| from.is_none() && t == "RACE RECORDING ON"));
    assert!(w.racers.iter().all(|r| r.client.room().and_then(|room| room.record.as_deref()) == Some("night run")));
    // everybody is told; the fetch is the last player's
    let ready = w.racers[2].tape_ready.expect("TapeReady");
    assert!(w.racers.iter().all(|r| r.tape_ready == Some(ready)));
    let asked = w.now;
    assert!(w.run_until(30_000, |w| w.racers[2].tape.is_some()), "failed: {:?}", w.racers[2].tape_failed);
    let bytes = w.racers[2].tape.clone().unwrap();
    assert_eq!(bytes.len(), ready.1 as usize);
    // a window's worth may go at once, the rest at the rate
    let floor_ms = (bytes.len().saturating_sub(motor_net::server::TAPE_WINDOW * TAPE_CHUNK) as u64 * 1000) / u64::from(rate);
    assert!(w.now - asked >= floor_ms, "{} bytes in {} ms", bytes.len(), w.now - asked);
    assert!(w.racers[2].tape_progress as usize >= bytes.len() / TAPE_CHUNK - 1);
    let t = Tape::decode(&bytes).unwrap();
    assert_eq!((t.race, t.track, t.laps, t.name.as_str(), t.cars.len()), (1, 2, 3, "night run", 3));
    for (slot, c) in t.cars.iter().enumerate() {
        let r = w.racers.iter().find(|r| r.slot == Some(slot as u8)).unwrap();
        assert_eq!((Some(c.player), c.car), (r.player, r.plan.car));
        assert!(c.states.len() > 200, "slot {slot}: {} states", c.states.len());
    }
    assert!(w.log().contains("P3 (3) fetches recording 1"));
    assert!(w.server.snapshot(w.now).sessions[0].record);
}

/// #563: with a race archive the finished recording is handed out once (`drain_tapes`) for the archive to keep;
/// without one nothing piles up.
#[test]
fn a_finished_recording_goes_to_the_archive_only_when_there_is_one() {
    use motor_net::archive;
    let tmp = TempDir::new("archive");
    for dir in [None, Some(tmp.0.join("races"))] {
        let mut w = World::new(ServerConfig { record_dir: dir.clone(), ..cfg() });
        for i in 0..2 {
            let p = plan(i, 2);
            w.add(FakePlan { record: (i == 0).then(|| "duel".into()), ..p }, LinkOptions::default());
        }
        assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
        let got = w.server.drain_tapes();
        let Some(dir) = dir else {
            assert!(got.is_empty());
            continue;
        };
        assert_eq!(got.len(), 1);
        let f = &got[0];
        assert_eq!((f.race, f.name.as_str()), (1, "duel"));
        assert!(w.server.drain_tapes().is_empty(), "handed out once");
        // what the archive keeps is the tape the players fetch
        let (file, _) = archive::keep(&dir, 2, f, 1_794_903_828).unwrap();
        assert_eq!(file, "20261117-082348-duel.MHNT");
        let listed = archive::list(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].info.track, listed[0].info.laps, listed[0].info.cars.len()), (2, 3, 2));
        let bytes = std::fs::read(dir.join(&file)).unwrap();
        assert_eq!(motor_net::tape::Tape::decode(&bytes).map(|t| t.race), Ok(1));
        assert_eq!(bytes[..], f.tape[..]);
    }
}

#[test]
fn a_recording_is_only_for_its_room_and_a_server_may_not_record() {
    let mut w = World::new(cfg());
    let mut ann = w.client(1, who("Ann"), LinkOptions::default());
    w.pump(&mut ann, 100);
    assert!(ann.server_records());
    // in no room, and in a room without that recording
    ann.fetch_tape(1);
    assert!(w.pump(&mut ann, 100).contains(&Event::TapeFailed(1)));
    ann.send(ClientMsg::CreateSession { name: "room".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut ann, 100);
    ann.fetch_tape(7);
    assert!(w.pump(&mut ann, 100).contains(&Event::TapeFailed(7)));
    assert_eq!(ann.fetching(), None);
    // a server that does not record says so at the welcome, and refuses the switch
    let mut w = World::new(ServerConfig { record: motor_net::session::RecordCfg { on: false, ..Default::default() }, ..cfg() });
    let mut bob = w.client(1, who("Bob"), LinkOptions::default());
    bob.send(ClientMsg::CreateSession { name: "room".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry });
    w.pump(&mut bob, 100);
    assert!(!bob.server_records());
    bob.send(ClientMsg::SetRecord(Some("x".into())));
    assert_eq!(said(&w.pump(&mut bob, 100)), [ServerMsg::Refuse(Reason::NoRecording)]);
    assert_eq!(bob.room().unwrap().record, None);
}

/// The ids a vanished fake player's game would have kept for a rejoin (#554): session, seat token, player, slot.
fn seat_of(r: &FakeRacer) -> (SessionId, u64, PlayerId, u8) {
    (r.client.room().expect("a room").id, r.client.seat().expect("a seat token"), r.player.unwrap(), r.slot.unwrap())
}

#[test]
fn a_restarted_game_takes_its_seat_back() {
    // P4's game dies three seconds into the race and is started again 10 s later (the old connection is still held)
    // or 40 s later (the connection is gone, the seat is parked); it comes back from another address
    for away_ms in [10_000u64, 40_000] {
        let mut w = long_race(|_| LinkOptions::default());
        w.racers[3].plan.vanish_at_ms = Some(3000);
        assert!(w.run_until(60_000, |w| w.racers[3].stage == FakeStage::Gone(Reason::Timeout)), "{:?}", w.stages());
        let go = w.racers[0].go_ms.unwrap();
        let (id, token, player, slot) = seat_of(&w.racers[3]);
        assert!(w.run_until(60_000, |w| w.now >= go + 3000 + away_ms));
        let room = w.racers[0].client.room().unwrap().clone();
        assert!(room.players[3].away() && room.players[3].racing, "{room:?}");
        let client = w.client(40, who("P4"), LinkOptions::default());
        w.racers[3] = FakeRacer::new(client, FakePlan { rejoin: Some((id, token)), vanish_at_ms: None, ..w.racers[3].plan.clone() });
        assert!(w.run_until(120_000, |w| w.racers.iter().all(FakeRacer::done)), "after {away_ms}: {:?}\n{}", w.stages(), w.log());
        // the race as it stood: the same player and car, the start, its own last state, no laps yet
        let p4 = &w.racers[3];
        assert_eq!((p4.player, p4.slot, p4.go_ms, p4.client.player()), (Some(player), Some(slot), Some(go), Some(player)));
        let Some(ServerMsg::Resync { go_ms, cars, own, .. }) = &p4.resync else { panic!("no resync") };
        assert_eq!((*go_ms, cars.len(), cars[usize::from(slot)].laps, cars[usize::from(slot)].here), (Some(go), 4, 0, true));
        assert!(own.is_some_and(|b| (2900.0..=3000.0).contains(&StateBody::from_bytes(&b).clock_ms)), "{own:?}");
        assert_ne!(p4.client.seat(), Some(token), "a new token");
        // it finished at its own time like everybody, and nobody saw it go out
        check_long(&w);
        let snap = w.server.snapshot(w.now);
        assert_eq!(snap.counters.rejoins, 1);
        assert_eq!(snap.player_named("P4").map(|p| (p.id, p.addr)), Some((player, MemNet::addr(40))));
        let log = w.log();
        assert!(log.contains(&format!("P4 ({player}) rejoined session {id} from {}", MemNet::addr(40))), "{log}");
        assert_eq!(log.contains("the seat in the race is held for"), away_ms > 30_000, "{log}");
    }
}

#[test]
fn a_held_seat_ends_with_its_time_or_the_race() {
    // the hold is over before the race (40 s from the last word): the car goes out then, the race ends without it
    let mut w = long_race_on(ServerConfig { version: "test".into(), seed: Some(1), rejoin_ms: 40_000, ..Default::default() }, |_| LinkOptions::default());
    w.racers[3].plan.vanish_at_ms = Some(3000);
    assert!(w.run_until(120_000, |w| w.racers[..3].iter().all(FakeRacer::done)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    let rows = w.racers[0].results.clone().unwrap();
    assert_eq!(rows.iter().map(|r| r.outcome).collect::<Vec<_>>(), [Outcome::Finished, Outcome::Finished, Outcome::Finished, Outcome::Left]);
    assert_eq!(w.racers[0].outs_seen, [w.racers[3].slot.unwrap()]);
    assert!((go + 42_900..go + 43_300).contains(&w.now), "ended {} ms after GO", w.now - go);
    let log = w.log();
    assert!(log.contains("P4 (4) did not come back: the held seat is given up"), "{log}");
    // the race is over before the hold (90 s): the car is still in it, not finished, and the seat goes with the results
    let mut w = long_race(|_| LinkOptions::default());
    w.racers[3].plan.vanish_at_ms = Some(3000);
    assert!(w.run_until(150_000, |w| w.racers[..3].iter().all(FakeRacer::done)), "{:?}", w.stages());
    let go = w.racers[0].go_ms.unwrap();
    let rows = w.racers[0].results.clone().unwrap();
    assert_eq!(rows.iter().map(|r| r.outcome).collect::<Vec<_>>(), [Outcome::Finished, Outcome::Finished, Outcome::Finished, Outcome::Running]);
    assert!(w.racers[0].outs_seen.is_empty());
    // the finish timeout after P1's finish (5 laps of 6 s)
    assert!((go + 89_900..go + 90_300).contains(&w.now), "ended {} ms after GO", w.now - go);
    w.run(100);
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.players.len(), snap.sessions[0].members.len()), (3, 3));
    let log = w.log();
    assert!(log.contains("P4 (4) is gone: connection timed out; the seat in the race is held for 60 s") && log.contains("P4 (4) has no race to come back to"), "{log}");
}

#[test]
fn a_rejoin_needs_a_seat_that_is_held() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    w.add(plan(0, 2), LinkOptions::default());
    w.add(FakePlan { vanish_at_ms: Some(1000), ..plan(1, 2) }, LinkOptions::default());
    assert!(w.run_until(60_000, |w| w.racers[1].stage == FakeStage::Gone(Reason::Timeout)), "{:?}", w.stages());
    let (id, token, player, _) = seat_of(&w.racers[1]);
    let mut c = w.client(41, who("Restarted"), LinkOptions::default());
    w.pump(&mut c, 200);
    // a wrong token, the right one for another session: no seat; the room is not told anything
    for (id, token) in [(id, token ^ 1), (id + 1, token), (id, 0)] {
        c.send(ClientMsg::Rejoin { id, token });
        assert_eq!(said(&w.pump(&mut c, 200)), [ServerMsg::Refuse(Reason::NoSeat)]);
    }
    assert!(c.room().is_none() && c.player() != Some(player));
    // the right one: the seat, the room, the race
    c.send(ClientMsg::Rejoin { id, token });
    let got = msgs(&w.pump(&mut c, 200));
    assert!(matches!(got.as_slice(), [ServerMsg::Seat { .. }, ServerMsg::Room(r), ServerMsg::Resync { player: p, .. }] if *p == player && !r.players[1].away()), "{got:?}");
    assert_eq!((c.player(), c.room().map(|r| r.id)), (Some(player), Some(id)));
    // the old token is spent, and a game in a session cannot rejoin another seat
    let mut d = w.client(42, who("Other"), LinkOptions::default());
    w.pump(&mut d, 200);
    d.send(ClientMsg::Rejoin { id, token });
    assert_eq!(said(&w.pump(&mut d, 200)), [ServerMsg::Refuse(Reason::NoSeat)]);
    c.send(ClientMsg::Rejoin { id, token: c.seat().unwrap() });
    assert_eq!(said(&w.pump(&mut c, 200)), [ServerMsg::Refuse(Reason::NotNow)]);
    // the player is who it was: the room shows the old name, not the restarted game's
    let snap = w.server.snapshot(w.now);
    assert_eq!(snap.player_named("P2").map(|p| (p.id, p.addr)), Some((player, MemNet::addr(41))));
    assert!(w.log().contains(&format!("P2 ({player}) rejoined session {id}")));
}

#[test]
fn a_held_seat_can_be_kicked() {
    // the owner kicks a parked seat, the operator another; neither can be taken back
    let mut w = World::new(ServerConfig { limits: many_joins(), ..cfg() });
    for i in 0..3 {
        w.add(FakePlan { vanish_at_ms: (i > 0).then_some(1000), ..plan(i, 3) }, LinkOptions::default());
    }
    assert!(w.run_until(60_000, |w| w.racers[1..].iter().all(|r| r.stage == FakeStage::Gone(Reason::Timeout))), "{:?}", w.stages());
    let (id, t2, p2, s2) = seat_of(&w.racers[1]);
    let (_, t3, p3, s3) = seat_of(&w.racers[2]);
    let go = w.racers[0].go_ms.unwrap();
    assert!(w.run_until(60_000, |w| w.now >= go + 35_000), "past the seat timeout: both parked");
    assert_eq!(w.server.snapshot(w.now).players.iter().filter(|p| p.away).count(), 2);
    w.racers[0].client.send(ClientMsg::Kick(p2));
    assert_eq!(w.server.admin(w.now, Admin::Kick(p3)), Ok(format!("kicked P3 ({p3}), whose seat was held")));
    w.run(200);
    // the operator's kick is at once, the owner's comes over the wire
    assert_eq!(w.racers[0].outs_seen, [s3, s2]);
    let mut c = w.client(41, who("Back"), LinkOptions::default());
    w.pump(&mut c, 200);
    for token in [t2, t3] {
        c.send(ClientMsg::Rejoin { id, token });
        assert_eq!(said(&w.pump(&mut c, 200)), [ServerMsg::Refuse(Reason::NoSeat)]);
    }
    let snap = w.server.snapshot(w.now);
    assert_eq!((snap.players.len(), snap.sessions[0].members.len()), (2, 1));
    assert!(w.log().contains(&format!("P2 ({p2}), whose seat was held, was kicked from session {id} by its owner")));
}

// ---- the weekly challenge (#578 phase 3) ----

/// 00:00 UTC of `day`, ms since 1970.
fn at(day: &str) -> u64 {
    Day::parse(day).unwrap().start_ms()
}

/// A server with the weekly challenge: `attempts` a day, a grace of 20 s, its files read from `dir` (none: from nothing).
fn weekly(attempts: u32, dir: Option<&std::path::Path>) -> ServerConfig {
    let daily = DailyCfg { on: true, dir: dir.map(|d| d.to_path_buf()), attempts, bank: attempts * 3, grace_ms: 20_000, ..DailyCfg::default() };
    ServerConfig { daily, daily_files: dir.map(|d| store::open(d).unwrap()).unwrap_or_default(), ..cfg() }
}

/// A player with a key of its own, whose game has the default tuning and the 1998 install's files (its times are
/// official, #864).
fn keyed(name: &str, key: u8) -> Identity {
    let fp = motor_net::known::Known::get().install(DEFAULT_TUNE, 0);
    Identity { key: [key; KEY_BYTES], fp, ..who(name) }
}

fn runner(lap_ms: u32, daily: DailyPlan) -> FakePlan {
    FakePlan { daily: Some(daily), lap_ms, ..Default::default() }
}

/// The table rows of the newest page of `kind` a fake was sent: (name, time, me).
fn table(r: &FakeRacer, kind: TableKind) -> Vec<(String, Option<u32>, bool)> {
    r.tables.iter().rev().find(|t| t.kind == kind).map(|t| t.rows.iter().map(|x| (x.name.clone(), x.ms, x.me)).collect()).unwrap_or_default()
}

/// Two players in the weekly room drive their runs 20 s apart on one track: each sees the other's car on its own race
/// clock (the relay moved it), lap times count as attempts, a respawn voids one, and the card, the seats and the tables
/// say so; the session list and the status page show the room.
#[test]
fn weekly_runs_share_the_track_from_their_own_starts() {
    let mut w = World::new(weekly(10, None));
    w.utc = at("2026-11-18") + 10 * 3_600_000;
    let ann = w.add_as(keyed("Ann", 1), runner(3000, DailyPlan::default()));
    let bob = w.add_as(keyed("Bob", 2), runner(3100, DailyPlan { start_at_ms: 21_000, respawn_lap: Some(3), ..DailyPlan::default() }));
    // Ann drives first; Bob's grid already has her in seat 0
    assert!(w.run_until(60_000, |w| w.racers[bob].stage == FakeStage::Driving && w.racers[bob].race_clock(w.now).is_some_and(|c| c > 2000.0)), "{:?}", w.stages());
    let (a, b) = (&w.racers[ann], &w.racers[bob]);
    assert_eq!((a.slot, b.slot, b.grid[0].player, a.grid[1].player), (Some(0), Some(1), a.player.unwrap(), 0));
    assert_eq!(a.stage, FakeStage::Driving, "the runs overlap");
    let gap = b.go_ms.unwrap() - a.go_ms.unwrap();
    assert!((19_000..23_000).contains(&gap), "{gap} ms apart");
    // Bob sees Ann's car where her clock is now, said on his race clock: about his own, not 20 s ahead of it
    let (seen, mine) = (b.newest_clock[0], b.race_clock(w.now).unwrap());
    assert!((seen - mine).abs() < 150.0, "Ann's state at {seen} ms of Bob's clock, which is at {mine}");
    assert!((a.newest_clock[1] - a.race_clock(w.now).unwrap()).abs() < 150.0, "and Bob's on Ann's");
    // both seats are taken, with the week and the laps
    let seats = &w.racers[ann].seats;
    assert_eq!(seats.iter().filter(|s| s.player != 0).count(), 2);
    assert_eq!((seats[1].name.as_str(), seats[1].week, seats[1].laps), ("Bob", 47, 11));
    // the session list starts with the room, the status page has it
    let mut c = w.client(9, who("Look"), LinkOptions::default());
    c.send(ClientMsg::ListSessions);
    let list = msgs(&w.pump(&mut c, 300));
    let Some(ServerMsg::Sessions { entries, .. }) = list.iter().find(|m| matches!(m, ServerMsg::Sessions { .. })) else { panic!("{list:?}") };
    assert_eq!((entries[0].id, entries[0].name.as_str(), entries[0].players, entries[0].phase), (DAILY_ID, DAILY_NAME, 2, Phase::Racing));
    // a player without a key stays out
    c.send(ClientMsg::JoinSession { id: DAILY_ID, password: String::new(), car: 0 });
    assert!(said(&w.pump(&mut c, 300)).contains(&ServerMsg::Refuse(Reason::DailyOff)));
    let json = motor_net::web::status_json(&w.server.snapshot(w.now));
    assert!(json.contains(r#""daily":{"week":"2026-W47","#) && json.contains(r#""weather":""#) && json.contains(r#""members":2,"#) && json.contains(r#""name":"Bob","laps_done":"#), "{json}");
    // both runs to their end
    assert!(w.run_until(60_000, |w| w.racers[ann].done() && w.racers[bob].done()), "{:?}", w.stages());
    // the cards are looked at again within 5 s: Ann's says Bob is off the track too
    w.run(5500);
    let (a, b) = (&w.racers[ann], &w.racers[bob]);
    let times = |r: &FakeRacer| r.runs_over[0].attempts.iter().map(|x| (x.ms, x.void)).collect::<Vec<_>>();
    assert_eq!((a.runs_over[0].why, a.runs_over[0].laps, a.runs_over[0].laps_done), (RunEnd::Done, 11, 11));
    assert_eq!(times(a), vec![(3000, None); 10]);
    let mut bobs = vec![(3100, None); 10];
    bobs[1].1 = Some(Void::Respawn);
    assert_eq!(times(b), bobs, "the respawn on lap 3 voids attempt 2");
    // THIS WEEK as each sees it, and the cards
    assert_eq!(table(a, TableKind::Week), [("Ann".into(), Some(3000), true), ("Bob".into(), Some(3100), false)]);
    assert_eq!(table(b, TableKind::Week)[1], ("Bob".into(), Some(3100), true));
    let card = a.card.clone().unwrap();
    assert_eq!((card.week, card.per_day, card.available, card.used_today, card.best_ms, card.official), (47, 10, 0, 10, Some(3000), true));
    assert_eq!((card.rank, card.ranked, card.leader_gap_ms, card.on_track), (Some(1), 2, Some(100), 0));
    assert!(a.seats.iter().all(|s| s.player == 0), "the seats are free");
    let log = w.log();
    for line in ["Ann (1) entered the weekly room", "weekly: Ann starts a run in seat 0: 10 attempts", "weekly: Bob's run ends (Done): 10 of 10 attempts, best 0:03.100", "Look (3) was not let into the weekly room"] {
        assert!(log.contains(line), "no \"{line}\" in the log:\n{log}");
    }
}

/// #835 phase 4: with `Upload On` and a pinned reference, each official weekly lap becomes one report of its own
/// (`weekly`, one row, one lap, the lap's tape as the recording), with the profile the game sent; a game that sent none
/// (Bob, a bot) is not reported, and the log says so.
#[test]
fn official_weekly_laps_become_reports() {
    let mut cfg = weekly(10, None);
    (cfg.name, cfg.upload, cfg.upload_dir) = ("Test srv".into(), true, Some("outbox".into()));
    let mut w = World::new(cfg);
    w.utc = at("2026-11-18") + 10 * 3_600_000;
    let profile = Profile { team: "ABC".into(), manual: true, controller: Controller::Pad, paint: [[1, 2, 3], [4, 5, 6], [7, 8, 9]] };
    let later = DailyPlan { start_at_ms: 3000, quit_after_laps: Some(4), ..DailyPlan::default() };
    let ann = w.add_as(keyed("Ann", 1), FakePlan { profile: Some(profile), ..runner(3000, later) });
    let bob = w.add_as(keyed("Bob", 2), runner(3100, DailyPlan { quit_after_laps: Some(3), ..later }));
    assert!(w.run_until(2500, |w| w.racers.iter().all(|r| r.player.is_some())));
    let pin = w.racers[ann].player.unwrap();
    assert!(w.server.admin(w.now, Admin::DailyPin(pin)).is_ok());
    let mut jobs = Vec::new();
    assert!(
        w.run_until(90_000, |w| w.racers[ann].done() && w.racers[bob].done() && !w.racers[ann].runs_over.is_empty() && !w.racers[bob].runs_over.is_empty()),
        "{:?}",
        w.stages()
    );
    w.run(200);
    jobs.extend(w.server.drain_uploads());
    let track = w.racers[ann].card.as_ref().unwrap().track;
    let reports: Vec<_> = jobs.iter().map(|j| &j.0).collect();
    assert_eq!(reports.len(), 3, "Ann's 3 attempts (out during the 4th), none of Bob's: {reports:?}");
    for r in &reports {
        assert_eq!((r.server.as_str(), r.mode, r.laps, r.track, r.rows.len()), ("Test srv", upload::Mode::Weekly, 1, track, 1));
        let row = &r.rows[0];
        assert_eq!((row.position, row.name.as_str(), row.team.as_str(), row.gearbox.as_str(), row.controller.as_str()), (1, "Ann", "ABC", "manual", "gamepad"));
        assert_eq!((row.status, row.race_ms, row.best_lap_ms, row.best_lap_start_ms, row.car_colours[2]), (upload::Status::Finished, 3000, 3000, 0, [7, 8, 9]));
        let tape = motor_net::tape::Tape::decode(r.recording.as_deref().expect("the lap's tape")).unwrap();
        assert_eq!((tape.laps, tape.race, tape.cars.len(), tape.cars[0].name.as_str()), (1, 3000, 1, "Ann"));
        assert!(tape.cars[0].states.len() > 10);
        assert!(r.render().contains(r#""mode":"weekly","#));
    }
    assert_eq!(reports.iter().map(|r| r.id.as_str()).collect::<std::collections::BTreeSet<_>>().len(), 3, "a fresh id each");
    let log = w.log();
    assert!(log.contains("upload: weekly lap of Bob not reported: its game sent no profile"), "{log}");
}

/// A player's 10 attempts of a day last over two visits, also across a restart of the server from its files: 4 used
/// (the 4th left halfway), 6 the next time, then none. Another key cannot take the name.
#[test]
fn attempts_last_over_two_visits_and_a_restart() {
    let dir = std::env::temp_dir().join(format!("motor-net-flow-weekly-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = |w: &mut World| {
        for f in w.server.drain_daily() {
            f.run(&dir).unwrap();
        }
    };
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::new(weekly(10, Some(&dir)));
    w.utc = wed;
    // visit 1: the out lap and 3 attempts, then out during the 4th
    let ann = w.add_as(keyed("Ann", 1), runner(3000, DailyPlan { quit_after_laps: Some(4), ..DailyPlan::default() }));
    assert!(w.run_until(60_000, |w| w.racers[ann].done()), "{:?}", w.stages());
    let r = &w.racers[ann];
    assert_eq!((r.runs_over[0].why, r.runs_over[0].attempts.len(), r.laps_seen.len()), (RunEnd::Quit, 3, 0));
    w.run(100);
    let card = w.racers[ann].card.clone().unwrap();
    assert_eq!((card.available, card.used_today, card.best_ms), (6, 4, Some(3000)), "the 4th was used when it started");
    save(&mut w);
    drop(w);
    // the server restarts from its files; visit 2 that afternoon
    let mut w = World::new(weekly(10, Some(&dir)));
    w.utc = wed + 4 * 3_600_000;
    let ann = w.add_as(keyed("Ann", 1), runner(2900, DailyPlan::default()));
    assert!(w.run_until(5000, |w| w.racers[ann].card.is_some()));
    let again = w.racers[ann].card.clone().unwrap();
    assert_eq!((again.week, again.track, again.car, again.available), (card.week, card.track, card.car, 6), "the same week, 6 left");
    assert!(w.run_until(60_000, |w| w.racers[ann].done()), "{:?}", w.stages());
    assert_eq!((w.racers[ann].runs_over[0].why, w.racers[ann].runs_over[0].attempts.len()), (RunEnd::Done, 6));
    w.run(100);
    let card = w.racers[ann].card.clone().unwrap();
    assert_eq!((card.available, card.used_today, card.best_ms, card.rank), (0, 10, Some(2900), Some(1)));
    // the 11th is refused
    w.racers[ann].start_run();
    w.run(300);
    assert_eq!(w.racers[ann].refusals, [Reason::NoAttempts]);
    // another key with her name stays out, also in another case
    let thief = w.add_as(keyed("ann", 2), runner(2000, DailyPlan::default()));
    w.run(1000);
    assert_eq!(w.racers[thief].stage, FakeStage::Gone(Reason::NameTaken));
    save(&mut w);
    let files = store::open(&dir).unwrap();
    assert_eq!((files.players.len(), files.weeks.len(), files.books.len()), (1, 1, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #865: a server with `ReserveNames On` and its keys and claims in `dir` (the weekly challenge off unless `weekly`).
fn reserving(dir: &std::path::Path, weekly_on: bool) -> ServerConfig {
    let daily = DailyCfg { on: weekly_on, dir: Some(dir.to_path_buf()), ..DailyCfg::default() };
    ServerConfig { reserve_names: true, daily, daily_files: store::open(dir).unwrap(), ..cfg() }
}

/// #865: what a new game at node `n` with identity `id` is told in its first 300 ms (its client is dropped).
fn door(w: &mut World, n: u16, id: Identity) -> Vec<Event> {
    let mut c = w.client(n, id, LinkOptions::default());
    w.pump(&mut c, 300)
}

fn let_in(events: &[Event]) -> bool {
    matches!(events, [Event::Connected { .. }, ..])
}

/// #865: with ReserveNames a name belongs to the first key that uses it, in every room, with the weekly challenge off:
/// another key or no key is refused at the door, `Player` is everybody's, a name the game cannot type is refused, the
/// claim survives a restart and `daily release` frees it. Without the setting anybody is anybody, as before.
#[test]
fn reserved_names_belong_to_their_first_key() {
    let dir = TempDir::new("reserve");
    let save = |w: &mut World| {
        for f in w.server.drain_daily() {
            f.run(&dir.0).unwrap();
        }
    };
    let mut w = World::new(reserving(&dir.0, false));
    w.utc = at("2026-12-08") + 10 * 3_600_000;
    assert!(let_in(&door(&mut w, 1, keyed("Ann", 1))));
    // the same key again (a second game, or a restart while the old connection waits out its silence)
    assert!(let_in(&door(&mut w, 2, keyed("Ann", 1))));
    // another key, in another case and with spaces; no key at all
    assert_eq!(door(&mut w, 3, keyed(" aNN ", 2)), [Event::Disconnected(Reason::NameTaken)]);
    assert_eq!(door(&mut w, 4, who("Ann")), [Event::Disconnected(Reason::NameTaken)]);
    // a free name without a key is let in and claims nothing; the default name is everybody's
    assert!(let_in(&door(&mut w, 5, who("Zed"))));
    assert!(let_in(&door(&mut w, 6, keyed("Zed", 3))), "the key that comes first with it has it");
    assert!(let_in(&door(&mut w, 7, keyed("Player", 4))) && let_in(&door(&mut w, 8, keyed("player", 5))));
    // letters the game's name field does not take
    assert_eq!(door(&mut w, 9, keyed("Żaneta", 6)), [Event::Disconnected(Reason::BadName)]);
    let log = w.log();
    assert!(log.contains("refused: the name aNN belongs to another player key"), "{log}");
    save(&mut w);
    let players = store::open(&dir.0).unwrap().players;
    assert_eq!(players.len(), 2, "Ann and Zed; nobody holds Player");
    drop(w);
    // the server restarts from its files: the claim holds; the admin frees it and the other key may take it
    let mut w = World::new(reserving(&dir.0, false));
    w.utc = at("2026-12-09");
    assert_eq!(door(&mut w, 1, keyed("Ann", 2)), [Event::Disconnected(Reason::NameTaken)]);
    assert!(let_in(&door(&mut w, 2, keyed("Ann", 1))));
    assert_eq!(w.server.admin(w.now, Admin::DailyRelease("ann".into())), Ok("the name \"ann\" is free".into()));
    assert!(w.server.admin(w.now, Admin::DailyRelease("ann".into())).is_err(), "nobody holds it now");
    assert!(let_in(&door(&mut w, 3, keyed("Ann", 2))));
    assert_eq!(door(&mut w, 4, keyed("Ann", 1)), [Event::Disconnected(Reason::NameTaken)], "it is the other key's now");
    save(&mut w);
    drop(w);
    // with the weekly challenge on the same file is the weekly's: refused at the door, not only in the weekly room
    let mut w = World::new(reserving(&dir.0, true));
    w.utc = at("2026-12-09") + 3_600_000;
    assert_eq!(door(&mut w, 1, keyed("Ann", 1)), [Event::Disconnected(Reason::NameTaken)]);
    assert!(let_in(&door(&mut w, 2, keyed("Ann", 2))));
    // a server without the setting lets anybody be anybody
    let mut w = World::new(cfg());
    assert!(let_in(&door(&mut w, 1, keyed("Ann", 1))) && let_in(&door(&mut w, 2, keyed("Ann", 2))) && let_in(&door(&mut w, 3, keyed("Żaneta", 3))));
}

/// #865 phase 2: what a new game at node `n` is told in its first 300 ms, and the code of a NAME TAKEN refusal.
fn door_code(w: &mut World, n: u16, id: Identity) -> (Vec<Event>, Option<String>) {
    let mut c = w.client(n, id, LinkOptions::default());
    let events = w.pump(&mut c, 300);
    (events, c.refusal_code().map(str::to_owned))
}

/// #865 phase 2: a player who lost `player.key` gets a code with NAME TAKEN; the admin lists it and moves the name to
/// the new key, which then has the old one's weekly attempts and best lap, while the old key is out, also after a
/// restart. A move is refused for an unknown code and for a key with a name of its own. A name whose claim lapsed and
/// that another key took over is merged with the old player's history the same way.
#[test]
fn a_lost_key_gets_its_name_back_through_the_admin() {
    let dir = TempDir::new("move");
    let save = |w: &mut World| {
        for f in w.server.drain_daily() {
            f.run(&dir.0).unwrap();
        }
    };
    let server = || ServerConfig { reserve_names: true, ..weekly(10, Some(&dir.0)) };
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::new(server());
    w.utc = wed;
    // Ann drives 3 attempts and leaves during the 4th; Eve and Bob come too
    let ann = w.add_as(keyed("Ann", 1), runner(3000, DailyPlan { quit_after_laps: Some(4), ..DailyPlan::default() }));
    assert!(w.run_until(60_000, |w| w.racers[ann].done()), "{:?}", w.stages());
    w.run(100);
    let card = w.racers[ann].card.clone().unwrap();
    assert_eq!((card.available, card.best_ms), (6, Some(3000)));
    assert!(let_in(&door(&mut w, 50, keyed("Eve", 5))) && let_in(&door(&mut w, 51, keyed("Bob", 3))));
    // Ann's new PC has a new key: refused, with a code, which the admin sees; a keyless game gets no code
    let (events, code) = door_code(&mut w, 52, keyed("Ann", 9));
    assert_eq!(events, [Event::Disconnected(Reason::NameTaken)]);
    let code = code.expect("a code with NAME TAKEN");
    assert_eq!((code.len(), &code[4..5]), (9, "-"), "{code}");
    assert_eq!(door_code(&mut w, 53, who("Ann")).1, None);
    assert!(w.log().contains(&format!("refused: the name Ann belongs to another player key (code {code})")), "{}", w.log());
    let (_, eve_code) = door_code(&mut w, 54, keyed("Ann", 5));
    let codes = w.server.admin(w.now, Admin::NameCodes).unwrap();
    assert!(codes.contains(&format!("Ann  {code}  refused, ")), "{codes}");
    // the wrong code, Eve's key (she has a name of her own), then Ann's
    assert!(w.server.admin(w.now, Admin::NameMove("Ann".into(), "0000-0000".into())).unwrap_err().contains("no code"));
    assert!(w.server.admin(w.now, Admin::NameMove("Ann".into(), eve_code.unwrap())).unwrap_err().contains("holds the name \"Eve\""));
    let done = w.server.admin(w.now, Admin::NameMove("ann".into(), code.clone())).unwrap();
    assert!(done.starts_with("the name \"Ann\" is moved to the key of code"), "{done}");
    w.run(300);
    assert!(w.log().contains(&format!("Ann ({}) is gone: {}", w.racers[ann].player.unwrap(), Reason::Kicked)), "the old key's connection ends: {}", w.log());
    // the new key is Ann, with her attempts and best lap; the old one is out
    let again = w.add_as(keyed("Ann", 9), runner(3000, DailyPlan { quit_after_laps: Some(0), ..DailyPlan::default() }));
    assert!(w.run_until(5000, |w| w.racers[again].card.is_some()));
    let card = w.racers[again].card.clone().unwrap();
    assert_eq!((card.available, card.best_ms, card.rank), (6, Some(3000), Some(1)));
    assert_eq!(door_code(&mut w, 55, keyed("Ann", 1)), (vec![Event::Disconnected(Reason::NameTaken)], None), "a revoked key has no key, so no code");
    save(&mut w);
    drop(w);
    let files = store::open(&dir.0).unwrap();
    assert!(!files.aliases.is_empty() && files.players.len() == 3, "{files:?}");
    // a restart reads aliases.txt: still the new key's
    let mut w = World::new(server());
    w.utc = wed + 3_600_000;
    assert_eq!(door(&mut w, 1, keyed("Ann", 1)), [Event::Disconnected(Reason::NameTaken)]);
    assert!(let_in(&door(&mut w, 2, keyed("Ann", 9))));
    drop(w);
    // 91 days later Bob's claim has lapsed: key 4 takes the name over (logged with its code), the admin merges it
    let mut w = World::new(server());
    w.utc = wed + 91 * 86_400_000;
    let four = w.add_as(keyed("Bob", 4), runner(3000, DailyPlan { quit_after_laps: Some(0), ..DailyPlan::default() }));
    assert!(w.run_until(5000, |w| w.racers[four].player.is_some()));
    let log = w.log();
    let took = log.lines().find(|l| l.contains("names: Bob was free")).unwrap_or_else(|| panic!("{log}"));
    let code4 = took.split("code ").nth(1).unwrap()[..9].to_owned();
    assert!(w.server.admin(w.now, Admin::NameCodes).unwrap().contains(&format!("Bob  {code4}  took over a lapsed claim")));
    assert!(w.server.admin(w.now, Admin::NameMove("Bob".into(), code4)).is_ok());
    w.run(300);
    assert!(w.log().contains(&format!("Bob ({}) is gone: {}", w.racers[four].player.unwrap(), Reason::Kicked)), "it comes back as the old Bob: {}", w.log());
    assert!(let_in(&door(&mut w, 3, keyed("Bob", 4))));
    assert_eq!(door(&mut w, 4, keyed("Bob", 3)), [Event::Disconnected(Reason::NameTaken)]);
    save(&mut w);
    let files = store::open(&dir.0).unwrap();
    assert_eq!(files.players.holder("Bob", Day::from_unix_ms(w.utc)).map(|p| p.first), Some(Day::from_unix_ms(wed)), "the old Bob's row holds it");
    // the same with the weekly challenge off: the server writes both files itself
    let off = TempDir::new("move-off");
    let mut w = World::new(reserving(&off.0, false));
    w.utc = wed;
    assert!(let_in(&door(&mut w, 1, keyed("Ann", 1))));
    let code = door_code(&mut w, 2, keyed("Ann", 2)).1.unwrap();
    assert!(w.server.admin(w.now, Admin::NameMove("Ann".into(), code)).is_ok());
    for f in w.server.drain_daily() {
        f.run(&off.0).unwrap();
    }
    drop(w);
    let mut w = World::new(reserving(&off.0, false));
    w.utc = wed;
    assert!(let_in(&door(&mut w, 1, keyed("Ann", 2))));
    assert_eq!(door(&mut w, 2, keyed("Ann", 1)), [Event::Disconnected(Reason::NameTaken)]);
    // without names kept there are no codes
    let mut w = World::new(cfg());
    assert!(w.server.admin(w.now, Admin::NameCodes).is_err());
}

/// Nine drivers: the 9th waits for a seat and gets one when the first run ends. The admin's commands: the status, a
/// strike, a reroll that is too late, a pin, a release; and the room cannot be closed.
#[test]
fn the_ninth_driver_waits_and_the_admin_has_the_weekly_commands() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..weekly(2, None) });
    w.utc = at("2026-11-18") + 10 * 3_600_000;
    for i in 1..=9u8 {
        w.add_as(keyed(&format!("P{i}"), i), runner(3000 + 100 * u32::from(i), DailyPlan::default()));
    }
    assert!(w.run_until(30_000, |w| w.racers[..8].iter().all(|r| r.stage == FakeStage::Driving) && w.racers[8].roster.len() == 9), "{:?}", w.stages());
    let nine = w.racers[8].player.unwrap();
    let row = w.racers[8].roster.iter().find(|r| r.id == nine).unwrap();
    assert_eq!((row.spot, row.at, w.racers[8].stage), (DailySpot::Queued, 0, FakeStage::InRoom));
    assert!(w.racers[0].roster.iter().filter(|r| r.spot == DailySpot::Driving).count() == 8);
    // P1 is done first; P9 takes its seat
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    assert_eq!((w.racers[8].slot, w.racers[8].runs_over[0].why), (Some(0), RunEnd::Done));
    w.run(1500);
    let status = w.server.admin(w.now, Admin::Daily).unwrap();
    assert!(status.contains("this week: 9 drivers, 1. P1 0:03.100, 2. P2 0:03.200") && status.contains("room 9 of 32"), "{status}");
    assert!([", weather dry, ", ", weather light, ", ", weather heavy, "].iter().any(|w| status.contains(w)), "{status}");
    // P1's times are struck: P2 leads, and everybody's table says so
    let done = w.server.admin(w.now, Admin::DailyStrike("p1".into())).unwrap();
    assert!(done.starts_with("P1's times of 2026-W47 are struck (2026-11-18)"), "{done}");
    w.run(1500);
    let snap = w.server.snapshot(w.now);
    let d = snap.daily.as_ref().unwrap();
    assert_eq!((d.week_drivers, d.week_top[0].name.as_str()), (8, "P2"));
    assert_eq!(table(&w.racers[0], TableKind::Week)[0], ("P2".into(), Some(3200), false));
    assert!(w.server.admin(w.now, Admin::DailyStrike("Nobody".into())).unwrap_err().contains("nobody holds"));
    assert!(w.server.admin(w.now, Admin::DailyReroll).unwrap_err().starts_with("too late"));
    // P2's files are the reference from now on
    let p2 = w.racers[1].player.unwrap();
    // #838, #864: the 1998 files are allowed before the pin, under it and after it
    let files = |w: &World| w.server.snapshot(w.now).players.iter().find(|p| p.id == p2).map(|p| p.files);
    assert_eq!((files(&w), w.server.snapshot(w.now).daily.unwrap().pinned), (Some(PlayerFiles::Same), None));
    assert!(w.server.admin(w.now, Admin::DailyUnpin).unwrap_err().contains("no files are pinned"));
    assert!(w.server.admin(w.now, Admin::DailyPin(p2)).unwrap().contains(&format!("pinned from P2's game ({p2})")));
    assert_eq!(files(&w), Some(PlayerFiles::Same));
    assert_eq!(w.server.snapshot(w.now).daily.unwrap().pinned.map(|(name, _)| name), Some("P2".to_owned()));
    // #838: unpinned again: back to the allowed installs only, and a second unpin has nothing to do
    assert!(w.server.admin(w.now, Admin::DailyUnpin).unwrap().contains("are gone"));
    assert_eq!((files(&w), w.server.snapshot(w.now).daily.unwrap().pinned), (Some(PlayerFiles::Same), None));
    assert!(w.server.admin(w.now, Admin::DailyUnpin).is_err());
    assert!(w.server.admin(w.now, Admin::DailyPin(p2)).is_ok());
    assert!(w.server.admin(w.now, Admin::DailyPin(999)).unwrap_err().contains("no player 999"));
    assert!(w.server.admin(w.now, Admin::DailyRelease("P9".into())).is_ok());
    assert!(w.server.admin(w.now, Admin::DailyRelease("P9".into())).is_err(), "free already");
    assert!(w.server.admin(w.now, Admin::CloseSession(DAILY_ID)).unwrap_err().contains("cannot be closed"));
    // a server without it
    let mut plain = World::new(cfg());
    assert!(plain.server.admin(1000, Admin::Daily).unwrap_err().contains("no weekly challenge"));
}

/// A run that started on Sunday night keeps the old week through midnight until its grace is over, then it ends;
/// the week is final and awarded, and the next run is on the new week's track. A reroll works before anybody drove.
#[test]
fn a_run_over_monday_midnight_ends_with_its_week() {
    let mut w = World::new(weekly(3, None));
    w.utc = at("2026-11-23") - 60_000;
    let ann = w.add_as(keyed("Ann", 1), runner(20_000, DailyPlan::default()));
    assert!(w.run_until(5000, |w| w.racers[ann].card.is_some()));
    let old = w.racers[ann].card.clone().unwrap();
    assert_eq!(old.week, 47);
    // GO about 23:59:14: the out lap, attempt 1 on Sunday, attempt 2 after midnight in the grace; then the grace is over
    assert!(w.run_until(120_000, |w| w.racers[ann].done()), "{:?}", w.stages());
    let r = &w.racers[ann].runs_over[0];
    assert_eq!((r.why, r.attempts.len()), (RunEnd::WeekOver, 2));
    assert!(w.utc + w.now >= at("2026-11-23") + 20_000);
    w.run(100);
    let new = w.racers[ann].card.clone().unwrap();
    assert_eq!((new.week, new.available, new.used_today), (48, 3, 0), "{new:?}");
    let log = w.log();
    assert!(log.contains("weekly: 2026-W47 is final: 1. Ann 0:20.000") && log.contains("weekly challenge 2026-W48: track"), "{log}");
    // nobody drove W48 yet: the admin may roll it again
    let reroll = w.server.admin(w.now, Admin::DailyReroll).unwrap();
    assert!(reroll.starts_with("weekly challenge 2026-W48 rerolled: track "), "{reroll}");
    assert_eq!(reroll.matches(", weather ").count(), 2, "{reroll}");
    w.run(100);
    let card = w.racers[ann].card.clone().unwrap();
    assert!(card.track != new.track || card.car != new.car, "{card:?} after {new:?}");
    w.racers[ann].start_run();
    assert!(w.run_until(5000, |w| w.racers[ann].stage == FakeStage::Loading));
    assert_eq!(w.racers[ann].grid[0].car, card.car);
}

/// A server whose weekly challenge is on track 2 and always wet (#638).
fn weekly_wet(attempts: u32, dir: Option<&std::path::Path>) -> ServerConfig {
    let mut c = weekly(attempts, dir);
    (c.daily.rain, c.daily.tracks) = (100, vec![2]);
    c
}

/// #578 phase 4: Ann's run keeps her lap (she leads, so her only ghost is her MY BEST). After a restart of the server
/// from its files, Bob's run has her lap as its LEADER ghost from his first timed lap on, each state hers at his lap's
/// start plus its own clock, and his own lap as MY BEST from his second. An admin can put a lap into the race archive.
#[test]
fn weekly_ghosts_drive_the_stored_laps_also_after_a_restart() {
    let dir = std::env::temp_dir().join(format!("motor-net-flow-ghosts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let arch = dir.join("archive");
    let save = |w: &mut World| {
        for f in w.server.drain_daily() {
            f.run(&dir).unwrap();
        }
    };
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::new(weekly_wet(3, Some(&dir)));
    w.utc = wed;
    let ann = w.add_as(keyed("Ann", 1), runner(3000, DailyPlan::default()));
    assert!(w.run_until(60_000, |w| w.racers[ann].done()), "{:?}", w.stages());
    w.run(100);
    let a = &w.racers[ann];
    // #638: the week is wet, on the card and in the run the game loads
    let wet = a.card.as_ref().unwrap().weather;
    assert!(wet.wet() && a.weather == wet, "card {wet:?}, run {:?}", a.weather);
    // #733: and on the status page
    let json = motor_net::web::status_json(&w.server.snapshot(w.now));
    assert!(json.contains(&format!(r#""weather":"{}","#, wet.name())) && wet.name() != "dry", "{json}");
    let rows = |r: &FakeRacer| r.ghosts.iter().map(|g| (g.kind, g.name.clone(), g.ms, g.official, g.place)).collect::<Vec<_>>();
    assert_eq!(rows(a), [(GhostKind::MyBest, "Ann".into(), 3000, true, 1)]);
    assert!(!a.ghost_states.is_empty() && a.ghost_states.iter().all(|(s, _)| *s == MY_BEST_SLOT));
    let card = a.card.clone().unwrap();
    // no race archive on this server
    let line = w.server.admin(w.now, Admin::DailyReplay("Ann".into())).unwrap();
    assert!(line.starts_with("Ann's lap of 2026-W47: 0:03.000 (official)") && line.ends_with("this server has no race archive (RecordDir) to put it in"), "{line}");
    assert!(w.server.admin(w.now, Admin::DailyReplay("Nobody".into())).unwrap_err().contains("nobody holds"));
    save(&mut w);
    drop(w);
    let files = store::open(&dir).unwrap();
    let [(_, _, kept)] = &files.tapes[..] else { panic!("{:?}", files.tapes) };
    let lap = kept.tape.clone().unwrap();
    assert_eq!((lap.ms, lap.official, lap.name.as_str(), lap.track, lap.car, lap.weather), (3000, true, "Ann", card.track, card.car, wet));
    // the week file keeps it
    assert_eq!(files.weeks[0].weather, wet);
    // restarted from the files, with a race archive and `DailyRain` 0 (the week stays as it was rolled); Bob's run
    // that afternoon
    let mut dry = weekly(3, Some(&dir));
    dry.daily.rain = 0;
    let mut w = World::new(ServerConfig { record_dir: Some(arch.clone()), ..dry });
    w.utc = wed + 3_600_000;
    let bob = w.add_as(keyed("Bob", 2), runner(3100, DailyPlan::default()));
    assert!(w.run_until(60_000, |w| w.racers[bob].done()), "{:?}", w.stages());
    w.run(100);
    let b = &w.racers[bob];
    assert_eq!(b.weather, wet);
    assert_eq!(rows(b), [(GhostKind::Leader, "Ann".into(), 3000, true, 1), (GhostKind::MyBest, "Bob".into(), 3100, true, 2)]);
    let leader: Vec<&StateBody> = b.ghost_states.iter().filter(|(s, _)| *s == LEADER_SLOT).map(|(_, g)| g).collect();
    assert!(leader.len() >= 90, "{} LEADER states in 3 laps", leader.len());
    assert!(leader.windows(2).all(|x| x[1].clock_ms > x[0].clock_ms), "the clocks only grow");
    // Bob's timed laps start at 3.1, 6.2 and 9.3 s of his clock
    let starts = [3100.0, 6200.0, 9300.0];
    for g in &leader {
        let hers = lap.states.iter().map(StateBody::from_bytes).any(|t| t.block == g.block && starts.iter().any(|l| l + t.clock_ms == g.clock_ms));
        assert!(hers, "a LEADER state that is not Ann's: {g:?}");
    }
    for l in starts {
        assert!(leader.iter().any(|g| g.clock_ms >= l && g.clock_ms < l + 100.0), "the ghost starts at the line of the lap at {l}");
    }
    assert!(b.ghost_states.iter().any(|(s, g)| *s == MY_BEST_SLOT && g.clock_ms >= 6200.0) && !b.ghost_states.iter().any(|(s, g)| *s == MY_BEST_SLOT && g.clock_ms < 6200.0));
    // the admin's look at Ann's lap, as the race archive keeps and lists it
    let line = w.server.admin(w.now, Admin::DailyReplay("ann".into())).unwrap();
    assert!(line.ends_with("put into the race archive as 2026-W47-Ann"), "{line}");
    let sent = w.server.drain_tapes();
    assert_eq!((sent.len(), sent[0].room, sent[0].race), (1, DAILY_ID, 3000));
    archive::keep(&arch, 20, &sent[0], 1_794_903_828).unwrap();
    let e = &archive::list(&arch)[0];
    assert_eq!((e.file.as_str(), e.info.track, e.info.laps, e.info.cars[0].0.as_str()), ("20261117-082348-2026-W47-Ann.MHNT", card.track, 1, "Ann"));
    assert_eq!(e.info.weather, wet);
    save(&mut w);
    assert_eq!(store::open(&dir).unwrap().tapes.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #578 phase 4: 8 drivers at once, each with a LEADER and a MY BEST ghost from their second timed lap: the server
/// sends at most what 2 more cars of a race would add (9 cars where there were 7), and every one gets its ghosts.
#[test]
fn eight_drivers_with_ghosts_cost_two_cars_more() {
    let mut w = World::new(ServerConfig { limits: many_joins(), ..weekly(3, None) });
    w.utc = at("2026-11-18") + 10 * 3_600_000;
    for i in 1..=8u8 {
        w.add_as(keyed(&format!("P{i}"), i), runner(3000 + 10 * u32::from(i), DailyPlan::default()));
    }
    let clock = |w: &World| w.racers[0].race_clock(w.now).unwrap_or(f64::MIN);
    // bytes out over 2 s from race time `from` (all 8 run within a few ms of each other)
    let window = |w: &mut World, from: f64| {
        assert!(w.run_until(60_000, |w| clock(w) >= from), "{:?}", w.stages());
        let before = w.server.snapshot(w.now).counters.bytes_out;
        w.run(2000);
        w.server.snapshot(w.now).counters.bytes_out - before
    };
    // the out lap: no ghosts; the second timed lap: two each (P1, who leads, has one)
    let plain = window(&mut w, 500.0);
    let ghosts = window(&mut w, 6500.0);
    assert!(w.racers.iter().all(|r| r.runs_over.is_empty()), "the runs overlap the windows");
    assert!(ghosts > plain && ghosts * 7 <= plain * 9 * 11 / 10, "{plain} bytes without ghosts, {ghosts} with");
    assert!(w.run_until(60_000, |w| w.racers.iter().all(FakeRacer::done)), "{:?}", w.stages());
    for r in &w.racers[1..] {
        assert!([LEADER_SLOT, MY_BEST_SLOT].iter().all(|s| r.ghost_states.iter().any(|(g, _)| g == s)), "{:?}", r.ghosts);
    }
}
