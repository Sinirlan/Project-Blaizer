use super::*;

/// A folder of this test's own, gone with it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("motor-net-daily-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn day(s: &str) -> Day {
    Day::parse(s).unwrap()
}

fn h(n: u8) -> KeyHash {
    KeyHash([n; HASH_BYTES])
}

#[test]
fn key_hashes_are_salted_and_stable() {
    let (a, b) = (KeyHasher::new([1; 16]), KeyHasher::new([2; 16]));
    let key: PlayerKey = std::array::from_fn(|i| i as u8 + 1);
    let mut other = key;
    other[15] ^= 1;
    assert_eq!(a.hash(&key), a.hash(&key));
    assert_ne!(a.hash(&key), a.hash(&other));
    assert_ne!(a.hash(&key), b.hash(&key), "another server, another hash");
    assert_eq!(a.hash(&NO_KEY), None);
    let hash = a.hash(&key).unwrap();
    assert_eq!(KeyHash::parse(&hash.to_string()), Some(hash));
    assert_eq!(KeyHash::parse("xyz"), None);
}

#[test]
fn the_first_key_holds_a_name() {
    let mut p = Players::default();
    let d = day("2026-11-16");
    assert_eq!(p.claim(h(1), "Ann", d, 10), Ok(true));
    assert_eq!(p.claim(h(1), "Ann", d, 10), Ok(false), "nothing new");
    // another key: any case, spaces around
    assert_eq!(p.claim(h(2), " aNN ", d, 10), Err(Reason::NameTaken));
    assert_eq!(p.claim(h(2), "Bob", d, 10), Ok(true));
    assert_eq!(p.claim(h(3), "\u{7}", d, 10), Err(Reason::BadName));
    let ann = p.get(&h(1)).unwrap();
    assert_eq!((ann.first, ann.claim, ann.last_lap, ann.bank, ann.refill), (d, Some(d), None, 10, d));
    // the owner may change the case: the claim stays as it was
    let later = Day(d.0 + 5);
    assert_eq!(p.claim(h(1), "ANN", later, 10), Ok(true));
    assert_eq!((p.get(&h(1)).unwrap().name.as_str(), p.get(&h(1)).unwrap().claim), ("ANN", Some(d)));
    // a non-ASCII name compares without case too
    assert_eq!(p.claim(h(4), "Żaneta", d, 10), Ok(true));
    assert_eq!(p.claim(h(5), "żANETA", d, 10), Err(Reason::NameTaken));
}

#[test]
fn a_new_name_moves_the_claim() {
    let mut p = Players::default();
    let d = day("2026-11-16");
    p.claim(h(1), "Ann", d, 10).unwrap();
    p.claim(h(2), "Bob", d, 10).unwrap();
    // Ann cannot take Bob's name, and keeps her own
    assert_eq!(p.claim(h(1), "Bob", d, 10), Err(Reason::NameTaken));
    assert_eq!(p.holder("ann", d).map(|p| p.hash), Some(h(1)));
    // she becomes Cid: Ann is free for anybody
    assert_eq!(p.claim(h(1), "Cid", Day(d.0 + 1), 10), Ok(true));
    assert_eq!(p.get(&h(1)).unwrap().claim, Some(Day(d.0 + 1)));
    assert!(p.holder("Ann", d).is_none());
    assert_eq!(p.claim(h(3), "Ann", d, 10), Ok(true));
}

