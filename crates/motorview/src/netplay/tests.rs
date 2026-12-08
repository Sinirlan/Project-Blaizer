use super::*;
use glam::Vec3;
use motor_net::proto::RoomPlayer;
use motor_net::server::{Server, ServerConfig};
use motor_net::session::Timing;
use motor_net::transport::{Link, MemNet};

#[test]
fn a_sample_survives_the_wire_within_the_block_quantisation() {
    let state = CarState { spring: [0.5, 0.9, 1.1, 1.5], steer: 0.3, aux: [10.0, -5.0], rpm: 6250.0, slide: 2.5, gear: 3, fx: [0.2, 0.4, 0.0, 1.0], surf: [1, 2], bits: [true, false], flags: 0x5a5, w188: 1, w18c: 2, angles: [0.1, 2.0, 6.0], pos: [12.5, -3.0, 400.25] };
    let s = NetSample { state, vel: Vec3::new(1.0, 2.0, 3.0), ang: Vec3::new(0.1, -0.2, 0.3), clock_ms: 1234.5, respawns: 300, lap: 2, keys: 17, finished_ms: Some(99_000) };
    let b = StateBody::from_bytes(&to_body(&s).to_bytes());
    let mut rs = Respawns::default();
    let back = from_body(&b, rs.see(b.respawns)).unwrap();
    assert_eq!((back.vel, back.ang, back.clock_ms, back.lap, back.keys, back.finished_ms), (s.vel, s.ang, s.clock_ms, s.lap, s.keys, s.finished_ms));
    assert_eq!(back.state.pos, s.state.pos);
    assert_eq!((back.state.gear, back.state.flags, back.state.rpm), (3, 0x5a5, 6250.0));
    for (a, b) in back.state.angles.iter().zip(s.state.angles) {
        assert!((a - b).abs() <= 0.5 / 8192.0 + 1e-6, "{a} {b}");
    }
    for (a, b) in back.state.spring.iter().zip(s.state.spring) {
        assert!((a - b).abs() <= 0.5 / 15.0 + 1e-6, "{a} {b}");
    }
}

/// #835: the profile goes to the server once per change: when it is set, and a controller that changed while driving
/// with the next ready; the same profile again sends nothing.
#[test]
fn the_profile_is_sent_once_per_change() {
    let net = MemNet::new();
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
    let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(1)));
    let mut p = NetPlayer::new(Client::with_link(link, MemNet::addr(0), Identity::new("P1", [1, 2, 3])), plan);
    let profile = Profile { team: "ABC".into(), manual: true, controller: Controller::Keyboard, paint: [[1, 2, 3]; 3] };
    p.set_controller(Controller::Pad);
    assert!(p.sent_profile.is_none(), "no profile yet: nothing to change");
    p.set_profile(profile.clone());
    assert_eq!(p.sent_profile, Some(profile.clone()));
    // the device changes while driving: kept, not sent until the ready or the finish
    p.set_controller(Controller::Pad);
    assert_eq!(p.sent_profile, Some(profile.clone()));
    p.set_ready(true);
    assert_eq!(p.sent_profile.as_ref().map(|s| s.controller), Some(Controller::Pad));
    let sent = p.sent_profile.clone();
    p.set_ready(false);
    assert_eq!(p.sent_profile, sent);
}

#[test]
fn the_respawn_counter_counts_changes_of_its_byte() {
    let mut r = Respawns::default();
    assert_eq!(r.see(3), 3);
    assert_eq!(r.see(3), 3);
    assert_eq!(r.see(4), 4);
    assert_eq!(r.see(255), 255);
    assert_eq!(r.see(1), 257, "wraps on");
}

/// Two players with real races on the in-memory network, in virtual time: both load, start on the server's clock,
/// see each other's car, finish one lap and get the same results. #638: the room is the creator's heavy rain, so both
/// load and drive it wet.
#[test]
fn two_players_race_one_lap_through_a_server() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: if create { WeatherPick::Heavy } else { WeatherPick::Dry }, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
    let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
        .map(|n| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None, StuckRescue::default())
        })
        .collect();
    let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
    let mut seen_other = [false; 2];
    let mut loaded_wet = [false; 2];
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 6.0 * 60_000.0 && results.iter().any(Option::is_none) {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.step(now_ms);
        for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
            for note in p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, weather, .. } => {
                        // #638: the creator's heavy rain comes to both (the joiner's own plan said dry)
                        assert_eq!(weather, motor_sim::Weather::Rain, "player {i}");
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.set_weather(weather);
                        assert!(r.world.wet);
                        loaded_wet[i] = true;
                        r.autopilot = true;
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                    NetNote::Results(rows) => results[i] = Some(rows),
                    NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                    _ => {}
                }
            }
            if let Some(r) = race.as_mut() {
                let step = p.race_frame(r, now_ms, dt);
                r.step(step, motor_sim::Input::default());
                rescue.step(r, p.me().unwrap(), dt);
                let other = 1 - p.me().unwrap();
                seen_other[i] |= r.racers[other].net.as_ref().is_some_and(|n| n.latest().is_some());
                if let Some(t) = p.race_clock(now_ms).filter(|t| *t > 1000.0) {
                    // the race clock follows the server's within a tick or two
                    assert!((r.net_clock_ms() - t).abs() < 40.0, "player {i}: race {} server {t}", r.net_clock_ms());
                }
            }
        }
    }
    assert!(seen_other.iter().all(|&s| s), "each saw the other car");
    assert_eq!(loaded_wet, [true; 2], "both drove the room's rain");
    let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
    assert_eq!(a, b, "the same results for both");
    assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 1), "{a:?}");
}

