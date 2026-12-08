use super::*;
use crate::proto::DEFAULT_TUNE;
use calendar::DAY_MS;
use store::PLAYERS_FILE;

const T: Timing = Timing { ready_delay_ms: 5000, load_timeout_ms: 60_000, start_lead_ms: 13_000, finish_timeout_ms: 60_000, race_timeout_ms: 1_800_000, min_lap_ms: 5000, late_ms: 35_000 };

fn at(day: &str) -> u64 {
    Day::parse(day).unwrap().start_ms()
}

fn daily(weeks: Vec<WeekRoll>) -> Daily {
    Daily::new(DailyCfg { on: true, ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks, ..Loaded::default() }, T)
}

/// The log lines of a tick at `unix_ms` (the server's clock does not matter here).
fn tick(d: &mut Daily, unix_ms: u64) -> Vec<String> {
    d.tick(0, unix_ms, &mut Out::new())
}

#[test]
fn a_week_is_rolled_once_and_kept() {
    let mut d = daily(Vec::new());
    let lines = tick(&mut d, at("2026-11-18") + 3_723_456);
    let w = d.week().unwrap().clone();
    assert_eq!((w.week.to_string(), w.attempts, w.rolled_ms), ("2026-W47".into(), 10, at("2026-11-18") + 3_723_000));
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("weekly challenge 2026-W47: track ") && lines[0].ends_with("until Monday 2026-11-23 00:00 UTC"), "{lines:?}");
    let writes = d.drain_writes();
    assert_eq!(writes, vec![w.write()]);
    // the rest of the week: nothing new, also on Sunday night
    assert!(tick(&mut d, at("2026-11-22") + DAY_MS - 1).is_empty());
    assert!(d.drain_writes().is_empty());
    // a restart from the files and a changed pool keep the week
    let mut again = Daily::new(DailyCfg { on: true, tracks: vec![w.track % 8 + 1], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![w.clone()], ..Loaded::default() }, T);
    assert!(tick(&mut again, at("2026-11-20")).is_empty());
    assert_eq!(again.week(), Some(&w));
    // Monday rolls the next week, on another track
    assert_eq!(tick(&mut again, at("2026-11-23")).len(), 1);
    let next = again.week().unwrap();
    assert_eq!(next.week.to_string(), "2026-W48");
    assert_ne!(next.track, w.track);
}

#[test]
fn the_roll_avoids_the_last_three_weeks_only() {
    let roll = |week: &str, track: u8, car: u8| WeekRoll { week: Week::parse(week).unwrap(), track, car, weather: Weather::Dry, attempts: 10, rolled_ms: 0 };
    // 3 weeks before W47 had 1, 2, 3; a pool of 1-4 leaves 4, and the car is not last week's
    let mut d = Daily::new(DailyCfg { on: true, tracks: vec![1, 2, 3, 4], cars: vec![5, 6], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![roll("2026-W44", 1, 5), roll("2026-W45", 2, 5), roll("2026-W46", 3, 5)], ..Loaded::default() }, T);
    tick(&mut d, at("2026-11-16"));
    assert_eq!((d.week().unwrap().track, d.week().unwrap().car), (4, 6));
    assert_eq!(d.weeks().len(), 4);
    // the server was off for weeks: what is older than 3 weeks no longer counts
    let mut d = Daily::new(DailyCfg { on: true, tracks: vec![1, 2], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![roll("2026-W41", 1, 5), roll("2026-W44", 2, 5)], ..Loaded::default() }, T);
    tick(&mut d, at("2026-11-16"));
    assert_eq!(d.week().unwrap().track, 1, "W44's track is avoided, W41's is not");
    // five weeks in a row keep the four newest, and their books
    for i in 1..=5 {
        tick(&mut d, at("2026-11-16") + i * 7 * DAY_MS);
    }
    assert_eq!(d.weeks().len(), WEEKS_KEPT);
    assert_eq!(d.week().unwrap().week.to_string(), "2026-W52");
    assert_eq!(d.books.keys().copied().collect::<Vec<_>>(), d.weeks().iter().map(|w| w.week).collect::<Vec<_>>());
}

#[test]
fn claims_queue_the_players_file() {
    let mut d = daily(Vec::new());
    let key: PlayerKey = [9; 16];
    let hash = d.hash_key(&key).unwrap();
    assert_eq!(d.hash_key(&crate::proto::NO_KEY), None);
    let now = at("2026-11-18");
    assert_eq!(d.claim(hash, "Ann", now), Ok(()));
    assert_eq!(d.claim(hash, "Ann", now), Ok(()));
    let other = d.hash_key(&[8; 16]).unwrap();
    assert_eq!(d.claim(other, "ann", now), Err(Reason::NameTaken));
    let writes = d.drain_writes();
    assert_eq!(writes.len(), 1, "one file, the newest text");
    assert_eq!(Players::parse(&writes[0].text).unwrap(), *d.players());
    assert!(d.release("Ann", now));
    assert_eq!(d.claim(other, "ann", now), Ok(()));
    assert_eq!(d.drain_writes().len(), 1);
}

// ---- the room (phase 2a), in virtual time: `unix` is the UTC time, the server's clock is `unix - BASE` ----

/// The server started at 2026-11-16 00:00 UTC (a Monday): its clock is ms since then.
const BASE: &str = "2026-11-16";

struct World {
    d: Daily,
    out: Out,
}

fn h(n: u16) -> KeyHash {
    KeyHash([n as u8; 16])
}

/// A game with the 1998 install's files (#864: official without a pin) and tuning `tune`.
fn tuned(tune: u32) -> Fingerprint {
    crate::known::Known::get().install(tune, 0)
}

impl World {
    /// A server with the weekly challenge, rolled at `day` 00:00, players 1..=n in its room.
    fn new(day: &str, n: u16) -> World {
        World::with(day, n, DailyCfg { on: true, ..DailyCfg::default() })
    }

    fn with(day: &str, n: u16, cfg: DailyCfg) -> World {
        let mut w = World { d: Daily::new(cfg, Loaded { salt: [7; 16], ..Loaded::default() }, T), out: Out::new() };
        w.tick(at(day));
        for id in 1..=n {
            w.d.join(Member::new(id, h(id), &format!("P{id}"), [1, 2, 3], tuned(DEFAULT_TUNE)), at(day)).unwrap();
        }
        w
    }

    fn now(unix: u64) -> u64 {
        unix - at(BASE)
    }

    fn tick(&mut self, unix: u64) -> Vec<String> {
        self.d.tick(World::now(unix), unix, &mut self.out)
    }

    fn msg(&mut self, from: PlayerId, m: ClientMsg, unix: u64) {
        self.d.on_msg(from, m, World::now(unix), unix, &mut self.out);
    }

    fn start(&mut self, player: PlayerId, unix: u64) -> Result<(), Reason> {
        self.d.start_run(player, World::now(unix), unix, &mut self.out)
    }

    /// The laps of the newest `StartLoading` to `player` (since the last `take`).
    fn loading(&self, player: PlayerId) -> Option<u8> {
        self.out.iter().rev().find_map(|(p, m)| match m {
            ServerMsg::StartLoading { laps, .. } if *p == player => Some(*laps),
            _ => None,
        })
    }

    /// `player`'s run, loaded at `unix`: GO 13 s later. The answer is GO as UTC time.
    fn load(&mut self, player: PlayerId, unix: u64) -> u64 {
        self.msg(player, ClientMsg::Loaded, unix);
        let go = unix + T.start_lead_ms;
        self.tick(go);
        go
    }

    /// Lap `k` of the run that went at `go` ends `ms` into it (reported at once; a tick there too).
    fn lap(&mut self, player: PlayerId, go: u64, k: u8, ms: u32) {
        self.tick(go + u64::from(ms));
        self.msg(player, ClientMsg::Lap { lap: k, ms }, go + u64::from(ms));
    }

    fn bank(&self, n: u16) -> u32 {
        self.d.players().get(&h(n)).unwrap().bank
    }

