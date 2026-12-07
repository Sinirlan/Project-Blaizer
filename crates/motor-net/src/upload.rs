//! The race report (#835, our design): when an official race ends, the server writes one JSON document, schema 1.0 of
//! motorhead.cc's `uploadracelog` (everything but the `apiKey`), into `UploadDir`. A sidecar program
//! (`motorhead-upload`, phase 3) adds the key and sends it; the server itself holds no key and does no HTTPS.
//!
//! - **What is in it:** `schemaVersion`, `serverName`, `raceId` (a UUID v4), `startedAt` (UTC at GO,
//!   `YYYY.MM.DD HH:MM:SS`; a weekly lap: when it began), `mode` (`race`; a weekly lap is `weekly`, phase 4), `track` and each result's `car` (the lower-case
//!   names of `records::TRACK_NAMES` / `CAR_NAMES`), `laps`, `conditions` (`dry` / `wet`), `results[]` and `raceRecording`
//!   (the race's `.MHNT` in base64, or `null` when nothing was recorded).
//! - **Which rows:** only official ones (the same rule as the records, #816: the pinned reference and the default tuning);
//!   `position` is the true place in the race, so a left-out row leaves a gap.
//! - **The file:** `UploadDir/<raceId>.json`, written under `<raceId>.tmp` and renamed, so a reader never sees half a
//!   document. `Job::run` does it on the server's `upload` writer thread, never on the relay's.
//! - **From the game:** the team, gearbox, controller and paint of a player come in its `Profile` (protocol 13, phase 2); a
//!   player that sent none (a bot, a test client) is not reported: the site takes no other gearbox or controller than
//!   the game's.
//! - **Weekly laps** (phase 4, `Mode::Weekly`): one report per official lap of the weekly challenge, one row and one lap
//!   (`raceTimeMs` = `bestLapMs` = the lap, `bestLapStartsAtMs` 0), the lap's ghost tape (`daily::ghost::LapTape`, thinned
//!   to `tape::TAPE_GAP_MS` like the archive's) as the recording; `Daily::drain_uploads` gives them once their tapes are
//!   final, `Server::take_weekly_reports` makes them.
//!
//! std only, but for `getrandom` (the UUID).

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;

use crate::records::{CAR_NAMES, TRACK_NAMES};
use crate::web::q;

/// The document's `schemaVersion`.
pub const SCHEMA: &str = "1.0";
/// A file of the outbox.
pub const EXT: &str = "json";

/// What kind of run the report is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// a race room's race
    Race,
    /// a weekly challenge lap (phase 4): one row, one lap
    Weekly,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Race => "race",
            Mode::Weekly => "weekly",
        }
    }
}

/// How a player's race went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Finished,
    /// still driving when the race ended
    Dnf,
    /// left or dropped out
    Left,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Finished => "finished",
            // the site knows only finished and dnf [O]; a player who left did not finish
            Status::Dnf | Status::Left => "dnf",
        }
    }
}

/// One player's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// the place in the race (from 1)
    pub position: u32,
    pub name: String,
    pub team: String,
    /// the game's car number, 1..
    pub car: u8,
    /// `manual` or `automatic`
    pub gearbox: String,
    /// `keyboard`, `gamepad` or `wheel`
    pub controller: String,
    pub status: Status,
    /// 0 for a player who did not finish
    pub race_ms: u32,
    /// 0 for a player without a lap
    pub best_lap_ms: u32,
    /// the race time at which the best lap began (0 without one)
    pub best_lap_start_ms: u32,
    pub colour: [u8; 3],
    /// primary, secondary, accent
    pub car_colours: [[u8; 3]; 3],
}

/// A race, ready to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub server: String,
    /// a UUID v4 (`uuid_v4`)
    pub id: String,
    /// UTC at GO, seconds since 1970
    pub started: u64,
    pub mode: Mode,
    pub track: u8,
    pub laps: u8,
    pub wet: bool,
    pub rows: Vec<Row>,
    /// the encoded `tape::Tape`
    pub recording: Option<Arc<[u8]>>,
}