/// A best-lap ghost's state: the car at `z` m along the z axis at `clock_ms`, at 20 m/s.
fn tape_sample(clock_ms: f64, z: f32) -> NetSample {
    let state = CarState { spring: [1.0; 4], steer: 0.0, aux: [0.0; 2], rpm: 3000.0, slide: 0.0, gear: 2, fx: [0.0; 4], surf: [0; 2], bits: [false; 2], flags: 0, w188: 0, w18c: 0, angles: [0.0; 3], pos: [0.0, 0.0, z] };
    NetSample { state, vel: Vec3::new(0.0, 0.0, 20.0), ang: Vec3::ZERO, clock_ms, respawns: 0, lap: 2, keys: 0, finished_ms: None }
}

/// #578: a best-lap ghost drives its states, hides once its lap is over, and its next lap starts where its first
/// state is, not blended from where the last one ended.
#[test]
fn a_best_lap_ghost_hides_after_its_lap_and_starts_fresh() {
    let mut g = TapeGhost::new(0.0);
    assert!(g.pose(0.0).is_none(), "nothing before its first state");
    // the states come as the run's clock reaches them
    for k in 0..=20 {
        let t = f64::from(k) * 50.0;
        g.push(tape_sample(t, k as f32));
        let p = g.pose(t).unwrap();
        assert!((p.pos.z - k as f32).abs() < 0.05, "{}", p.pos);
        assert!((p.roll - k as f32).abs() < 0.01, "the wheels roll with the car: {}", p.roll);
    }
    assert!(g.pose(1000.0 + TAPE_STALE_MS + 50.0).is_none(), "its lap is over");
    // the next lap starts at the line (0 m) at 5 s
    g.push(tape_sample(5000.0, 0.0));
    let p = g.pose(5000.0).unwrap();
    assert!(p.pos.z.abs() < 0.05, "at the line at once: {}", p.pos);
}

/// #578: in a run the seats say who drives: a seat shows its car once its driver's states come, an empty seat's
/// late states are dropped, a new driver's car starts again (its old samples gone), a run of another week is not on
/// this track, `Out` empties a seat, and the best-lap ghosts' states (slots 8 and 9) go to their own cars.
#[test]
fn a_runs_seats_show_their_drivers_only() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(1)));
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 2, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
    let mut p = NetPlayer::new(Client::with_link(link, MemNet::addr(0), Identity::new("Me", [1, 2, 3])), plan);
    let mut race = Race::load_net(&root, 2, &[1, 1, 1], 0, Some(2), None).unwrap();
    // this run in seat 0; seat 1 driven by player 7, seat 2 empty
    (p.me, p.run, p.stage) = (Some(0), true, NetStage::Racing);
    p.grid = [5, 7, 0].iter().map(|&player| GridSlot { player, car: 1 }).collect();
    p.seat_player[..3].copy_from_slice(&[5, 7, 0]);
    p.daily.card = Some(DailyCard { week: 47, ..Default::default() });
    let seat = |player: PlayerId, name: &str, week: u8| SeatRow { player, name: name.into(), colour: [9, 9, 9], week, ..Default::default() };
    p.daily.seats = vec![seat(5, "Me", 47), seat(7, "Ann", 47), SeatRow::default()];
    p.seats_changed();
    p.race_frame(&mut race, 1000, 1.0 / 60.0);
    assert!(race.racers[1].vacant && race.racers[2].vacant, "no states yet");
    assert_eq!(race.racers[1].driver.name, "Ann");
    // Ann's state comes, one of a driver who left seat 2, and the LEADER's
    let body = to_body(&race.net_sample(1)).to_bytes();
    p.inbox = vec![(1, body), (2, body), (LEADER_SLOT, body)];
    p.race_frame(&mut race, 1016, 1.0 / 60.0);
    p.race_frame(&mut race, 1033, 1.0 / 60.0);
    assert!(!race.racers[1].vacant && race.racers[2].vacant);
    assert!(race.racers[2].net.as_ref().unwrap().latest().is_none(), "the empty seat's state is dropped");
    assert!(p.tape_ghosts[0].is_some() && p.tape_ghosts[1].is_none(), "the LEADER's state is the LEADER's");
    assert!(race.racers.iter().all(|r| r.net.as_ref().is_none_or(|n| n.latest().is_none_or(|s| s.clock_ms == race.net_sample(1).clock_ms))));
    // Bob takes seat 1: the car starts again and hides until Bob's states come
    p.daily.seats[1] = seat(8, "Bob", 47);
    p.seats_changed();
    p.race_frame(&mut race, 1050, 1.0 / 60.0);
    assert!(race.racers[1].vacant && race.racers[1].net.as_ref().unwrap().latest().is_none());
    assert_eq!(race.racers[1].driver.name, "Bob");
    assert_eq!(p.horn_of(1), None, "Bob picked no horn");
    // a run of another week sits in seat 2: not on this track
    p.daily.seats[2] = seat(9, "Cid", 46);
    p.seats_changed();
    assert_eq!(p.seat_player[2], 0);
    // Bob's run ends
    let mut notes = Vec::new();
    p.on_msg(ServerMsg::Out { slot: 1 }, &mut notes);
    assert_eq!((p.seat_player[1], std::mem::take(&mut notes)), (0, vec![NetNote::Out { slot: 1 }]));
    // the LEADER is gone from the run
    p.on_msg(ServerMsg::DailyGhosts(Vec::new()), &mut notes);
    assert!(p.tape_ghosts[0].is_none());
}