    fn entry(&self, day: &str, n: u16) -> book::Entry {
        let day = Day::parse(day).unwrap();
        self.d.book(Week::of(day)).and_then(|b| b.entry(day, &h(n)).copied()).unwrap_or_default()
    }
}

#[test]
fn ten_attempts_a_day_over_two_visits() {
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::new("2026-11-18", 1);
    // visit 1: the out lap, 3 attempts, and out halfway through the 4th: 4 used
    w.start(1, wed).unwrap();
    assert_eq!(w.loading(1), Some(11), "the out lap and 10 attempts");
    let go = w.load(1, wed + 5000);
    w.lap(1, go, 1, 60_000);
    for (k, ms) in [(2, 140_000), (3, 219_000), (4, 300_000)] {
        w.lap(1, go, k, ms);
    }
    assert_eq!(w.bank(1), 6);
    w.d.end_run(1, World::now(go + 340_000), go + 340_000, &mut w.out);
    let over = w.d.drain_run_over();
    assert_eq!((over.len(), over[0].1.why, over[0].1.attempts.len()), (1, RunEnd::Quit, 3));
    assert_eq!(w.bank(1), 6, "the 4th attempt was used when it started");
    let e = w.entry("2026-11-18", 1);
    assert_eq!((e.used, e.official.map(|r| r.ms), e.unofficial), (4, Some(79_000), None));
    // the files: players.txt and the week's, with its Lap line
    let writes = w.d.drain_writes();
    let week_file = writes.iter().find(|x| x.file == "weeks/2026-W47.txt").unwrap();
    assert!(week_file.text.contains(&format!("Lap 2026-11-18 {} used=4 official=79000@", h(1))), "{}", week_file.text);
    assert!(writes.iter().any(|x| x.file == PLAYERS_FILE && x.text.contains("bank=6 ")));
    // visit 2, later that day: 6 attempts, all driven
    let later = wed + 4 * 3_600_000;
    w.start(1, later).unwrap();
    assert_eq!(w.loading(1), Some(7));
    let go = w.load(1, later);
    w.lap(1, go, 1, 50_000);
    for k in 2..=7u8 {
        w.lap(1, go, k, 50_000 + 78_000 * u32::from(k - 1));
    }
    assert_eq!(w.d.drain_run_over()[0].1.why, RunEnd::Done);
    let e = w.entry("2026-11-18", 1);
    assert_eq!((w.bank(1), e.used, e.official.map(|r| r.ms)), (0, 10, Some(78_000)));
    // the 11th is refused that day
    assert_eq!(w.start(1, later + 3_600_000), Err(Reason::NoAttempts));
    assert_eq!(w.d.room().member(1).unwrap().spot, Spot::Idle);
    // the next day 10 more
    let thu = at("2026-11-19") + 60_000;
    w.tick(thu);
    w.start(1, thu).unwrap();
    assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
}

#[test]
fn the_bank_holds_three_days_and_starts_again_on_monday() {
    let mut w = World::new("2026-11-16", 1);
    let thu = at("2026-11-19") + 3_600_000;
    w.tick(thu);
    // joined Monday, nothing driven: Monday 10, Tuesday 20, Wednesday 30, Thursday still 30
    w.start(1, thu).unwrap();
    assert_eq!(w.loading(1), Some(31));
    let go = w.load(1, thu);
    w.lap(1, go, 1, 60_000);
    w.lap(1, go, 2, 140_000);
    w.d.end_run(1, World::now(go + 150_000), go + 150_000, &mut w.out);
    assert_eq!(w.bank(1), 28);
    // the next Monday starts again at 10, whatever was left
    let mon = at("2026-11-23") + 3_600_000;
    w.tick(mon);
    w.start(1, mon).unwrap();
    assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
}

#[test]
fn an_unofficial_time_is_booked_apart() {
    let mut w = World::new("2026-11-18", 0);
    let wed = at("2026-11-18") + 3_600_000;
    w.d.join(Member::new(5, h(5), "Mod", [0; 3], tuned(0x1234)), wed).unwrap();
    w.start(5, wed).unwrap();
    let go = w.load(5, wed);
    w.lap(5, go, 1, 60_000);
    w.lap(5, go, 2, 130_000);
    let e = w.entry("2026-11-18", 5);
    assert_eq!((e.used, e.official, e.unofficial.map(|r| r.ms)), (2, None, Some(70_000)));
}

#[test]
fn the_door_start_and_end() {
    let wed = at("2026-11-18");
    let mut w = World::new("2026-11-18", 1);
    // the same key again, another key with a taken name
    assert_eq!(w.d.join(Member::new(2, h(1), "P1", [0; 3], tuned(DEFAULT_TUNE)), wed), Err(Reason::NotNow));
    assert_eq!(w.d.join(Member::new(2, h(2), "p1", [0; 3], tuned(DEFAULT_TUNE)), wed), Err(Reason::NameTaken));
    assert!(w.d.room().member(2).is_none());
    // a run while one runs; no roll yet
    w.start(1, wed).unwrap();
    assert_eq!(w.start(1, wed), Err(Reason::NotNow));
    let mut fresh = World { d: daily(Vec::new()), out: Out::new() };
    fresh.d.join(Member::new(1, h(1), "A", [0; 3], tuned(DEFAULT_TUNE)), wed).unwrap();
    assert_eq!(fresh.start(1, wed), Err(Reason::DailyOff));
}

#[test]
fn a_queued_player_gets_a_run_planned_when_its_seat_comes() {
    let mut w = World::new("2026-11-18", 9);
    let late = at("2026-11-19") - 120_000;
    for id in 1..=9 {
        w.start(id, late).unwrap();
    }
    assert_eq!((w.d.room().runs().count(), w.d.room().queue().len(), w.loading(9)), (8, 1, None));
    // a seat frees after midnight: 9 has Wednesday's 10 and Thursday's 10
    let thu = at("2026-11-19") + 30_000;
    w.d.end_run(3, World::now(thu), thu, &mut w.out);
    assert_eq!(w.loading(9), Some(21));
    assert_eq!(w.d.room().member(9).unwrap().spot, Spot::Seat(2));
}

#[test]
fn a_run_over_midnight_keeps_its_day_until_the_grace_is_over() {
    let mut w = World::new("2026-11-18", 1);
    let start = at("2026-11-19") - 10 * 60_000;
    w.start(1, start).unwrap();
    let go = w.load(1, start);
    // 5-minute laps: the out lap ends 23:50:13 + 1 min, then attempt k ends 5 k min later
    let lap_end = |k: u32| 60_000 + 300_000 * k;
    w.lap(1, go, 1, lap_end(0));
    for k in 1..=10u32 {
        // attempt 3 (Wednesday's) and attempt 9 (Thursday's) are the days' best
        let ms = lap_end(k) - [0, 0, 1000, 0, 0, 0, 0, 0, 2000, 0][k as usize - 1];
        w.lap(1, go, k as u8 + 1, ms);
        if k == 2 {
            assert!(go + u64::from(ms) > at("2026-11-19"), "attempt 2 ends after midnight, still Wednesday's");
        }
    }
    // Wednesday: attempts 1-8 started before the grace ended (00:30), 1-7 ended before it; Thursday the rest
    let (wed, thu) = (w.entry("2026-11-18", 1), w.entry("2026-11-19", 1));
    assert_eq!((wed.used, thu.used), (8, 2));
    assert_eq!((wed.official.map(|r| r.ms), thu.official.map(|r| r.ms)), (Some(299_000), Some(298_000)));
    assert_eq!(w.d.drain_run_over()[0].1.why, RunEnd::Done);
    // the bank: 8 of Wednesday's 10, then Thursday's 10 came, 2 of them used
    assert_eq!(w.bank(1), 10);
}

// ---- standings, reputation, seasons, blind Sunday (phase 2b) ----

/// Players 1..=n hold the names P1..Pn from `day`.
fn players(d: &mut Daily, n: u16, day: &str) {
    for id in 1..=n {
        d.claim(h(id), &format!("P{id}"), at(day)).unwrap();
    }
}