#[test]
fn a_claim_lapses_without_weekly_laps_and_can_be_released() {
    let mut p = Players::default();
    let d = day("2026-01-05");
    p.claim(h(1), "Ann", d, 10).unwrap();
    let lapse = Day(d.0 + LAPSE_DAYS);
    assert!(p.get(&h(1)).unwrap().holds_name(lapse));
    assert!(!p.get(&h(1)).unwrap().holds_name(Day(lapse.0 + 1)));
    // a lap keeps it alive from that day
    assert!(p.note_lap(&h(1), Day(d.0 + 60)));
    assert!(!p.note_lap(&h(1), Day(d.0 + 30)), "an older lap changes nothing");
    assert!(!p.note_lap(&h(9), d), "no such player");
    assert!(p.get(&h(1)).unwrap().holds_name(Day(d.0 + 60 + LAPSE_DAYS)));
    let gone = Day(d.0 + 61 + LAPSE_DAYS);
    assert!(!p.get(&h(1)).unwrap().holds_name(gone));
    // lapsed: another key takes the name; the old owner comes back and is refused
    assert_eq!(p.claim(h(2), "Ann", gone, 10), Ok(true));
    assert_eq!(p.claim(h(1), "Ann", gone, 10), Err(Reason::NameTaken));
    // an admin releases it: the old owner gets it back, from that day
    assert!(p.release("ANN", gone));
    assert!(!p.release("Ann", gone), "nobody holds it now");
    assert_eq!(p.claim(h(1), "Ann", gone, 10), Ok(true));
    assert_eq!(p.get(&h(1)).unwrap().claim, Some(gone));
    // and a lapsed owner whose name is still free simply has it again
    let mut q = Players::default();
    q.claim(h(1), "Dee", d, 10).unwrap();
    let back = Day(d.0 + 200);
    assert_eq!(q.claim(h(1), "Dee", back, 10), Ok(true));
    assert!(q.get(&h(1)).unwrap().holds_name(back));
}

#[test]
fn the_bank_fills_a_day_at_a_time_up_to_the_cap_and_starts_again_on_monday() {
    let mut p = Players::default();
    let wed = day("2026-11-18");
    let plus = |n: i64| Day(wed.0 + n);
    // a new player has one day's attempts, also mid-week
    p.claim(h(1), "Ann", wed, 10).unwrap();
    let bank = |p: &Players| p.get(&h(1)).unwrap().bank;
    assert_eq!(bank(&p), 10);
    // 4 then 6 the same day: none left
    for _ in 0..10 {
        assert!(p.spend(&h(1), wed, 10, 30));
    }
    assert_eq!(bank(&p), 0);
    assert!(p.spend(&h(1), wed, 10, 30) && bank(&p) == 0, "never below 0");
    // Thursday: 10 new; nothing spent: Friday 20, Saturday 30, Sunday still 30 (the cap)
    assert!(p.refill(&h(1), plus(1), 10, 30));
    assert_eq!(bank(&p), 10);
    assert!(!p.refill(&h(1), plus(1), 10, 30), "the same day again");
    let ann = p.get(&h(1)).unwrap().clone();
    assert_eq!((ann.bank_on(plus(2), 10, 30), ann.bank_on(plus(3), 10, 30), ann.bank_on(plus(4), 10, 30)), (20, 30, 30));
    assert_eq!(ann.bank_on(wed, 10, 30), 10, "a day before the refill changes nothing");
    // Monday starts again at one day's attempts, whatever was left; a week of no play reaches the cap
    let mon = plus(5);
    assert_eq!(mon.weekday(), 0);
    assert_eq!((ann.bank_on(mon, 10, 30), ann.bank_on(Day(mon.0 + 1), 10, 30), ann.bank_on(Day(mon.0 + 6), 10, 30)), (10, 20, 30));
    assert_eq!(ann.bank_on(Day(mon.0 + 300), 10, 30), 30, "months away: still the cap");
    assert_eq!(ann.bank_on(Day(mon.0 + 6), 10, 350), 70, "at most 7 days' worth in a week");
    // an attempt that counts for an earlier day takes from that day's bank
    assert!(p.refill(&h(1), plus(4), 10, 30));
    assert!(p.spend(&h(1), plus(3), 10, 30));
    assert_eq!((bank(&p), p.get(&h(1)).unwrap().refill), (29, plus(4)));
    assert!(!p.spend(&h(9), wed, 10, 30), "no such player");
}