/// #578: two weekly runs on one track, B's started 20 s after A's (real races, the in-memory network, virtual time and
/// UTC): every state of A's car that B gets is on B's race clock (the server moved it) and is where A's car was at
/// that moment; the cars never touch; A's Exit (`EndRun`) ends its run (`RunOver(Quit)`) and A is back in the room,
/// its car gone from B's track.
#[test]
fn two_weekly_runs_share_the_track_from_their_own_starts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, daily, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    // Wednesday 2026-11-18, 10:00 UTC
    let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
    let player = |n: u16| {
        let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
        let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
        NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
    };
    struct Run {
        p: NetPlayer,
        race: Option<Race>,
        rescue: StuckRescue,
        over: Option<RunResult>,
    }
    let mut runs = vec![Run { p: player(1), race: None, rescue: StuckRescue::default(), over: None }];
    // A's samples as sent: (A's race clock, model origin)
    let mut sent_a: Vec<(f64, [f32; 3])> = Vec::new();
    let (mut matched, mut last_b) = (0, f64::NEG_INFINITY);
    let mut quit_at: Option<u64> = None;
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 3.0 * 60_000.0 {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.set_unix_ms(utc + now_ms);
        server.step(now_ms);
        for (i, r) in runs.iter_mut().enumerate() {
            for note in r.p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, .. } => {
                        assert!(r.p.run(), "a run");
                        assert_eq!((track, laps, cars.len()), (2, 2, MAX_PLAYERS), "the week's track, the out lap and 1 attempt, 8 seats");
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut race = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        race.autopilot = true;
                        (race.solid_remote, race.remote_props) = (false, false);
                        race.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        r.race = Some(race);
                        r.p.loaded();
                    }
                    NetNote::RunOver(run) => r.over = Some(run),
                    NetNote::Gone(why) => panic!("run {i} gone: {why}"),
                    _ => {}
                }
            }
            let Some(race) = r.race.as_mut().filter(|_| r.p.stage() == NetStage::Racing) else { continue };
            let me = r.p.me().unwrap();
            let step = r.p.race_frame(race, now_ms, dt);
            if i == 0 {
                sent_a.push((race.net_clock_ms(), race.net_sample(me).state.pos));
            }
            race.step(step, motor_sim::Input::default());
            r.rescue.step(race, me, dt);
        }
        // B comes 20 s into A's run
        if runs.len() == 1 && runs[0].race.as_ref().is_some_and(|r| r.net_clock_ms() > 20_000.0) {
            runs.push(Run { p: player(2), race: None, rescue: StuckRescue::default(), over: None });
        }
        // every new state of A's car that B has: on B's clock, where A's car was then
        if let (Some(a), Some((Some(go_a), Some(go_b), Some(rb)))) = (runs[0].p.me(), runs.get(1).map(|b| (runs[0].p.go_ms(), b.p.go_ms(), b.race.as_ref()))) {
            if let Some(s) = rb.racers[a].net.as_ref().and_then(|n| n.latest()).filter(|s| s.clock_ms > last_b) {
                last_b = s.clock_ms;
                let at_a = s.clock_ms + go_b as f64 - go_a as f64;
                let (_, pos) = sent_a.iter().find(|(c, _)| (c - at_a).abs() < 0.5).unwrap_or_else(|| panic!("no state of A at its clock {at_a}"));
                assert!(glam::Vec3::from(*pos).distance(glam::Vec3::from(s.state.pos)) < 0.5, "B has A at {:?}, A was at {pos:?}", s.state.pos);
                matched += 1;
            }
            // 15 s into B's run A ends its own
            if quit_at.is_none() && rb.net_clock_ms() > 15_000.0 {
                assert!(!rb.racers[a].vacant, "A's car is on B's track");
                quit_at = Some(now_ms);
                runs[0].p.end_run();
            }
        }
        if runs[0].over.is_some() && quit_at.is_some_and(|q| now_ms > q + 1000) {
            break;
        }
    }
    assert!(matched > 100, "B saw A's states: {matched}");
    let a = runs[0].over.clone().expect("A's run is over");
    assert_eq!(a.why, RunEnd::Quit);
    assert_eq!(runs[0].p.stage(), NetStage::InRoom, "back in the room");
    assert!(runs[0].p.daily().member);
    let (ra, rb) = (runs[0].race.as_ref().unwrap(), runs[1].race.as_ref().unwrap());
    assert!(rb.racers[runs[0].p.me().unwrap()].vacant, "A's car is gone from B's track");
    assert_eq!((ra.car_contacts, rb.car_contacts), (0, 0), "the cars never touch");
    assert!(runs[1].over.is_none(), "B drives on");
}

