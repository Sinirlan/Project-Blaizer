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
mod tests;