#[test]
fn players_round_trip_and_a_bad_line_is_an_error() {
    let mut p = Players::default();
    let d = day("2026-11-16");
    p.claim(h(1), "Ann Lee", d, 10).unwrap();
    p.claim(h(2), "x=y  z", d, 7).unwrap();
    p.claim(h(3), "Żółw 𝕎", Day(d.0 + 2), 10).unwrap();
    p.note_lap(&h(1), Day(d.0 + 1));
    p.release("x=y  z", d);
    let text = p.render();
    assert!(text.contains(&format!("{} first=2026-11-16 claim=2026-11-16 last=2026-11-17 bank=10 refill=2026-11-16 Ann Lee\n", h(1))), "{text}");
    assert!(text.contains("claim=- last=- bank=7"), "{text}");
    assert_eq!(Players::parse(&text), Ok(p.clone()));
    assert_eq!(Players::parse(&text.replace('\n', "\r\n")), Ok(p));
    let line = format!("{} first=2026-11-16 claim=- last=- bank=1 refill=2026-11-16 Ann", h(1));
    assert!(Players::parse(&format!("# x\n{line}\n{line}\n")).unwrap_err().starts_with("line 3:"));
    for bad in [
        line.replace("first=", "frist="),
        line.replace("bank=1", "bank=-1"),
        line.replace("refill=2026-11-16", "refill=2026-02-30"),
        line.replace("claim=-", "claim=?"),
        line.replace(" Ann", ""),
        line.replace(" Ann", " Ann\u{7}"),
        line.replace(&h(1).to_string(), "nothex"),
    ] {
        assert!(Players::parse(&bad).unwrap_err().starts_with("line 1:"), "{bad}");
    }
}

#[test]
fn a_week_round_trips_and_is_strict() {
    let week = Week { year: 2026, week: 53 };
    let roll = WeekRoll { week, track: 8, car: 14, weather: Weather::Light, attempts: 10, rolled_ms: day("2026-12-28").start_ms() + 3_723_000 };
    let w = roll.write();
    assert_eq!(w.file, "weeks/2026-W53.txt");
    assert!(w.text.contains("Monday 2026-12-28 00:00 UTC to Monday 2027-01-04 00:00 UTC") && w.text.contains("Rolled 2026-12-28T01:02:03Z"), "{}", w.text);
    assert!(w.text.contains("\nCar 14\nWeather light\n"), "{}", w.text);
    assert_eq!(WeekRoll::parse(week, &w.text), Ok(roll.clone()));
    // #638: a week file from before the weather is dry; `rain` is heavy rain
    assert_eq!(WeekRoll::parse(week, &w.text.replace("Weather light\n", "")), Ok(WeekRoll { weather: Weather::Dry, ..roll.clone() }));
    assert_eq!(WeekRoll::parse(week, &w.text.replace("Weather light", "weather Rain")), Ok(WeekRoll { weather: Weather::Heavy, ..roll }));
    for (bad, why) in [
        ("Track 9\nCar 1\nAttempts 1\nRolled 2026-12-28T00:00:00Z", "line 1: Track"),
        ("Track 1\nCar 15\nAttempts 1\nRolled 2026-12-28T00:00:00Z", "line 2: Car"),
        ("Track 1\nCar 1\nRolled 2026-12-28T00:00:00Z", "no Attempts"),
        ("Track 1\nTrack 2\nCar 1\nAttempts 1\nRolled 2026-12-28T00:00:00Z", "line 2: Track is there twice"),
        ("Track 1\nCar 1\nAttempts 1\nRolled 2026-12-28 00:00:00", "line 4: Rolled"),
        ("Track 1\nCar 1\nAttempts 1\nRolled 2026-12-28T24:00:00Z", "line 4: Rolled"),
        ("Track 1\nCar 1\nAttempts 1\nRolled 2026-12-28T00:00:00Z\nWeather snow", "line 5: Weather"),
        ("Track 1\nCar 1\nWeather random", "line 3: Weather"),
        ("Track 1\nCar 1\nWeather dry\nWeather dry", "line 4: Weather is there twice"),
        ("Track 1\nCar 1\nAttempts 1\nRolled 2026-12-28T00:00:00Z\nWind strong", "line 5: unknown key"),
    ] {
        let e = WeekRoll::parse(week, bad).unwrap_err();
        assert!(e.starts_with(why), "{e}");
    }
}