/// Player `n` drove a lap of `ms` on `day`, `s` seconds into it (booked as a run would, the week file queued).
fn book_lap(d: &mut Daily, day: &str, n: u16, ms: u32, official: bool, s: u64) {
    let day = Day::parse(day).unwrap();
    let b = d.book_mut(Week::of(day));
    b.spend(day, h(n));
    b.lap(day, h(n), ms, official, day.start_ms() + s * 1000);
    d.save_week(Week::of(day));
}

fn total(d: &Daily, n: u16) -> u32 {
    d.reputation().get(&h(n)).total
}

fn rep_writes(d: &mut Daily) -> usize {
    d.drain_writes().iter().filter(|w| w.file == REPUTATION_FILE).count()
}

#[test]
fn days_and_the_week_are_awarded_once_when_final() {
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 4, "2026-11-16");
    // Monday: 3 tuned is fastest, so the podium is 2, 1, 4; Tuesday 1 alone; Sunday 2 improves
    book_lap(&mut d, "2026-11-16", 1, 80_000, true, 10);
    book_lap(&mut d, "2026-11-16", 2, 79_000, true, 10);
    book_lap(&mut d, "2026-11-16", 3, 78_000, false, 10);
    book_lap(&mut d, "2026-11-16", 4, 81_000, true, 10);
    book_lap(&mut d, "2026-11-17", 1, 77_000, true, 10);
    d.drain_writes();
    // Monday is final at Tuesday's first tick: 3+1, 2+1, 1+1 and nothing for the unofficial lap
    let lines = tick(&mut d, at("2026-11-17") + 1000);
    assert_eq!(lines, ["weekly: 2026-11-16 is final: 1. P3 1:18.000 (unofficial), 2. P2 1:19.000, 3. P1 1:20.000 (4 drivers)"]);
    assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3), total(&d, 4)], [3, 4, 0, 2]);
    assert_eq!((d.reputation().done, rep_writes(&mut d)), (Day::parse("2026-11-16"), 1));
    assert!(d.day_final(Day::parse("2026-11-16").unwrap()) && !d.day_final(Day::parse("2026-11-17").unwrap()));
    // again: nothing twice
    assert!(tick(&mut d, at("2026-11-17") + 2000).is_empty());
    assert_eq!((total(&d, 2), rep_writes(&mut d)), (4, 0));
    book_lap(&mut d, "2026-11-22", 2, 76_000, true, 10);
    // THIS WEEK before the end: places 50, 36, (unofficial), 30
    let t = d.table(Kind::Week, 0, See::Public, at("2026-11-22") + 3_600_000);
    let rows: Vec<(u32, &str, Option<u32>, bool, u32)> = t.rows.iter().map(|r| (r.place, r.name.as_str(), r.ms, r.official, r.points)).collect();
    assert_eq!(rows[2], (3, "P3", Some(78_000), false, 0));
    assert_eq!((rows[0].1, rows[0].2, rows[0].4, rows[1].4, rows[3].4), ("P2", None, 50, 36, 30), "blind Sunday hides the new leader's time");
    assert!(!t.closed && !d.week_final(t.week.unwrap()));
    // Monday: Tuesday to Sunday and the week's places
    let lines = tick(&mut d, at("2026-11-23") + 1000);
    assert!(lines.iter().any(|l| l == "weekly: 2026-W47 is final: 1. P2 1:16.000, 2. P1 1:17.000, 3. P3 1:18.000 (unofficial) (4 drivers)"), "{lines:?}");
    assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3), total(&d, 4)], [3 + 4 + 36, 4 + 4 + 50, 0, 2 + 30]);
    // LAST WEEK: final, every time shown, each driver's reputation of the week
    let t = d.table(Kind::LastWeek, 0, See::Public, at("2026-11-23") + 2000);
    assert!(t.closed);
    let rows: Vec<(&str, Option<u32>, u32)> = t.rows.iter().map(|r| (r.name.as_str(), r.ms, r.points)).collect();
    assert_eq!(rows, [("P2", Some(76_000), 58), ("P1", Some(77_000), 43), ("P3", Some(78_000), 0), ("P4", Some(81_000), 32)]);
    // reputation tables and tiers
    let t = d.table(Kind::AllTime, 0, See::Public, at("2026-11-23"));
    let rows: Vec<(&str, u32, Tier)> = t.rows.iter().map(|r| (r.name.as_str(), r.points, r.tier)).collect();
    assert_eq!(rows, [("P2", 58, Tier::Pro), ("P1", 43, Tier::Club), ("P4", 32, Tier::Club)]);
    assert_eq!(d.table(Kind::Season, 0, See::Public, at("2026-11-23")).season.map(|s| s.to_string()), Some("2026-Q4".into()));
}

/// #578 phase 3: `daily strike` removes a player's laps of the week; a day already final gives its points again
/// without them (the struck player's go, the players who move up get theirs), in the season and all time.
#[test]
fn a_strike_takes_a_final_days_points_back() {
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 3, "2026-11-16");
    book_lap(&mut d, "2026-11-16", 1, 78_000, true, 10);
    book_lap(&mut d, "2026-11-16", 2, 79_000, true, 10);
    book_lap(&mut d, "2026-11-16", 3, 80_000, true, 10);
    book_lap(&mut d, "2026-11-17", 1, 77_000, true, 10);
    // Monday is final: 3+1, 2+1, 1+1
    tick(&mut d, at("2026-11-17") + 3_600_000);
    assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [4, 3, 2]);
    d.drain_writes();
    let done = d.strike("p1", at("2026-11-17") + 7_200_000).unwrap();
    assert_eq!(done, "P1's times of 2026-W47 are struck (2026-11-16, 2026-11-17); the days already final gave their points again");
    assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [0, 4, 3]);
    assert_eq!([d.reputation().get(&h(1)).season, d.reputation().get(&h(2)).season], [0, 4]);
    // her attempts stay used, her laps are gone from both tables; both files are written
    let now = at("2026-11-17") + 7_200_000;
    assert_eq!(d.table(Kind::Today, 0, See::Admin, now).total, 0);
    assert_eq!(d.table(Kind::Week, 0, See::Admin, now).rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["P2", "P3"]);
    assert_eq!(d.book(Week::parse("2026-W47").unwrap()).unwrap().used(&h(1)), 2);
    let files: Vec<String> = d.drain_writes().into_iter().map(|w| w.file).collect();
    assert_eq!(files, ["weeks/2026-W47.txt", REPUTATION_FILE]);
    // nothing left to strike, nobody of that name
    assert!(d.strike("P1", now).unwrap_err().contains("has no time this week"));
    assert!(d.strike("P9", now).unwrap_err().contains("nobody holds"));
    // a restart awards nothing again: Monday stays as corrected
    tick(&mut d, at("2026-11-18") + 1000);
    assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [0, 4, 3]);
}

#[test]
fn a_day_waits_for_its_runs_or_their_grace() {
    let mut w = World::new("2026-11-18", 1);
    let start = at("2026-11-19") - 10 * 60_000;
    w.start(1, start).unwrap();
    let go = w.load(1, start);
    w.lap(1, go, 1, 60_000);
    w.lap(1, go, 2, 140_000);
    // after midnight the run still counts for Wednesday: Wednesday is not final
    w.tick(at("2026-11-19") + 10 * 60_000);
    assert_eq!(w.d.reputation().done, Day::parse("2026-11-17"));
    // its grace is over: the run counts for Thursday on, Wednesday is final
    w.tick(at("2026-11-19") + 30 * 60_000);
    assert_eq!((w.d.reputation().done, total(&w.d, 1)), (Day::parse("2026-11-18"), 4));
    // a run that ends after midnight, before its grace, frees the day at once
    let mut w = World::new("2026-11-18", 1);
    w.start(1, start).unwrap();
    let go = w.load(1, start);
    w.lap(1, go, 1, 60_000);
    w.lap(1, go, 2, 140_000);
    w.lap(1, go, 3, 720_000);
    assert!(go + 720_000 > at("2026-11-19"));
    w.d.end_run(1, World::now(go + 800_000), go + 800_000, &mut w.out);
    w.tick(go + 800_000);
    assert_eq!((w.d.reputation().done, total(&w.d, 1)), (Day::parse("2026-11-18"), 4));
}