/// #578 phase 6b: the weekly room has no `Room`, so a chat line's sender is found on its roster (a name and colour,
/// not `#id`).
#[test]
fn a_chat_line_in_the_weekly_room_names_its_sender() {
    let net = MemNet::new();
    let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), daily, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
    let player = |n: u16| {
        let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
        let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], ..Identity::new(&format!("P{n}"), [n as u8, 2, 3]) };
        NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
    };
    let (mut a, mut b) = (player(1), player(2));
    let (mut now, mut joined, mut said) = (1000.0f64, false, None);
    while now < 20_000.0 && said.is_none() {
        now += 16.0;
        let now_ms = now as u64;
        server.set_unix_ms(utc + now_ms);
        server.step(now_ms);
        a.poll(now_ms);
        for note in b.poll(now_ms) {
            if let NetNote::Chat { from: Some(from), text } = note {
                said = Some((from, text));
            }
        }
        // both in the room (the first whole roster has both), then A speaks
        if !joined && a.stage() == NetStage::Browsing && b.stage() == NetStage::Browsing && now_ms > 3000 {
            a.join_daily();
            b.join_daily();
            joined = true;
        }
        if joined && a.daily().roster.len() == 2 && b.daily().roster.len() == 2 && b.daily().member && a.daily().member && now_ms % 1000 < 16 {
            a.say("hello");
        }
    }
    let (from, text) = said.expect("B heard A");
    assert_eq!((from.0.as_str(), from.1, text.as_str()), ("P1", [1, 2, 3], "hello"));
}

/// #578: A's run sets an official lap; B's run, after it, gets A's lap as its LEADER ghost at the start of its first
/// timed lap: the ghost starts at the line with B's car and drives on from there.
#[test]
fn a_weekly_run_drives_the_leaders_lap_as_a_ghost() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, daily, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
    // the default tuning and the 1998 install's files (#864): official laps
    let fp = motor_net::known::Known::get().install(DEFAULT_TUNE, 0);
    let player = |n: u16| {
        let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
        let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], fp, ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
        NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
    };
    let mut runs: Vec<(NetPlayer, Option<Race>, StuckRescue, Option<RunResult>)> = vec![(player(1), None, StuckRescue::default(), None)];
    let (mut seen, mut near) = (0, 0);
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 8.0 * 60_000.0 && seen < 120 {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.set_unix_ms(utc + now_ms);
        server.step(now_ms);
        for (i, (p, race, rescue, over)) in runs.iter_mut().enumerate() {
            for note in p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, .. } => {
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.autopilot = true;
                        (r.solid_remote, r.remote_props) = (false, false);
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                    NetNote::RunOver(run) => *over = Some(run),
                    NetNote::Gone(why) => panic!("run {i} gone: {why}"),
                    _ => {}
                }
            }
            let Some(r) = race.as_mut().filter(|_| p.stage() == NetStage::Racing) else { continue };
            let me = p.me().unwrap();
            let step = p.race_frame(r, now_ms, dt);
            r.step(step, motor_sim::Input::default());
            rescue.step(r, me, dt);
            // B on its first timed lap: the LEADER drives from the line with it
            if i == 1 && r.racers[me].progress.lap == 2 {
                let ghosts = p.tape_poses(tape_view_ms(r));
                if let Some((_, g)) = ghosts.iter().find(|(k, _)| *k == GhostKind::Leader) {
                    seen += 1;
                    near += usize::from(g.pos.distance(r.racers[me].car.pos) < 60.0);
                }
            }
        }
        // B comes once A's run is over
        if runs.len() == 1 && runs[0].3.is_some() {
            let a = runs[0].3.clone().unwrap();
            assert!(a.attempts.len() == 1 && a.attempts[0].void.is_none(), "A's lap counts: {a:?}");
            runs.push((player(2), None, StuckRescue::default(), None));
        }
    }
    let b = &runs.get(1).expect("B ran").0;
    assert_eq!(b.daily().ghost(GhostKind::Leader).map(|g| g.name.as_str()), Some("P1"), "B's LEADER is A's lap: {:?}", b.daily().ghosts);
    assert!(seen >= 120, "B saw the LEADER ghost on {seen} frames");
    assert!(near * 10 >= seen * 9, "the LEADER drives along with B from the line: {near} of {seen} frames near");
}

#[test]
fn a_seat_file_reads_back() {
    let seat = SeatFile { server: "192.168.1.5:27960".parse().unwrap(), session: 7, token: u64::MAX - 3, player: 41 };
    assert_eq!(SeatFile::parse(&seat.text()), Ok(seat));
    assert!(SeatFile::parse("Server 1.2.3.4:5\nSession 1\nToken 9").is_err(), "Player is missing");
    assert!(SeatFile::parse("Server nowhere\nSession 1\nToken 9\nPlayer 2").is_err());
}