#[test]
fn reference_files_round_trip_and_are_strict() {
    let mut fp = Fingerprint { tune: DEFAULT_TUNE, ..Fingerprint::default() };
    fp.tracks[2] = 0xdead_beef;
    fp.cars[6] = 0x0000_0042;
    let r = Reference::of(&fp, " Ann ", day("2026-11-20").start_ms() + 3_723_999);
    let text = r.render();
    assert!(text.contains("Pinned 2026-11-20T01:02:03Z Ann\nTrack 3 deadbeef\nCar 7 00000042\n"), "{text}");
    assert_eq!(Reference::parse(&text), Ok(r.clone()));
    assert_eq!(Reference::parse(""), Ok(Reference::default()));
    // only the pinned files are checked, and the tuning
    let mut other = fp;
    other.tracks[0] = 5;
    assert!(r.official(&fp, 3, 7) && r.official(&other, 1, 1) && r.official(&other, 3, 7));
    other.cars[6] = 1;
    assert!(!r.official(&other, 3, 7) && r.official(&other, 3, 1));
    assert!(!r.official(&Fingerprint { tune: 1, ..fp }, 3, 7));
    // #838: how many of the pinned files a game lacks or has different (a file never pinned is not counted)
    assert_eq!((r.differing(&fp), r.differing(&other), Reference::default().differing(&other)), ((0, 0), (0, 1), (0, 0)));
    other.tracks[2] = 9;
    assert_eq!(r.differing(&other), (1, 1));
    other.cars[6] = 0;
    assert_eq!(r.differing(&other), (1, 1), "a pinned car the game lacks differs");
    assert!(Reference::default().official(&Fingerprint { tune: DEFAULT_TUNE, ..Fingerprint::default() }, 1, 1), "nothing pinned: the tuning decides");
    for (bad, why) in [
        ("Track 9 00000001", "line 1: \"9\""),
        ("Car 0 00000001", "line 1: \"0\""),
        ("Car 1 00000000", "line 1: \"00000000\""),
        ("Car 1 123", "line 1: \"123\""),
        ("Track 1 00000001\nTrack 1 00000002", "line 2: track 1 is there twice"),
        ("Pinned 2026-11-20T00:00:00Z", "line 1: not Pinned"),
        ("Pinned 2026-11-20 Ann", "line 1: Pinned: \"2026-11-20\""),
        ("Pinned yesterday Ann", "line 1: Pinned"),
        ("Tune 1", "line 1: unknown key"),
    ] {
        let e = Reference::parse(bad).unwrap_err();
        assert!(e.starts_with(why), "{bad}: {e}");
    }
}

#[test]
fn open_makes_the_folder_and_reads_back_what_was_written() {
    let d = Dir::new("open");
    let first = open(&d.0).unwrap();
    assert!(first.players.is_empty() && first.weeks.is_empty());
    assert_ne!(first.salt, [0; SALT_BYTES]);
    // the salt stays
    assert_eq!(open(&d.0).unwrap().salt, first.salt);
    let mut players = Players::default();
    players.claim(h(1), "Ann", day("2026-11-16"), 10).unwrap();
    write(&d.0, &Write { file: PLAYERS_FILE.into(), text: players.render() }).unwrap();
    // six weeks on disk: the newest four are read, oldest first
    let rolls: Vec<WeekRoll> = (0..6).map(|i| WeekRoll { week: Week::from_index(2900 + i), track: 1 + i as u8, car: 2, weather: Weather::Dry, attempts: 10, rolled_ms: Week::from_index(2900 + i).monday().start_ms() }).collect();
    // the newest week has results
    let mut books: Vec<Book> = rolls.iter().map(|r| Book::new(r.week)).collect();
    books[5].spend(rolls[5].week.monday(), h(1));
    books[5].lap(rolls[5].week.monday(), h(1), 81_000, true, rolls[5].week.monday().start_ms() + 60_000);
    for (r, b) in rolls.iter().zip(&books) {
        write(&d.0, &r.write_with(b)).unwrap();
    }
    // something else in the folder is left out
    fs::write(d.0.join(WEEKS_DIR).join("notes.txt"), "x").unwrap();
    // reputation and the pinned files
    let mut reputation = Reputation::default();
    reputation.done = Some(day("2026-11-19"));
    write(&d.0, &Write { file: REPUTATION_FILE.into(), text: reputation.render() }).unwrap();
    let reference = Reference::of(&Fingerprint { tune: DEFAULT_TUNE, tracks: [9; 8], cars: [0; 14] }, "Ann", 0);
    write(&d.0, &reference.write()).unwrap();
    let again = open(&d.0).unwrap();
    assert_eq!((again.salt, &again.players, &again.weeks[..], &again.books[..]), (first.salt, &players, &rolls[2..], &books[2..]));
    assert_eq!((&again.reputation, &again.reference), (&reputation, &reference));
    assert_ne!(again.seed(), 0);
    // no file is left beside the ones written
    let left = |p: &Path| fs::read_dir(p).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(left(&d.0) + left(&d.0.join(WEEKS_DIR)), 0);
    // a broken file stops the start, with its name
    let newest = under(&d.0, &WeekRoll::file(rolls[5].week));
    fs::write(&newest, rolls[5].render() + "Lap x\n").unwrap();
    let e = open(&d.0).unwrap_err();
    assert!(e.contains(&format!("{}.txt: line 8: not Lap DAY", rolls[5].week)), "{e}");
    fs::write(&newest, rolls[5].render()).unwrap();
    fs::write(d.0.join(PLAYERS_FILE), "nonsense\n").unwrap();
    let e = open(&d.0).unwrap_err();
    assert!(e.contains("players.txt: line 1:"), "{e}");
    fs::write(d.0.join(PLAYERS_FILE), "").unwrap();
    fs::write(d.0.join(REPUTATION_FILE), "Done x\n").unwrap();
    assert!(open(&d.0).unwrap_err().contains("reputation.txt: line 1: Done"));
    fs::write(d.0.join(REPUTATION_FILE), "").unwrap();
    fs::write(d.0.join(REFERENCE_FILE), "Car 99 00000001\n").unwrap();
    assert!(open(&d.0).unwrap_err().contains("reference.txt: line 1:"));
    fs::write(d.0.join(REFERENCE_FILE), "").unwrap();
    fs::write(d.0.join(SALT_FILE), "abc\n").unwrap();
    assert!(open(&d.0).unwrap_err().contains("salt: not 32 hex digits"));
    // a folder that cannot be made
    fs::write(d.0.join("file"), "").unwrap();
    assert!(open(&d.0.join("file").join("daily")).is_err());
}