/// A folder of the test's own, gone with it.
struct TmpDir(std::path::PathBuf);

impl TmpDir {
    fn new(name: &str) -> TmpDir {
        let d = std::env::temp_dir().join(format!("motor-net-daily-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        TmpDir(d)
    }

    /// What `d` wants written, written.
    fn save(&self, d: &mut Daily) {
        for w in d.drain_writes() {
            store::write(&self.0, &w).unwrap();
        }
    }

    /// The server started again from the folder.
    fn reopen(&self) -> Daily {
        Daily::new(DailyCfg { on: true, ..DailyCfg::default() }, store::open(&self.0).unwrap(), T)
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_restart_awards_nothing_twice_and_catches_up_after_downtime() {
    let dir = TmpDir::new("restart");
    let mut d = dir.reopen();
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 2, "2026-11-16");
    book_lap(&mut d, "2026-11-16", 1, 80_000, true, 10);
    book_lap(&mut d, "2026-11-18", 2, 79_000, true, 10);
    tick(&mut d, at("2026-11-19") + 3_600_000);
    assert_eq!((total(&d, 1), total(&d, 2), d.reputation().done), (4, 4, Day::parse("2026-11-18")));
    dir.save(&mut d);
    let rep = d.reputation().clone();
    // a restart on Thursday: nothing to award again
    let mut d = dir.reopen();
    assert_eq!(d.reputation(), &rep);
    tick(&mut d, at("2026-11-19") + 7_200_000);
    let writes = rep_writes(&mut d);
    assert_eq!((d.reputation(), writes), (&rep, 0));
    // the server was off from Thursday to the next Wednesday: the rest of W47 and its places on the first tick
    let mut d = dir.reopen();
    tick(&mut d, at("2026-11-25") + 3_600_000);
    assert_eq!((total(&d, 1), total(&d, 2), d.reputation().done), (4 + 36, 4 + 50, Day::parse("2026-11-24")));
    assert_eq!(d.week().unwrap().week.to_string(), "2026-W48");
    dir.save(&mut d);
    let rep = d.reputation().clone();
    let mut d = dir.reopen();
    tick(&mut d, at("2026-11-25") + 7_200_000);
    let writes = rep_writes(&mut d);
    assert_eq!((d.reputation(), writes), (&rep, 0));
}

#[test]
fn seasons_turn_after_week_13_and_after_week_53() {
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-03-23"));
    assert_eq!(d.week().unwrap().week.to_string(), "2026-W13");
    players(&mut d, 2, "2026-03-23");
    book_lap(&mut d, "2026-03-29", 1, 80_000, true, 10);
    // Monday of W14: Sunday and the week count for Q1, then Q2 starts
    let lines = tick(&mut d, at("2026-03-30") + 1000);
    assert!(lines.contains(&"weekly: season 2026-Q1 is over: 1. P1".to_string()), "{lines:?}");
    let r = d.reputation();
    assert_eq!((r.get(&h(1)), r.season.map(|s| s.to_string())), (Rep { season: 0, total: 54 }, Some("2026-Q2".into())));
    assert_eq!(r.last_season().map(|(s, top)| (s.to_string(), top.clone())), Some(("2026-Q1".into(), vec![h(1)])));
    assert_eq!((d.table(Kind::Season, 0, See::Public, at("2026-03-30")).total, d.table(Kind::AllTime, 0, See::Public, at("2026-03-30")).total), (0, 1));
    // W53: its days in 2027 still count for 2026-Q4; 2027-W01 is Q1
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-12-28"));
    players(&mut d, 2, "2026-12-28");
    book_lap(&mut d, "2027-01-01", 2, 80_000, true, 10);
    book_lap(&mut d, "2027-01-03", 1, 79_000, true, 10);
    tick(&mut d, at("2027-01-03"));
    assert_eq!((d.reputation().season.map(|s| s.to_string()), d.reputation().get(&h(2)).season), (Some("2026-Q4".into()), 4));
    tick(&mut d, at("2027-01-04") + 1000);
    let r = d.reputation();
    assert_eq!((r.season.map(|s| s.to_string()), r.last_season().map(|(s, t)| (s.to_string(), t.clone()))), (Some("2027-Q1".into()), Some(("2026-Q4".into(), vec![h(1), h(2)]))));
    assert_eq!((r.get(&h(1)).total, r.get(&h(2)).total), (4 + 50, 4 + 36));
}

#[test]
fn blind_sunday_shows_places_and_hides_new_top_ten_times() {
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 12, "2026-11-16");
    for n in 1..=12 {
        book_lap(&mut d, "2026-11-21", n, 70_000 + u32::from(n) * 1000, true, 10);
    }
    // Sunday: 3 takes the lead, 12 improves to 11th (outside the top 10)
    book_lap(&mut d, "2026-11-22", 3, 70_500, true, 3600);
    book_lap(&mut d, "2026-11-22", 12, 80_500, true, 7200);
    let sun = at("2026-11-22") + 10 * 3_600_000;
    let ms = |t: &Table| t.rows.iter().map(|r| (r.name.clone(), r.ms)).collect::<Vec<_>>();
    let t = d.table(Kind::Week, 0, See::Player(h(5)), sun);
    assert_eq!(ms(&t)[0], ("P3".into(), None), "a new top-10 time: the place only");
    assert_eq!(ms(&t)[1], ("P1".into(), Some(71_000)), "set before Sunday: shown");
    assert_eq!(ms(&t)[4], ("P5".into(), Some(75_000)), "the viewer's own row");
    let page2 = d.table(Kind::Week, 1, See::Player(h(5)), sun);
    assert_eq!(ms(&page2), [("P12".into(), Some(80_500)), ("P11".into(), Some(81_000))], "outside the top 10: shown");
    assert_eq!(ms(&d.table(Kind::Week, 0, See::Player(h(3)), sun))[0].1, Some(70_500), "its own player sees it");
    assert_eq!(ms(&d.table(Kind::Week, 0, See::Admin, sun))[0].1, Some(70_500));
    // TODAY on Sunday: its two laps, both in its top 10
    assert_eq!(ms(&d.table(Kind::Today, 0, See::Public, sun)), [("P3".into(), None), ("P12".into(), None)]);
    // the summary: the leader gap is hidden from the others, not from the leader
    let s5 = d.summary(&h(5), sun).unwrap();
    assert_eq!((s5.blind, s5.leader_gap_ms, s5.rank, s5.best), (true, None, Some(5), Some((75_000, true))));
    assert_eq!(d.summary(&h(3), sun).unwrap().leader_gap_ms, Some(500));
    // Saturday is not blind
    assert!(!d.summary(&h(5), at("2026-11-21") + 3_600_000).unwrap().blind);
    // once the week is final everything shows
    tick(&mut d, at("2026-11-23") + 1000);
    let t = d.table(Kind::LastWeek, 0, See::Public, at("2026-11-23") + 2000);
    assert!(t.closed && t.rows.iter().all(|r| r.ms.is_some()));
    // DailyBlind off
    d.cfg.blind = false;
    d.rep.done = None;
    assert_eq!(ms(&d.table(Kind::Week, 0, See::Public, sun))[0].1, Some(70_500));
}

#[test]
fn the_rank_change_since_the_last_visit() {
    let mut d = daily(Vec::new());
    let wed = at("2026-11-18");
    tick(&mut d, wed);
    players(&mut d, 3, "2026-11-18");
    assert_eq!(d.summary(&h(1), wed).unwrap().change, None, "no time, no visit");
    book_lap(&mut d, "2026-11-18", 1, 80_000, true, 3600);
    d.seen(&h(1), wed + 2 * 3_600_000);
    assert_eq!(d.summary(&h(1), wed + 3 * 3_600_000).unwrap().change, Some(Change { places: 0, beaten_by: None }));
    // 2 then 3 pass; 3 is the last to have done it
    book_lap(&mut d, "2026-11-18", 2, 79_000, true, 4 * 3600);
    book_lap(&mut d, "2026-11-18", 3, 78_000, true, 5 * 3600);
    let s = d.summary(&h(1), wed + 6 * 3_600_000).unwrap();
    assert_eq!((s.rank, s.ranked, s.change.clone()), (Some(3), 3, Some(Change { places: -2, beaten_by: Some("P3".into()) })));
    assert_eq!((s.leader_gap_ms, s.available, s.used_today, s.ends_in_ms, s.on_track), (Some(1000), 10, 1, 5 * DAY_MS - 6 * 3_600_000, 0));
    // the visit is stored in the week's file and read back
    d.seen(&h(1), wed + 6 * 3_600_000);
    let file = d.drain_writes().into_iter().find(|w| w.file == "weeks/2026-W47.txt").unwrap();
    assert!(file.text.contains(&format!("Seen {} rank=3 at=2026-11-18T06:00:00Z", h(1))), "{}", file.text);
    let book = Book::parse(Week::of_unix_ms(wed), &file.text).unwrap();
    assert_eq!(book.seen(&h(1)).map(|s| s.rank), Some(Some(3)));
    // 1 improves to first: up 2
    book_lap(&mut d, "2026-11-18", 1, 77_000, true, 7 * 3600);
    assert_eq!(d.summary(&h(1), wed + 8 * 3_600_000).unwrap().change, Some(Change { places: 2, beaten_by: None }));
    // an unknown key leaves no Seen line; the next week starts without a change
    d.seen(&h(9), wed);
    assert!(d.book(Week::of_unix_ms(wed)).unwrap().seen(&h(9)).is_none());
    tick(&mut d, at("2026-11-23"));
    assert_eq!(d.summary(&h(1), at("2026-11-23")).unwrap().change, None);
}

#[test]
fn pinned_files_decide_what_is_official() {
    let mut w = World::new("2026-11-18", 0);
    let (track, car) = (w.d.week().unwrap().track, w.d.week().unwrap().car);
    let mut fp = tuned(DEFAULT_TUNE);
    fp.tracks = [0x11; 8];
    fp.cars = [0x22; 14];
    assert!(!w.d.pin(&Fingerprint::default(), "Ann", at("2026-11-18")), "a game that reported nothing");
    assert!(w.d.pin(&fp, "Ann", at("2026-11-18")));
    assert!(w.d.drain_writes().iter().any(|x| x.file == store::REFERENCE_FILE));
    let mut other_car = fp;
    other_car.cars[usize::from(car) - 1] = 0x33;
    let mut other_track = fp;
    other_track.tracks[usize::from(track) % 8] = 0x33;
    assert!(w.d.official(&fp, track, car) && !w.d.official(&other_car, track, car));
    assert!(w.d.official(&other_track, track, car), "another track's file does not matter");
    // a run plans with it
    let wed = at("2026-11-18") + 3_600_000;
    w.d.join(Member::new(1, h(1), "A", [0; 3], other_car), wed).unwrap();
    w.start(1, wed).unwrap();
    assert!(!w.d.room().runs().next().unwrap().1.plan.official);
    // #816: an official lap goes to the records too, an unofficial one does not
    w.d.join(Member::new(2, h(2), "B", [0; 3], fp), wed).unwrap();
    w.start(2, wed).unwrap();
    let (go1, go2) = (w.load(1, wed), w.load(2, wed));
    w.lap(1, go1, 1, 60_000);
    w.lap(1, go1, 2, 120_000);
    w.lap(2, go2, 1, 60_000);
    w.lap(2, go2, 2, 121_000);
    let laps = w.d.drain_laps();
    let got: Vec<_> = laps.iter().map(|l| (l.hash, l.name.as_str(), l.track, l.car, l.ms)).collect();
    assert_eq!(got, [(h(2), "B", track, car, 61_000)]);
    assert!(w.d.drain_laps().is_empty());
}

#[test]
fn monday_ends_an_old_week_run_after_its_grace() {
    let mut w = World::new("2026-11-22", 2);
    let start = at("2026-11-23") - 5 * 60_000;
    w.start(1, start).unwrap();
    let go = w.load(1, start);
    w.lap(1, go, 1, 60_000);
    let old = w.d.week().unwrap().clone();
    // Monday 00:00: a new week rolls; the run goes on, its attempts are Sunday's
    w.lap(1, go, 2, 400_000);
    assert_eq!(w.d.week().unwrap().week.to_string(), "2026-W48");
    assert_eq!((w.entry("2026-11-22", 1).used, w.bank(1)), (2, 8));
    // a run started on Monday is on the new week's track, from the new week's bank, and alone on its grid
    let mon = at("2026-11-23") + 60_000;
    w.start(2, mon).unwrap();
    let grid = w.out.iter().rev().find_map(|(p, m)| match m {
        ServerMsg::StartLoading { track, grid, .. } if *p == 2 => Some((*track, grid.clone())),
        _ => None,
    });
    let (track, grid) = grid.unwrap();
    assert_eq!((track, grid[0].player, grid[1].player), (w.d.week().unwrap().track, 0, 2));
    assert_ne!(track, old.track);
    w.load(2, mon);
    // the grace (30 min) ends the old run
    w.tick(at("2026-11-23") + 30 * 60_000 - 1);
    assert!(w.d.drain_run_over().is_empty());
    w.tick(at("2026-11-23") + 30 * 60_000);
    let over = w.d.drain_run_over();
    assert_eq!((over.len(), over[0].0, over[0].1.why, over[0].1.week), (1, 1, RunEnd::WeekOver, old.week));
    // Monday's bank for player 1: 10 again, nothing of Sunday's run taken from it
    w.start(1, at("2026-11-23") + 31 * 60_000).unwrap();
    assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
}

// ---- the ghosts (phase 4) ----

use crate::proto::{StateBody, LEADER_SLOT, MDE_BYTES};

impl World {
    /// `player`'s run that went at `go` drives race clock `from` to `to` (ms), one state every 33 ms marked `mark`.
    fn drive(&mut self, player: PlayerId, go: u64, from: u32, to: u32, mark: u8) {
        let mut c = from;
        while c < to {
            let body = StateBody { clock_ms: f64::from(c), block: [mark; MDE_BYTES], vel: [0.0; 3], ang: [0.0; 3], respawns: 0, lap: 1, keys: 0, finished_ms: None };
            self.msg(player, ClientMsg::State(body.to_bytes()), go + u64::from(c));
            c += 33;
        }
    }

    /// `player` starts a run at `unix`, drives its out lap of 10 s and then laps of `laps` ms (states marked with the
    /// player's number, and one past the last line), and quits. The answer is GO.
    fn run(&mut self, player: PlayerId, unix: u64, laps: &[u32]) -> u64 {
        self.start(player, unix).unwrap();
        let go = self.load(player, unix + 1000);
        let mut t = 10_000;
        self.drive(player, go, 0, t, player as u8);
        self.lap(player, go, 1, t);
        for (i, ms) in laps.iter().enumerate() {
            self.drive(player, go, t, t + ms, player as u8);
            t += ms;
            self.lap(player, go, i as u8 + 2, t);
        }
        self.drive(player, go, t, t + 1, player as u8);
        let end = go + u64::from(t) + 1000;
        self.d.end_run(player, World::now(end), end, &mut self.out);
        go
    }

    /// The newest `DailyGhosts` to `player`, as (kind, name, ms, place).
    fn ghosts(&self, player: PlayerId) -> Option<Vec<(GhostKind, String, u32, u32)>> {
        self.out.iter().rev().find_map(|(p, m)| match m {
            ServerMsg::DailyGhosts(rows) if *p == player => Some(rows.iter().map(|g| (g.kind, g.name.clone(), g.ms, g.place)).collect()),
            _ => None,
        })
    }
}

#[test]
fn the_leader_and_my_best_ghosts_follow_the_week() {
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let week = Week::of_unix_ms(wed);
    let mut w = World::new("2026-11-18", 2);
    // P1: nothing to chase on the first timed lap; each new best is its MY BEST a moment after the line; leading, no
    // LEADER
    w.start(1, wed).unwrap();
    let go = w.load(1, wed + 1000);
    w.drive(1, go, 0, 10_000, 1);
    w.lap(1, go, 1, 10_000);
    assert_eq!(w.ghosts(1), None, "no lap kept yet: nothing to tell");
    w.drive(1, go, 10_000, 19_000, 1);
    w.lap(1, go, 2, 19_000);
    w.drive(1, go, 19_000, 19_001, 1);
    assert_eq!(w.ghosts(1), Some(vec![(GhostKind::MyBest, "P1".into(), 9000, 1)]));
    w.drive(1, go, 19_001, 27_000, 1);
    w.lap(1, go, 3, 27_000);
    w.drive(1, go, 27_000, 36_000, 1);
    assert_eq!(w.ghosts(1), Some(vec![(GhostKind::MyBest, "P1".into(), 8000, 1)]));
    // a slower lap is not kept
    w.lap(1, go, 4, 36_000);
    w.drive(1, go, 36_000, 36_001, 1);
    w.d.end_run(1, World::now(go + 37_000), go + 37_000, &mut w.out);
    assert_eq!(w.d.tapes().get(week, &h(1)).map(|k| (k.ms, k.official)), Some((8000, true)));
    // P2: P1's lap is LEADER from the first timed lap on, on P2's clock; P2's own lap is MY BEST from then on
    w.start(2, wed + 600_000).unwrap();
    let go2 = w.load(2, wed + 601_000);
    w.drive(2, go2, 0, 10_000, 2);
    w.lap(2, go2, 1, 10_000);
    assert_eq!(w.ghosts(2), Some(vec![(GhostKind::Leader, "P1".into(), 8000, 1)]));
    w.out.clear();
    w.d.relay(World::now(go2 + 10_500), &mut w.out);
    let leader = w.d.tapes().tape(week, &h(1)).unwrap().clone();
    let due = leader.states.iter().map(ghost::clock_of).filter(|c| *c <= 500.0).fold(f64::MIN, f64::max);
    let got: Vec<(u8, f64, u8)> = w.out.iter().filter_map(|(p, m)| if let (2, ServerMsg::States(l)) = (p, m) { Some(l) } else { None }).flatten().map(|(s, b)| (*s, StateBody::from_bytes(b).clock_ms, b[8])).collect();
    assert_eq!(got, vec![(LEADER_SLOT, 10_000.0 + due, 1)], "P1's state, on P2's lap clock");
    w.drive(2, go2, 10_000, 19_500, 2);
    w.lap(2, go2, 2, 19_500);
    w.drive(2, go2, 19_500, 19_501, 2);
    assert_eq!(w.ghosts(2), Some(vec![(GhostKind::Leader, "P1".into(), 8000, 1), (GhostKind::MyBest, "P2".into(), 9500, 2)]));
    let files: Vec<(String, bool)> = w.d.drain_tapes().into_iter().map(|t| (t.file, t.bytes.is_some())).collect();
    assert_eq!(files, [(LapTape::file(week, &h(1)), true), (LapTape::file(week, &h(2)), true)]);
    // the admin's look at a lap
    let later = go2 + 20_000;
    let r = w.d.replay("p2", later).unwrap();
    assert_eq!((r.ms, r.archive_name.as_str()), (9500, "2026-W47-P2"));
    assert!(r.line.starts_with("P2's lap of 2026-W47: 0:09.500 (official)"), "{}", r.line);
    assert_eq!(LapTape::decode(week, h(2), &r.tape).map(|l| l.ms), Ok(9500));
    assert!(w.d.replay("Nobody", later).is_err());
    assert!(w.d.status(later).ends_with(&format!("2 best-lap tapes, 0.0 of {} MB", w.d.cfg.tape_bytes >> 20)), "{}", w.d.status(later));
    // a strike takes the lap away: P2 leads, and from its next lap on it has no LEADER
    w.d.strike("P1", later).unwrap();
    assert!(w.d.tapes().get(week, &h(1)).is_none());
    assert!(w.d.replay("P1", later).unwrap_err().contains("no lap of 2026-W47"));
    assert_eq!(w.d.pick(week, &h(2), GhostKind::Leader), None);
    w.drive(2, go2, 19_501, 29_500, 2);
    w.lap(2, go2, 3, 29_500);
    assert_eq!(w.ghosts(2), Some(vec![(GhostKind::MyBest, "P2".into(), 9500, 1)]));
}

#[test]
fn the_leader_ghost_is_the_fastest_official_lap_the_viewer_may_see() {
    // Saturday: P3 drives 9 s; blind Sunday: P1 8 s, and P4 7 s with changed tuning (unofficial)
    let sat = at("2026-11-21") + 10 * 3_600_000;
    let sun = at("2026-11-22") + 10 * 3_600_000;
    let week = Week::of_unix_ms(sun);
    let mut w = World::new("2026-11-21", 3);
    w.d.join(Member::new(4, h(4), "P4", [4; 3], tuned(1)), sat).unwrap();
    w.run(3, sat, &[9000]);
    w.run(1, sun, &[8000]);
    w.run(4, sun + 600_000, &[7000]);
    let leader = |w: &World, viewer: u16| w.d.pick(week, &h(viewer), GhostKind::Leader).map(|(t, r)| (t.hash, r.place));
    // P1's time is hidden from P2 and P3, P4's is unofficial: P2 chases P3; P3 and P1 see nobody ahead
    assert_eq!(leader(&w, 2), Some((h(3), 3)));
    assert_eq!((leader(&w, 3), leader(&w, 1)), (None, None));
    assert_eq!(w.d.pick(week, &h(4), GhostKind::MyBest).map(|(t, r)| (t.ms, r.official, r.place)), Some((7000, false, 1)));
    // without blind Sunday P1 leads for everybody
    w.d.cfg.blind = false;
    assert_eq!((leader(&w, 2), leader(&w, 3), leader(&w, 4)), (Some((h(1), 2)), Some((h(1), 2)), Some((h(1), 2))));
    w.d.cfg.blind = true;
    // Monday: the week is final; its official laps stay as a record (at most 3), the unofficial one goes
    let lines = w.tick(at("2026-11-23") + 60_000);
    assert_eq!(w.d.tapes().iter().map(|(wk, h, _)| (wk, *h)).collect::<Vec<_>>(), [(week, h(1)), (week, h(3))]);
    assert!(lines.iter().any(|l| l == "weekly: 2026-W47 is final: 2 best laps kept as a record, 1 other tapes removed"), "{lines:?}");
    assert_eq!(w.d.drain_tapes().iter().filter(|t| t.bytes.is_none()).map(|t| t.file.clone()).collect::<Vec<_>>(), [LapTape::file(week, &h(4))]);
}

// ---- the feed (#784) ----

fn feeding() -> Daily {
    Daily::new(DailyCfg { on: true, feed: Some("feed.txt".into()), ..DailyCfg::default() }, Loaded { salt: [7; 16], ..Loaded::default() }, T)
}

/// The `kind`s of feed lines.
fn kinds(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| l.split("\"kind\":\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("?").to_owned()).collect()
}

/// Player `n`'s lap booked as a run's end does (`book_lap`), and told as `apply` does.
fn told_lap(d: &mut Daily, day: &str, n: u16, ms: u32, s: u64) -> Vec<String> {
    let day = Day::parse(day).unwrap();
    let week = Week::of(day);
    let before = d.books.get(&week).map(standings::week).unwrap_or_default();
    book_lap(d, &day.to_string(), n, ms, true, s);
    d.feed_lap(week, h(n), &before, day.start_ms() + s * 1000);
    d.drain_feed()
}

#[test]
fn a_feed_that_is_not_set_tells_nothing() {
    let mut d = daily(Vec::new());
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 2, "2026-11-16");
    assert!(told_lap(&mut d, "2026-11-17", 1, 80_000, 10).is_empty());
    assert!(d.drain_feed().is_empty());
}

#[test]
fn a_week_is_told_once_also_after_a_restart() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16") + 3000);
    let lines = d.drain_feed();
    assert_eq!(kinds(&lines), ["week_rolled"]);
    let w = d.week().unwrap().clone();
    assert!(lines[0].contains(&format!("\"week\":\"2026-W47\",\"track\":{},", w.track)) && lines[0].contains("\"attempts\":10,\"ends_ms\":") && lines[0].contains("\"blind\":true"), "{}", lines[0]);
    assert!(lines[0].contains(&format!("\"at_ms\":{}", at("2026-11-16") + 3000)));
    assert!(tick(&mut d, at("2026-11-17")).is_empty() && d.drain_feed().is_empty());
    // the server starts again from its files and from the feed's keys: nothing is told again
    let keys = feed::keys(&lines.join("\n"));
    let mut again = Daily::new(
        DailyCfg { on: true, feed: Some("feed.txt".into()), ..DailyCfg::default() },
        Loaded { salt: [7; 16], weeks: vec![w], feed_seen: keys.clone(), ..Loaded::default() },
        T,
    );
    tick(&mut again, at("2026-11-17"));
    assert!(again.drain_feed().is_empty());
    // a week rolled while the feed knew nothing of it is told when the roll happens: a reroll is a new event
    let mut d = feeding();
    d.feed = Feed::new(true, keys);
    tick(&mut d, at("2026-11-16") + 3000);
    assert!(d.drain_feed().is_empty(), "the same roll, the same key");
    assert!(d.reroll(at("2026-11-16") + 4000).is_ok());
    assert_eq!(kinds(&d.drain_feed()), ["week_rolled"]);
}

#[test]
fn a_new_leader_and_a_climb_are_told_and_nothing_else() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16"));
    d.drain_feed();
    players(&mut d, 4, "2026-11-16");
    // the first lap of the week leads
    let l = told_lap(&mut d, "2026-11-17", 1, 80_000, 10);
    assert_eq!(kinds(&l), ["lap"]);
    assert!(l[0].contains("\"name\":\"P1\",\"ms\":80000,\"official\":true,\"from\":null,\"to\":1,\"prev_ms\":null,\"leader_ms\":null,"), "{}", l[0]);
    // a second driver: second place, told with the leader's time
    let l = told_lap(&mut d, "2026-11-17", 2, 85_000, 20);
    assert!(l[0].contains("\"from\":null,\"to\":2,\"prev_ms\":null,\"leader_ms\":80000,\"lap_at_ms\":") && l[0].contains("\"passed\":[]"), "{}", l[0]);
    // better, but the same place: not told
    assert!(told_lap(&mut d, "2026-11-17", 2, 84_000, 30).is_empty());
    // a slower lap changes nothing
    assert!(told_lap(&mut d, "2026-11-17", 2, 99_000, 40).is_empty());
    // 3rd, then a climb to 2nd past P2
    assert_eq!(kinds(&told_lap(&mut d, "2026-11-18", 3, 90_000, 10)), ["lap"]);
    let l = told_lap(&mut d, "2026-11-18", 3, 82_000, 20);
    assert!(l[0].contains("\"name\":\"P3\",\"ms\":82000,\"official\":true,\"from\":3,\"to\":2,\"prev_ms\":90000,\"leader_ms\":80000,") && l[0].contains("\"passed\":[\"P2\"]"), "{}", l[0]);
    assert!(l[0].contains("\"drivers\":3,\"top\":[{\"place\":1,\"name\":\"P1\",\"ms\":80000,\"official\":true},{\"place\":2,\"name\":\"P3\",\"ms\":82000"), "{}", l[0]);
    // the leader improving its own time is a new fastest lap
    let l = told_lap(&mut d, "2026-11-18", 1, 79_000, 30);
    assert!(l[0].contains("\"from\":1,\"to\":1,\"prev_ms\":80000,\"leader_ms\":80000,"), "{}", l[0]);
    // the line has names and no key hash
    assert!(!l[0].contains(&h(1).to_string()));
}