/// #554: two players race two laps; the second one's game vanishes on lap 2 (no goodbye) and a new game takes its seat
/// back from the seat file 5 s later. It is put where the car was last seen, on lap 2, and both finish with the same
/// results; the seat file is gone after them.
#[test]
fn an_old_or_broken_seat_file_is_not_offered() {
    let dir = std::env::temp_dir().join(format!("motorhead-seat-fresh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("rejoin.cfg");
    assert_eq!(SeatFile::read_fresh(&file), None, "no file, no offer");
    let seat = SeatFile { server: "10.0.0.2:27960".parse().unwrap(), session: 3, token: 99, player: 5 };
    seat.write(&file).unwrap();
    assert_eq!(SeatFile::read_fresh(&file), Some(seat), "just written");
    // a file older than the longest hold the server can be set to
    let old = std::time::SystemTime::now() - std::time::Duration::from_millis(SEAT_FRESH_MS + 5_000);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
    assert_eq!(SeatFile::read_fresh(&file), None);
    assert!(!file.exists(), "an old seat file is removed");
    std::fs::write(&file, "Server nowhere\n").unwrap();
    assert_eq!(SeatFile::read_fresh(&file), None);
    assert!(!file.exists(), "so is a broken one");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_restarted_game_rejoins_and_finishes_its_laps() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let file = std::env::temp_dir().join(format!("motorhead-rejoin-test-{}.cfg", std::process::id()));
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let id = |n: u16| Identity { version: "test".into(), ..Identity::new(if n == 1 { "P1" } else { "P2" }, [1, 2, 3]) };
    let plan = |create: bool, car: u8, rejoin: Option<SeatFile>| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 2, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin, seat_file: (!create).then(|| file.clone()), daily: false };
    let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16).map(|n| (NetPlayer::new(Client::with_link(Box::new(net.link(MemNet::addr(n))), MemNet::addr(0), id(n)), plan(n == 1, n as u8, None)), None, StuckRescue::default())).collect();
    let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
    let (mut vanished, mut back, mut rejoin_note) = (None::<(u64, glam::Vec3)>, None::<(glam::Vec3, u32)>, None);
    let mut restarted = false;
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 8.0 * 60_000.0 && results.iter().any(Option::is_none) {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.step(now_ms);
        // the second game vanishes 20 s into lap 2; 5 s later a new game (its own address) reads the seat file
        if vanished.is_none() {
            if let (Some(r), Some(me)) = (players[1].1.as_ref(), players[1].0.me()) {
                let p = &r.racers[me].progress;
                if p.lap == 2 && r.clock_ms > f64::from(p.lap_start_ms) + 20_000.0 {
                    vanished = Some((now_ms, r.racers[me].car.model_pos()));
                    players[1].1 = None;
                }
            }
        }
        if !restarted && vanished.is_some_and(|v| now_ms >= v.0 + 5000) {
            restarted = true;
            let seat = SeatFile::read(&file).expect("the seat file was kept");
            players[1].0 = NetPlayer::new(Client::with_link(Box::new(net.link(MemNet::addr(3))), MemNet::addr(0), id(2)), plan(false, 2, Some(seat)));
        }
        for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
            // the vanished game says nothing until it is restarted
            if i == 1 && vanished.is_some() && !restarted {
                continue;
            }
            for note in p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, .. } => {
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.autopilot = true;
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                    NetNote::Rejoin { laps_done } => rejoin_note = Some(laps_done),
                    NetNote::Results(rows) => results[i] = Some(rows),
                    NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                    _ => {}
                }
            }
            if let Some(r) = race.as_mut() {
                let step = p.race_frame(r, now_ms, dt);
                let me = p.me().unwrap();
                if i == 1 && vanished.is_some() && back.is_none() && r.started() {
                    back = Some((r.racers[me].car.model_pos(), r.racers[me].progress.lap));
                }
                r.step(step, motor_sim::Input::default());
                rescue.step(r, me, dt);
            }
        }
    }
    let (_, last_seen) = vanished.expect("the second game vanished");
    assert_eq!(rejoin_note, Some(1), "back with one lap done");
    let (at, lap) = back.expect("the new game raced");
    assert_eq!(lap, 2, "on lap 2");
    // the server's newest state is at most a send period older than the vanished car's last position
    assert!(at.distance(last_seen) < 15.0, "back at {at}, last seen at {last_seen}");
    let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
    assert_eq!(a, b, "the same results for both");
    assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 2), "{a:?}");
    assert!(!file.exists(), "the seat file goes with the results");
}

/// #560: the first player's horn, tapped twice, comes through as two presses, and the other game knows its horn.
#[test]
fn a_horn_press_reaches_the_other_player() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
    let mut players: Vec<(NetPlayer, Option<Race>)> = (1..=2u16)
        .map(|n| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let horn = if n == 1 { "Kidhorn1" } else { "" };
            let id = Identity { version: "test".into(), horn: horn.into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None)
        })
        .collect();
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 60_000.0 && !players[1].1.as_ref().is_some_and(|r| r.clock_ms > 4000.0) {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.step(now_ms);
        for (i, (p, race)) in players.iter_mut().enumerate() {
            for note in p.poll(now_ms) {
                if let NetNote::Load { track, laps, cars, me, .. } = note {
                    let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                    let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                    r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                    *race = Some(r);
                    p.loaded();
                }
            }
            if let Some(r) = race.as_mut() {
                let step = p.race_frame(r, now_ms, dt);
                if i == 0 {
                    // two taps of a frame each (the game's latch keeps them on for `HORN_LATCH`)
                    let t = r.clock_ms;
                    r.racers[p.me().unwrap()].car.horn = r.started() && ((1000.0..1100.0).contains(&t) || (2000.0..2100.0).contains(&t));
                }
                r.step(step, motor_sim::Input::default());
            }
        }
    }
    let (p2, race2) = (&players[1].0, players[1].1.as_ref().expect("the second race"));
    let other = 1 - p2.me().unwrap();
    assert_eq!(race2.racers[other].net.as_ref().unwrap().honks, 2, "two presses heard");
    assert_eq!(p2.horn_of(other), Some("Kidhorn1"));
    assert_eq!(players[0].0.horn_of(p2.me().unwrap()), None, "the second said no horn");
}

