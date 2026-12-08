use super::*;

#[test]
fn slugs_of_every_track_and_car() {
    let tracks: Vec<String> = (1..=TRACK_NAMES.len() as u8).map(track_slug).collect();
    assert_eq!(tracks, ["redrock", "nolbyhills", "neocity", "atlantika", "okkunspeedway", "olympos", "ruhrstadt", "goldbridge"]);
    let cars: Vec<String> = (1..=CAR_NAMES.len() as u8).map(car_slug).collect();
    assert_eq!(cars, ["kobra x3", "adder mk2", "python v12", "serpent", "asc ii", "avalanche", "asc", "resonic", "r-build 2", "titan", "dominator", "python menace", "venom", "superbee"]);
    assert_eq!((track_slug(0), car_slug(99)), ("track 0".into(), "car 99".into()));
    assert_eq!((Status::Left.word(), Status::Dnf.word()), ("dnf", "dnf"));
}

#[test]
fn base64_matches_the_rfc_vectors() {
    let enc = |s: &[u8]| {
        let mut o = String::new();
        base64(s, &mut o);
        o
    };
    for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
        assert_eq!(enc(plain.as_bytes()), coded, "{plain:?}");
    }
    // every byte value, against a straightforward decode
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(enc(&all), "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+P0BBQkNERUZHSElKS0xNTk9QUVJTVFVWV1hZWltcXV5fYGFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6e3x9fn+AgYKDhIWGh4iJiouMjY6PkJGSk5SVlpeYmZqbnJ2en6ChoqOkpaanqKmqq6ytrq+wsbKztLW2t7i5uru8vb6/wMHCw8TFxsfIycrLzM3Oz9DR0tPU1dbX2Nna29zd3t/g4eLj5OXm5+jp6uvs7e7v8PHy8/T19vf4+fr7/P3+/w==");
}

#[test]
fn a_uuid_is_version_4_and_not_repeated() {
    let id = uuid_of([0xff; 16]);
    assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
    assert_eq!(uuid_of([0; 16]), "00000000-0000-4000-8000-000000000000");
    let (a, b) = (uuid_v4().unwrap(), uuid_v4().unwrap());
    assert_ne!(a, b);
    assert!(a.len() == 36 && a.as_bytes()[14] == b'4' && matches!(a.as_bytes()[19], b'8' | b'9' | b'a' | b'b'), "{a}");
}

#[test]
fn the_stamp_is_the_sites_format() {
    assert_eq!(started_at(0), "1970.01.01 00:00:00");
    // 2026-11-18 12:34:56 UTC
    assert_eq!(started_at(1_795_005_296), "2026.11.18 12:34:56");
}

fn row(position: u32, name: &str) -> Row {
    Row { position, name: name.into(), team: String::new(), car: 9, gearbox: "manual".into(), controller: "gamepad".into(), status: Status::Finished, race_ms: 181_234, best_lap_ms: 59_876, best_lap_start_ms: 60_001, colour: [255, 128, 0], car_colours: [[255, 128, 0]; 3] }
}

#[test]
fn the_document_has_the_schemas_fields_and_escapes_names() {
    let r = Report { server: "Test \"Srv\"".into(), id: "id".into(), started: 0, mode: Mode::Race, track: 5, laps: 10, wet: true, rows: vec![row(1, "A<b>\\"), row(3, "Ünï\n")], recording: Some(Arc::from(&b"fooba"[..])) };
    let text = r.render();
    assert_eq!(
        text,
        "{\"schemaVersion\":\"1.0\",\"serverName\":\"Test \\\"Srv\\\"\",\"raceId\":\"id\",\"startedAt\":\"1970.01.01 00:00:00\",\"mode\":\"race\",\"track\":\"okkunspeedway\",\"laps\":10,\"conditions\":\"wet\",\"results\":[\
         {\"position\":1,\"playerName\":\"A\\u003cb\\u003e\\\\\",\"team\":\"\",\"car\":\"r-build 2\",\"gearbox\":\"manual\",\"controller\":\"gamepad\",\"status\":\"finished\",\"raceTimeMs\":181234,\"bestLapMs\":59876,\"bestLapStartsAtMs\":60001,\"color\":\"#FF8000\",\"carColors\":{\"primary\":\"#FF8000\",\"secondary\":\"#FF8000\",\"accent\":\"#FF8000\"}},\
         {\"position\":3,\"playerName\":\"Ünï\\n\",\"team\":\"\",\"car\":\"r-build 2\",\"gearbox\":\"manual\",\"controller\":\"gamepad\",\"status\":\"finished\",\"raceTimeMs\":181234,\"bestLapMs\":59876,\"bestLapStartsAtMs\":60001,\"color\":\"#FF8000\",\"carColors\":{\"primary\":\"#FF8000\",\"secondary\":\"#FF8000\",\"accent\":\"#FF8000\"}}\
         ],\"raceRecording\":\"Zm9vYmE=\"}"
    );
    let none = Report { recording: None, rows: vec![], ..r };
    assert!(none.render().ends_with("\"results\":[],\"raceRecording\":null}"));
}

#[test]
fn a_job_leaves_one_json_file_and_no_tmp() {
    let dir = std::env::temp_dir().join(format!("motor-net-upload-{}", std::process::id())).join("out");
    let r = Report { server: "S".into(), id: uuid_v4().unwrap(), started: 1_795_005_296, mode: Mode::Race, track: 2, laps: 3, wet: false, rows: vec![row(1, "P")], recording: None };
    Job(r.clone()).run(&dir).unwrap();
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [r.file_name()]);
    assert_eq!(fs::read_to_string(dir.join(r.file_name())).unwrap(), r.render());
    let _ = fs::remove_dir_all(dir.parent().unwrap());
}