#[test]
fn only_the_top_ten_is_told() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 12, "2026-11-16");
    d.drain_feed();
    for n in 1..=12 {
        let told = told_lap(&mut d, "2026-11-17", n, 70_000 + u32::from(n) * 1000, 10);
        assert_eq!(told.len(), usize::from(n <= 10), "P{n}");
    }
    // 12th improves to 11th: still outside; to 10th: told
    assert!(told_lap(&mut d, "2026-11-18", 12, 80_500, 10).is_empty());
    assert_eq!(kinds(&told_lap(&mut d, "2026-11-18", 12, 79_500, 20)), ["lap"], "it beats the 10th's 80000");
}

#[test]
fn blind_sunday_is_told_once_and_leaks_nothing() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 3, "2026-11-16");
    told_lap(&mut d, "2026-11-21", 1, 71_000, 10);
    told_lap(&mut d, "2026-11-21", 2, 72_000, 10);
    d.drain_feed();
    // Saturday night: nothing; Sunday 00:00: blind starts, once
    assert!(tick(&mut d, at("2026-11-22") - 1000).is_empty() && d.drain_feed().is_empty());
    tick(&mut d, at("2026-11-22") + 1000);
    let lines = d.drain_feed();
    assert_eq!(kinds(&lines), ["blind_started"]);
    assert!(lines[0].contains("\"week\":\"2026-W47\"") && lines[0].contains("\"hidden\":10"), "{}", lines[0]);
    tick(&mut d, at("2026-11-22") + 3_600_000);
    assert!(d.drain_feed().is_empty());
    // a restart on Sunday does not tell it again
    let mut again = Daily::new(
        DailyCfg { on: true, feed: Some("feed.txt".into()), ..DailyCfg::default() },
        Loaded { salt: [7; 16], weeks: d.weeks().to_vec(), feed_seen: feed::keys(&lines.join("\n")), ..Loaded::default() },
        T,
    );
    tick(&mut again, at("2026-11-22") + 7_200_000);
    assert!(again.drain_feed().is_empty());
    // a new time in the top 10 is hidden: not told; neither as a lead nor as a climb
    assert!(told_lap(&mut d, "2026-11-22", 3, 69_000, 7200).is_empty());
    assert!(told_lap(&mut d, "2026-11-22", 2, 70_000, 7300).is_empty());
    // and a time that is public does not carry a hidden one: P1's Saturday lap passing nobody
    assert!(told_lap(&mut d, "2026-11-22", 1, 71_500, 7400).is_empty(), "slower than its own best");
    // DailyBlind off: no blind start, and the laps are told
    let mut open = Daily::new(DailyCfg { on: true, blind: false, feed: Some("feed.txt".into()), ..DailyCfg::default() }, Loaded { salt: [7; 16], ..Loaded::default() }, T);
    tick(&mut open, at("2026-11-16"));
    players(&mut open, 1, "2026-11-16");
    open.drain_feed();
    tick(&mut open, at("2026-11-22") + 1000);
    assert!(open.drain_feed().is_empty());
    assert_eq!(kinds(&told_lap(&mut open, "2026-11-22", 1, 69_000, 7200)), ["lap"]);
}