/// #412: the owner records, every racer is offered the tape after the results, one fetches it and gets an `.MDE`
/// of both cars that parses back. #638: in a light-rain room, and the `.MDE` says so.
#[test]
fn a_recorded_race_comes_back_as_an_mde() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Light, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
    let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
        .map(|n| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [10 * n as u8, 2, 3]) };
            let mut p = NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8));
            if n == 1 {
                p.record_on_open("night");
            }
            (p, None, StuckRescue::default())
        })
        .collect();
    let mut offered = [false; 2];
    let mut got = None;
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 6.0 * 60_000.0 && got.is_none() {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.step(now_ms);
        for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
            for note in p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, weather, .. } => {
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.set_weather(weather);
                        r.autopilot = true;
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                    NetNote::TapeReady { .. } => {
                        offered[i] = true;
                        // the second player is the one that downloads
                        if i == 1 {
                            assert!(p.fetch_tape());
                        }
                    }
                    NetNote::Tape { tape, own, .. } => got = Some((tape, own)),
                    NetNote::TapeFailed(id) => panic!("recording {id} failed"),
                    NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                    _ => {}
                }
            }
            if let Some(r) = race.as_mut() {
                let step = p.race_frame(r, now_ms, dt);
                r.step(step, motor_sim::Input::default());
                rescue.step(r, p.me().unwrap(), dt);
            }
        }
    }
    assert_eq!(offered, [true, true], "both racers are offered the tape");
    let (tape, own) = got.expect("the tape came");
    assert_eq!((tape.name.as_str(), tape.cars.len(), tape.weather), ("night", 2, Weather::Light));
    let mde = crate::nettape::mde_from_tape(&root, &tape, own, None).expect("an .MDE");
    // the header: the game's names, the downloader's slot as the player, a colour per player
    assert_eq!((mde.header.track.as_str(), mde.header.count, mde.header.laps), ("NolbyHills", 2, 1));
    assert_eq!(players[1].0.me(), Some(own));
    assert_eq!(mde.header.player as usize, own);
    // #638: a light-rain room's recording plays back in light rain
    assert!(mde.header.rain() && mde.header.light_rain());
    assert!(mde.header.cars.iter().filter(|c| c.active).all(|c| c.control == 3 && c.team.is_empty() && !c.car.is_empty()));
    assert!(mde.seconds() > 30.0, "{}", mde.seconds());
    let back = motor_data::mde::Mde::parse(&mde.to_bytes()).unwrap();
    assert_eq!(back.records.len(), mde.records.len());
}

#[test]
fn a_link_is_slow_above_the_limit_and_stays_so_until_well_under_it() {
    assert!(!too_slow(false, 250.0, 250.0), "the limit itself is fine");
    assert!(too_slow(false, 251.0, 250.0));
    assert!(too_slow(true, 249.0, 250.0), "still slow just under the limit");
    assert!(too_slow(true, 200.0, 250.0), "and at exactly 80 %");
    assert!(!too_slow(true, 199.0, 250.0), "solid again under 80 %");
    assert!(!too_slow(false, 0.0, 250.0));
}

#[test]
fn the_flags_make_a_cut_plan() {
    let mut f = NetFlags::default();
    let mut val = |_: &str| Ok("20000,15000".to_owned());
    assert_eq!(f.take("--net-cut", &mut val), Ok(true));
    assert_eq!(f.cut, Some((20_000, 15_000)));
    let mut bad = |_: &str| Ok("20000".to_owned());
    assert!(f.take("--net-cut", &mut bad).is_err(), "needs both numbers");
}