/// The name of a track or car as the site has it: the game's name in lower case, spaces and hyphens kept
/// (`OkkunSpeedway` -> `okkunspeedway`, `R-Build 2` -> `r-build 2`) [O: the sandbox takes `kobra x3` and `r-build 2`, and
/// refuses `kobra-x3`, `r-build-2`, `rbuild2`].
pub fn site_name(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// The site's name of track `n` (from 1); `track N` for a number the table does not have.
pub fn track_slug(n: u8) -> String {
    usize::from(n).checked_sub(1).and_then(|i| TRACK_NAMES.get(i)).map_or_else(|| format!("track {n}"), |t| site_name(t))
}

/// The site's name of car `n` (from 1); `car N` for a number the table does not have.
pub fn car_slug(n: u8) -> String {
    usize::from(n).checked_sub(1).and_then(|i| CAR_NAMES.get(i)).map_or_else(|| format!("car {n}"), |c| site_name(c))
}

/// A random UUID, version 4 (RFC 9562), from the system's random numbers.
pub fn uuid_v4() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("no random numbers from the system: {e}"))?;
    Ok(uuid_of(b))
}

fn uuid_of(mut b: [u8; 16]) -> String {
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let mut s = String::with_capacity(36);
    for (i, byte) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        let _ = write!(s, "{byte:02x}");
    }
    s
}

/// `YYYY.MM.DD HH:MM:SS` (UTC) of `secs` since 1970.
pub fn started_at(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = crate::archive::utc(secs);
    format!("{y:04}.{mo:02}.{d:02} {h:02}:{mi:02}:{s:02}")
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (RFC 4648, with padding) of `bytes`, appended to `out`.
pub fn base64(bytes: &[u8], out: &mut String) {
    out.reserve(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
}

/// `#RRGGBB`.
fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

impl Report {
    /// The document, without the `apiKey`.
    pub fn render(&self) -> String {
        let mut o = String::with_capacity(1024 + self.recording.as_ref().map_or(0, |r| r.len().div_ceil(3) * 4));
        let _ = write!(
            o,
            "{{\"schemaVersion\":{},\"serverName\":{},\"raceId\":{},\"startedAt\":{},\"mode\":{},\"track\":{},\"laps\":{},\"conditions\":{},\"results\":[",
            q(SCHEMA),
            q(&self.server),
            q(&self.id),
            q(&started_at(self.started)),
            q(self.mode.word()),
            q(&track_slug(self.track)),
            self.laps,
            q(if self.wet { "wet" } else { "dry" }),
        );
        for (i, r) in self.rows.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            let _ = write!(
                o,
                "{{\"position\":{},\"playerName\":{},\"team\":{},\"car\":{},\"gearbox\":{},\"controller\":{},\"status\":{},\"raceTimeMs\":{},\"bestLapMs\":{},\"bestLapStartsAtMs\":{},\"color\":{},\"carColors\":{{\"primary\":{},\"secondary\":{},\"accent\":{}}}}}",
                r.position,
                q(&r.name),
                q(&r.team),
                q(&car_slug(r.car)),
                q(&r.gearbox),
                q(&r.controller),
                q(r.status.word()),
                r.race_ms,
                r.best_lap_ms,
                r.best_lap_start_ms,
                q(&hex(r.colour)),
                q(&hex(r.car_colours[0])),
                q(&hex(r.car_colours[1])),
                q(&hex(r.car_colours[2])),
            );
        }
        o.push_str("],\"raceRecording\":");
        match &self.recording {
            Some(tape) => {
                o.push('"');
                base64(tape, &mut o);
                o.push('"');
            }
            None => o.push_str("null"),
        }
        o.push('}');
        o
    }

    /// The file's name in the outbox.
    pub fn file_name(&self) -> String {
        format!("{}.{EXT}", self.id)
    }
}

/// A report on its way to the disk: the writer renders it (the base64 of a long recording is not the relay's work).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job(pub Report);

impl Job {
    /// Write it into `dir` (made if it is not there): `<id>.tmp`, then renamed to `<id>.json`.
    pub fn run(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{}.tmp", self.0.id));
        let mut f = fs::File::create(&tmp)?;
        f.write_all(self.0.render().as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dir.join(self.0.file_name())).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// The race, for the log.
    pub fn what(&self) -> String {
        format!("{} ({} on {}, {} row{})", self.0.id, self.0.mode.word(), track_slug(self.0.track), self.0.rows.len(), if self.0.rows.len() == 1 { "" } else { "s" })
    }
}

#[cfg(test)]
mod tests {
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
}