#[test]
fn a_hidden_time_is_never_the_gap_or_the_old_time() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 3, "2026-11-16");
    // P1 leads before Sunday; P2 takes the lead on Sunday (hidden); P3 is 10th or better with a public time of Saturday
    told_lap(&mut d, "2026-11-21", 1, 71_000, 10);
    told_lap(&mut d, "2026-11-22", 2, 69_000, 3600);
    d.drain_feed();
    // P3's Sunday lap would be hidden: nothing. But a public Saturday lap by P3 booked late is not possible: the lap is
    // its own time. So check the notice a Saturday lap makes while a hidden lap leads: the leader's time is not told.
    let before = d.books.get(&Week::of(Day::parse("2026-11-22").unwrap())).map(standings::week).unwrap_or_default();
    book_lap(&mut d, "2026-11-21", 3, 70_500, true, 100);
    d.feed_lap(Week::of(Day::parse("2026-11-21").unwrap()), h(3), &before, at("2026-11-22") + 5000);
    let lines = d.drain_feed();
    assert_eq!(kinds(&lines), ["lap"]);
    assert!(lines[0].contains("\"leader_ms\":null,"), "the leader's time is hidden: {}", lines[0]);
    assert!(!lines[0].contains("69000"), "{}", lines[0]);
}

#[test]
fn the_week_and_the_season_end_with_a_final_top_ten_and_a_podium() {
    let mut d = feeding();
    tick(&mut d, at("2026-11-16"));
    players(&mut d, 3, "2026-11-16");
    book_lap(&mut d, "2026-11-17", 1, 80_000, true, 10);
    book_lap(&mut d, "2026-11-18", 2, 79_000, true, 10);
    book_lap(&mut d, "2026-11-22", 3, 78_000, false, 10);
    d.drain_feed();
    tick(&mut d, at("2026-11-23") + 1000);
    let lines = d.drain_feed();
    assert_eq!(kinds(&lines), ["week_final", "week_rolled"]);
    let f = &lines[0];
    assert!(f.contains("\"week\":\"2026-W47\"") && f.contains("\"drivers\":3,\"top\":[{\"place\":1,\"name\":\"P3\",\"ms\":78000,\"official\":false,\"points\":0,\"tier\":\"Rookie\"},"), "an unofficial lap is marked and earns no points: {f}");
    assert!(f.contains("{\"place\":2,\"name\":\"P2\",\"ms\":79000,\"official\":true,\"points\":50,\"tier\":\"Pro\"}"), "{f}");
    assert!(f.contains("{\"name\":\"P2\",\"from\":\"Rookie\",\"to\":\"Pro\"}"), "{f}");
    // not told again by the next ticks
    tick(&mut d, at("2026-11-24"));
    assert!(d.drain_feed().is_empty());
    // a season: its podium
    let mut d = feeding();
    tick(&mut d, at("2026-12-28"));
    players(&mut d, 2, "2026-12-28");
    book_lap(&mut d, "2027-01-01", 2, 80_000, true, 10);
    book_lap(&mut d, "2027-01-03", 1, 79_000, true, 10);
    d.drain_feed();
    tick(&mut d, at("2027-01-04") + 1000);
    let lines = d.drain_feed();
    assert_eq!(kinds(&lines), ["week_final", "season_over", "week_rolled"], "{lines:?}");
    assert!(lines[1].ends_with("\"season\":\"2026-Q4\",\"podium\":[\"P1\",\"P2\"]}"), "{}", lines[1]);
}