/// Two players with real races; the second one's link is dead for 8 s mid-race (a cable pulled, a router busy). The
/// first sees its car pass through (the server calls it away), the second is told it is stalled and that it is back,
/// and both finish with the same results: the seat was held and the laps count.
#[test]
fn a_player_whose_link_drops_mid_race_is_ghosted_then_back() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
    if !root.exists() {
        return;
    }
    use motor_net::transport::Conditioner;
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
    let (cut_at, cut_len) = (1000 + 30_000, 8_000);
    let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
        .map(|n| {
            let mut link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            if n == 2 {
                link = Box::new(Conditioner::new(link, LinkOptions { cut_at_ms: cut_at, cut_ms: cut_len, ..LinkOptions::default() }));
            }
            let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None, StuckRescue::default())
        })
        .collect();
    let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
    let (mut ghost_while_cut, mut solid_before, mut solid_after) = (false, false, false);
    let mut stalled_notes = Vec::new();
    let dt = 1.0 / 60.0;
    let mut now = 1000.0f64;
    while now < 1000.0 + 6.0 * 60_000.0 && results.iter().any(Option::is_none) {
        now += f64::from(dt) * 1000.0;
        let now_ms = now as u64;
        server.step(now_ms);
        for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
            for note in p.poll(now_ms) {
                match note {
                    NetNote::Load { track, laps, cars, me, .. } => {
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.autopilot = true;
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                    NetNote::Results(rows) => results[i] = Some(rows),
                    NetNote::Stalled(on) => stalled_notes.push((i, on, now_ms)),
                    NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                    _ => {}
                }
            }
            if let Some(r) = race.as_mut() {
                let step = p.race_frame(r, now_ms, dt);
                r.step(step, motor_sim::Input::default());
                rescue.step(r, p.me().unwrap(), dt);
                if i == 0 && p.race_clock(now_ms).is_some_and(|t| t > 2000.0) {
                    let other = 1 - p.me().unwrap();
                    let ghost = r.racers[other].net.as_ref().is_some_and(|n| n.ghost);
                    if now_ms < cut_at {
                        solid_before |= !ghost;
                        assert!(!ghost, "a car that is heard from is solid (clock {:?})", p.race_clock(now_ms));
                    } else if now_ms < cut_at + cut_len {
                        ghost_while_cut |= ghost;
                    } else if now_ms > cut_at + cut_len + 6_000 && results[0].is_none() {
                        solid_after |= !ghost;
                    }
                }
            }
        }
    }
    assert!(solid_before, "the first player saw the second one solid before the drop");
    assert!(ghost_while_cut, "the first player saw the quiet car pass through");
    assert!(solid_after, "and solid again after it was back");
    let for_p2: Vec<(bool, u64)> = stalled_notes.iter().filter(|n| n.0 == 1).map(|n| (n.1, n.2)).collect();
    assert!(matches!(for_p2.as_slice(), [(true, a), (false, b)] if *a >= cut_at && *b > cut_at + cut_len - 1000), "stalled, then back: {stalled_notes:?}");
    assert!(stalled_notes.iter().all(|n| n.0 == 1), "only the cut player stalled: {stalled_notes:?}");
    let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
    assert_eq!(a, b, "the same results for both");
    assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 1), "{a:?}");
}

/// A strict session keeps out a game whose files differ from the creator's, a warning one lets it in and flags it; the
/// owner removes a player.
#[test]
fn a_strict_room_refuses_a_differing_game_and_the_owner_removes_a_player() {
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
    let fp = |tune: u32| Fingerprint { tune, tracks: [11; 8], cars: [22; 14] };
    let mut players: Vec<NetPlayer> = [(1u16, fp(5)), (2, fp(6)), (3, fp(5))]
        .into_iter()
        .map(|(n, f)| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), fp: f, ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        })
        .collect();
    let events: std::cell::RefCell<Vec<(usize, String)>> = Default::default();
    let mut now = 1000u64;
    let mut run = |players: &mut Vec<NetPlayer>, ms: u64| {
        for _ in 0..ms / 10 {
            now += 10;
            server.step(now);
            for (i, p) in players.iter_mut().enumerate() {
                for note in p.poll(now) {
                    match note {
                        NetNote::Refused(why) => events.borrow_mut().push((i, format!("refused {why:?}"))),
                        NetNote::LeftRoom(why) => events.borrow_mut().push((i, format!("left {why:?}"))),
                        NetNote::Sessions(_) | NetNote::Connected { .. } | NetNote::Chat { .. } => {}
                        other => panic!("player {i}: {other:?}"),
                    }
                }
            }
        }
    };
    run(&mut players, 1500);
    players[0].create_session("Strict", "", 2, 3, 2, 4, true, true, WeatherPick::Dry);
    run(&mut players, 1500);
    assert!(players[0].client().room().is_some_and(|r| r.strict));
    let id = players[0].client().room().unwrap().id;
    players[1].join_session(id, "", 5);
    run(&mut players, 1000);
    assert_eq!(*events.borrow(), [(1, "refused DataDiffers".to_owned())], "the differing tuning is refused");
    players[2].join_session(id, "", 5);
    run(&mut players, 1000);
    let room = players[0].client().room().unwrap().clone();
    assert_eq!(room.players.len(), 2, "the same game joins");
    assert!(room.players.iter().all(|p| p.flags & (RoomPlayer::DATA | RoomPlayer::TUNE) == 0));
    // the owner removes it: it is told, and the room is the owner's again
    let other = room.players.iter().find(|p| p.id != room.owner).unwrap().id;
    players[0].kick(other);
    run(&mut players, 1000);
    assert!(events.borrow().contains(&(2, "left Kicked".to_owned())), "{:?}", events.borrow());
    assert_eq!(players[0].client().room().map(|r| r.players.len()), Some(1));
}

/// A manual plan (the lobby's) browses without joining anything by itself, creates a session on request, and
/// keeps its connection after a refusal (a wrong password); another one lists it and joins.
/// The loading barrier as the loading screen sees it (#552): who has loaded, and a player who leaves is gone.
#[test]
fn the_loading_screen_knows_who_has_loaded() {
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
    let mut players: Vec<NetPlayer> = (1..=2u16)
        .map(|n| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        })
        .collect();
    let mut now = 1000u64;
    let mut run = |players: &mut Vec<NetPlayer>, ms: u64| {
        for _ in 0..ms / 10 {
            now += 10;
            server.step(now);
            players.iter_mut().for_each(|p| drop(p.poll(now)));
        }
    };
    run(&mut players, 1500);
    players[0].create_session("Room", "", 2, 3, 2, 4, false, true, WeatherPick::Dry);
    run(&mut players, 1000);
    let id = players[0].client().room().unwrap().id;
    players[1].join_session(id, "", 5);
    run(&mut players, 1000);
    assert_eq!(players[1].stage(), NetStage::InRoom);
    players.iter_mut().for_each(|p| p.set_ready(true));
    run(&mut players, 1000);
    assert!(players.iter().all(|p| p.stage() == NetStage::Loading), "{:?}", players.iter().map(NetPlayer::stage).collect::<Vec<_>>());
    let me = |p: &NetPlayer| p.me().unwrap();
    // nobody has loaded
    assert!(players.iter().all(|p| p.load_marks().iter().all(|m| *m == LoadMark::Loading)));
    // P1 loads: both see one tick, at P1's slot
    players[0].loaded();
    run(&mut players, 300);
    for p in &players {
        let marks = p.load_marks();
        assert_eq!((marks[me(&players[0])], marks[me(&players[1])]), (LoadMark::Loaded, LoadMark::Loading));
    }
    // P2 leaves the race: it is gone for P1, and the barrier is down for the one that is left
    players[1].leave_session();
    run(&mut players, 300);
    let marks = players[0].load_marks();
    assert_eq!((marks[me(&players[0])], marks[me(&players[1])]), (LoadMark::Loaded, LoadMark::Gone));
    assert!(players[0].go_ms().is_some());
}