/// #578 phase 4: the laps of the weeks in memory come back whole, an older record by its head; a broken file and a
/// stranger are left out and named, a temporary file is passed over.
#[test]
fn open_reads_the_tapes_back_and_skips_a_broken_one() {
    let d = Dir::new("tapes");
    let roll = |i: i64| WeekRoll { week: Week::from_index(2900 + i), track: 3, car: 2, weather: Weather::Dry, attempts: 10, rolled_ms: 0 };
    for i in 0..5 {
        write(&d.0, &roll(i).write()).unwrap();
    }
    let lap = |i: i64, p: u8, ms: u32| LapTape { week: roll(i).week, hash: h(p), ms, official: p != 2, name: format!("P{p}"), colour: [p; 3], track: 3, car: 2, weather: Weather::Dry, states: vec![[p; crate::proto::STATE_BYTES]; 4].into() };
    let tapes = [lap(0, 1, 70_000), lap(4, 1, 80_000), lap(4, 2, 81_000)];
    for t in &tapes {
        write_tape(&d.0, &TapeWrite { file: LapTape::file(t.week, &t.hash), bytes: Some(t.encode().into()) }).unwrap();
    }
    let dir = d.0.join(TAPES_DIR);
    fs::write(dir.join(format!("{}-{}.MHNT", roll(3).week, h(7))), "not a tape").unwrap();
    fs::write(dir.join("x.MHNT.tmp"), "half").unwrap();
    fs::write(dir.join("notes.txt"), "x").unwrap();
    let got = open(&d.0).unwrap();
    let size = |t: &LapTape| t.encode().len();
    let want = vec![
        (tapes[0].week, h(1), Kept { ms: 70_000, official: true, bytes: size(&tapes[0]), tape: None }),
        (tapes[1].week, h(1), Kept { ms: 80_000, official: true, bytes: size(&tapes[1]), tape: Some(Arc::new(tapes[1].clone())) }),
        (tapes[2].week, h(2), Kept { ms: 81_000, official: false, bytes: size(&tapes[2]), tape: Some(Arc::new(tapes[2].clone())) }),
    ];
    assert_eq!(got.tapes, want);
    assert_eq!(got.skipped, vec![format!("tapes/{}-{}.MHNT", roll(3).week, h(7)), "tapes/notes.txt".to_owned()]);
    // removing one, twice
    let gone = TapeWrite { file: LapTape::file(tapes[0].week, &h(1)), bytes: None };
    write_tape(&d.0, &gone).unwrap();
    write_tape(&d.0, &gone).unwrap();
    assert_eq!(open(&d.0).unwrap().tapes.len(), 2);
}