#[test]
fn a_run_that_ends_a_lap_tells_the_feed() {
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::with("2026-11-18", 2, DailyCfg { on: true, feed: Some("feed.txt".into()), ..DailyCfg::default() });
    assert_eq!(kinds(&w.d.drain_feed()), ["week_rolled"]);
    w.start(1, wed).unwrap();
    let go = w.load(1, wed + 5000);
    w.lap(1, go, 1, 60_000);
    w.lap(1, go, 2, 140_000);
    let lines = w.d.drain_feed();
    assert_eq!(kinds(&lines), ["lap"]);
    assert!(lines[0].contains("\"name\":\"P1\",\"ms\":80000,") && lines[0].contains("\"from\":null,\"to\":1,"), "{}", lines[0]);
    w.d.end_run(1, World::now(go + 150_000), go + 150_000, &mut w.out);
    // a void lap tells nothing: P2 quits the run's out lap by ending it at once
    let later = wed + 3_600_000;
    w.start(2, later).unwrap();
    let go = w.load(2, later);
    w.lap(2, go, 1, 60_000);
    w.lap(2, go, 2, 138_000);
    let lines = w.d.drain_feed();
    assert!(lines[0].contains("\"name\":\"P2\",\"ms\":78000,\"official\":true,\"from\":null,\"to\":1,\"prev_ms\":null,\"leader_ms\":80000,"), "{}", lines[0]);
}