#[test]
fn a_manual_player_browses_creates_and_joins() {
    let net = MemNet::new();
    let cfg = ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() };
    let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
    let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
    let mut players: Vec<NetPlayer> = (1..=2u16)
        .map(|n| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        })
        .collect();
    let mut lists: Vec<Vec<SessionEntry>> = vec![Vec::new(), Vec::new()];
    let mut refused = Vec::new();
    let said: std::cell::RefCell<Vec<(usize, Option<String>, String)>> = Default::default();
    let left: std::cell::RefCell<Vec<(usize, Reason)>> = Default::default();
    let mut now = 1000u64;
    let mut run = |players: &mut Vec<NetPlayer>, lists: &mut Vec<Vec<SessionEntry>>, refused: &mut Vec<Reason>, ms: u64| {
        for _ in 0..ms / 10 {
            now += 10;
            server.step(now);
            for (i, p) in players.iter_mut().enumerate() {
                for note in p.poll(now) {
                    match note {
                        NetNote::Sessions(l) => lists[i] = l,
                        NetNote::Refused(why) => refused.push(why),
                        NetNote::Chat { from, text } => said.borrow_mut().push((i, from.map(|f| f.0), text)),
                        NetNote::LeftRoom(why) => left.borrow_mut().push((i, why)),
                        NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                        _ => {}
                    }
                }
            }
        }
    };
    run(&mut players, &mut lists, &mut refused, 1500);
    assert!(players.iter().all(|p| p.stage() == NetStage::Browsing), "nobody joins by itself");
    assert!(lists.iter().all(Vec::is_empty) && refused.is_empty());
    players[0].create_session("Room", "pw", 2, 3, 2, 4, false, true, WeatherPick::Dry);
    run(&mut players, &mut lists, &mut refused, 1500);
    assert_eq!(players[0].stage(), NetStage::InRoom);
    assert_eq!(lists[1].len(), 1, "the other one sees the session");
    let id = lists[1][0].id;
    assert!(lists[1][0].locked);
    players[1].join_session(id, "wrong", 5);
    run(&mut players, &mut lists, &mut refused, 1000);
    assert_eq!(refused, [Reason::WrongPassword]);
    assert_eq!(players[1].stage(), NetStage::Browsing, "a refusal keeps the connection browsing");
    players[1].join_session(id, "pw", 5);
    run(&mut players, &mut lists, &mut refused, 1000);
    assert_eq!(players[1].stage(), NetStage::InRoom);
    assert_eq!(players[1].client().room().map(|r| r.players.len()), Some(2));
    // nobody readies by itself in the lobby's room
    assert!(players.iter().all(|p| p.client().room().is_some_and(|r| r.players.iter().all(|m| !m.ready))));
    // the room: the owner's track and laps, a car, ready, chat
    players[0].set_track(5);
    players[0].set_laps(4);
    players[1].set_car(7);
    run(&mut players, &mut lists, &mut refused, 500);
    players[1].set_ready(true);
    players[0].say("hello room");
    run(&mut players, &mut lists, &mut refused, 500);
    let room = players[1].client().room().unwrap().clone();
    assert_eq!((room.track, room.laps), (5, 4));
    assert!(room.players.iter().any(|m| m.name == "P2" && m.car == 7 && m.ready) && room.players.iter().any(|m| m.name == "P1" && !m.ready));
    assert!(said.borrow().iter().any(|(i, who, text)| *i == 1 && who.as_deref() == Some("P1") && text == "hello room"), "{:?}", said.borrow());
    // a player that is not the owner may not change the track; the refusal keeps it in the room
    players[1].set_track(2);
    run(&mut players, &mut lists, &mut refused, 500);
    assert_eq!(refused.last(), Some(&Reason::NotOwner));
    assert_eq!(players[1].stage(), NetStage::InRoom);
    // leaving: back to browsing on the same connection, and the list shows the session again
    players[1].leave_session();
    run(&mut players, &mut lists, &mut refused, 1500);
    assert_eq!(*left.borrow(), [(1, Reason::Left)]);
    assert_eq!(players[1].stage(), NetStage::Browsing);
    assert!(players[1].client().room().is_none());
    assert_eq!(lists[1].len(), 1);
    assert_eq!(lists[1][0].players, 1);
}