// ---- #835 phase 4: the weekly laps' race reports ----

fn profile(team: &str) -> Profile {
    Profile { team: team.into(), manual: false, controller: crate::proto::Controller::Wheel, paint: [[1; 3], [2; 3], [3; 3]] }
}

/// An official lap's report waits for the lap's tape (a state past its line, or the run's end); a void lap, an
/// unofficial game and an unpinned server give none; a lap that was never taped goes at the run's end without one.
#[test]
fn official_laps_wait_for_their_tapes_for_the_report() {
    let wed = at("2026-11-18") + 10 * 3_600_000;
    let mut w = World::new("2026-11-18", 0);
    let (track, car) = (w.d.week().unwrap().track, w.d.week().unwrap().car);
    let mut fp = tuned(DEFAULT_TUNE);
    (fp.tracks, fp.cars) = ([0x11; 8], [0x22; 14]);
    let mut other_car = fp;
    other_car.cars[usize::from(car) - 1] = 0x33;
    w.d.join(Member::new(1, h(1), "A", [5, 6, 7], fp).with_profile(Some(profile("T"))), wed).unwrap();
    w.d.join(Member::new(2, h(2), "B", [0; 3], other_car).with_profile(Some(profile("T"))), wed).unwrap();
    // no pin: nothing is official
    w.run(1, wed, &[9000]);
    assert!(w.d.drain_uploads().is_empty() && w.d.drain_laps().is_empty());
    assert!(w.d.pin(&fp, "A", wed));
    // another car file: not official
    w.run(2, wed + 60_000, &[9000]);
    assert!(w.d.drain_uploads().is_empty());
    // A's run: attempt 1 counts, 2 is too short (void), 3 comes with no states at all
    let t0 = wed + 120_000;
    w.start(1, t0).unwrap();
    let go = w.load(1, t0 + 1000);
    w.drive(1, go, 0, 10_000, 1);
    w.lap(1, go, 1, 10_000);
    w.drive(1, go, 10_000, 19_000, 1);
    w.lap(1, go, 2, 19_000);
    assert!(w.d.drain_uploads().is_empty(), "the tape waits for a state past the line");
    assert_eq!(w.d.drain_laps().len(), 1, "the record does not wait");
    w.drive(1, go, 19_000, 19_001, 1);
    let ups = w.d.drain_uploads();
    let [u] = &ups[..] else { panic!("{ups:?}") };
    let tape = u.tape.as_ref().expect("its tape");
    assert_eq!((u.lap.hash, u.lap.name.as_str(), u.lap.track, u.lap.car, u.lap.ms, u.lap.at_ms), (h(1), "A", track, car, 9000, (go + 19_000) / 1000 * 1000));
    assert_eq!((u.colour, u.profile.as_ref().map(|p| p.team.as_str()), tape.ms, tape.official), ([5, 6, 7], Some("T"), 9000, true));
    assert!(tape.states.len() > 10);
    w.lap(1, go, 3, 22_000);
    // the game tells another team before the next lap: the report has it
    w.d.set_profile(1, profile("U"));
    w.lap(1, go, 4, 31_000);
    assert!(w.d.drain_uploads().is_empty(), "no state past the line yet, and the void lap gives none");
    w.d.end_run(1, World::now(go + 32_000), go + 32_000, &mut w.out);
    let ups = w.d.drain_uploads();
    let [u] = &ups[..] else { panic!("{ups:?}") };
    assert_eq!((u.lap.ms, u.tape.is_none(), u.profile.as_ref().map(|p| p.team.as_str())), (9000, true, Some("U")), "attempt 3: no states, no tape");
    assert!(w.d.drain_uploads().is_empty());
}
