//! RIVALS (#577 phase 5; design, not RE): what the Rivals drivers learned in practice.
//!
//! The speed a corner allows is not in its radius alone: a crest in it, a bumpy stretch, a wall at its exit, a ledge
//! the car flies off before the next bend all change it, and ai.dat knows none of them. The original's law
//! `sqrt(|R| x 9.82 x AI[8])` is right on average and wrong corner by corner: raising it everywhere only adds spins
//! [O: Atlantika, +5 %: 20 spins a race for 3]. So each track is practised once, offline (`motorrace --practice`): a car
//! drives alone on the racing line of the Hard level and a cap on the speed at every node is raised lap by lap; where
//! the car leaves its lane, slides, lands badly or hits something, the caps of the stretch it had just driven come down
//! and rise more slowly from then on. Every car model practises, the lowest cap at each node wins, a safety margin
//! comes off, and laps with the caps held still prove the table. That shared table holds a quick car to wherever a slow
//! one had trouble, so (#583) every car also gets a table of its own from its own learning laps, with a wider margin
//! (`OWN_SAFETY`), proven alone; a car drives its own and the shared one is the fallback (a car whose own table did
//! not come clean, a car the practice did not have).
//!
//! The tables are text files, embedded (`assets/ai/practice/trackN.txt`). A table belongs to one racing line: it names
//! the line's node count and a checksum of its node positions and is ignored when they do not match (a track changed
//! by a mod, a tuned `LINE_MARGIN`); the drivers then fall back on the law and the crest rule (`GameAi::limit`). A
//! lower level drives the same table at the share its AI row gives it (`GameAi::set_headroom`), a driver at its own
//! pace. Classic never reads any of this.

use crate::ai::Temper;
use crate::car::Input;
use crate::race::fmt_ms;
use crate::racecraft::Character;
use crate::session::{AiStyle, Difficulty, Race, PHYSICS_HZ};
use motor_data::aidat::RacingLine;
use std::collections::VecDeque;
use std::path::Path;

motor_tune::tunable! {
    /// Rivals: 1 = the drivers use the practice table of a track that has one, 0 = the corner speed law and the crest
    /// rule everywhere (what a track without a table gets) [design choice].
    /// range: 0..1
    /// applies: restart
    /// area: AI/Rivals
    pub PRACTICE: f32 = 1.0;
}

/// A speed above this (m/s, 540 km/h) is no cap.
const NO_CAP: f32 = 150.0;
/// The share of the practised speed that goes into a table.
pub const SAFETY: f32 = 0.97;
/// #583: the same for a car's own table: what it learned alone, raced in a field (the shared table's lowest of every
/// car is a margin of its own for most cars).
pub const OWN_SAFETY: f32 = 0.95;
/// Practice starts every bend at this factor on `sqrt(|R| x 9.82 x AI[8])` (the original's boosted drivers have 1.25).
const START: f32 = 1.10;
/// A cap rises by this share a lap at first, by half as much after each incident it is blamed for, never by less than `GAIN_MIN`.
const GAIN: f32 = 0.04;
const GAIN_MIN: f32 = 0.004;
/// A cap rises only while the car comes within this (m/s) of it: a cap the car never reaches is not being tested.
const BINDING: f32 = 2.5;
/// An incident: two wheels or more on grass, gravel or rock (the surfaces with a tyre effect of 2 or 3; the line's own
/// widths are no measure: on the oval they end at a painted line, and a car a little past it is on tarmac), ...
const SOFT_WHEELS: usize = 2;
/// (the hull touching a wall, `Car::on_wall`, is no incident by itself: it also reads a kerb's face and the lip of
/// a ledge, 25 times in 70 laps at one landing on Atlantika; a wall that costs speed or turns the car shows as a hit
/// or a slide)
/// ... or the car is this far (m) from its lane, wherever the edge is, ...
const TOLERANCE: f32 = 2.5;
/// ... or points this far off the line's direction (the cosine: 0.95 = 18 degrees), ...
const ALIGN_MIN: f32 = 0.95;
/// ... or has lost this much speed (m/s) in `CRASH_S` seconds: twice what the brakes take, so it hit something. (One
/// frame's loss says nothing: a bump or a landing takes 1 m/s in a frame at the same node every lap, at any speed.)
const CRASH: f32 = 12.0;
const CRASH_S: f32 = 0.25;
/// No cap goes below this share of where it started (a bend: the law at `START`; a straight: the speed first driven
/// there): an incident that slowing down does not cure (a ledge the car flies off at any speed) must not slow the
/// car down for ever.
const FLOOR: f32 = 0.75;
/// The same for the held laps of a finished table, as a share of the table: what 8 % does not cure, less will not.
const HELD_FLOOR: f32 = 0.92;
/// The stretch blamed for an incident: what the car drove in the second before it; with a flight in the last
/// `FLIGHT_BACK` seconds, from `FLIGHT_LEAD` seconds before the take-off (a car in the air cannot be slowed).
const BLAME_S: f32 = 1.0;
const FLIGHT_BACK: f32 = 2.5;
const FLIGHT_LEAD: f32 = 0.8;
/// A place is `SITE` nodes of the line. One with an incident on this many laps in a row is not cured by slowing down;
/// it reaches `INCURABLE_REACH` nodes either side of where the last incident showed.
const SITE: usize = 25;
const INCURABLE_LAPS: u32 = 7;
const INCURABLE_REACH: usize = 30;
/// A route's soft ground counts for this many nodes either side of its soft nodes.
const SOFT_REACH: usize = 12;
/// After an incident the car has to drive this long (s) in its lane before the next one counts.
const CALM_S: f32 = 1.5;
/// #591: the kinds of incident, as bits: a place no speed cures is marked for the kind found there only (grass at
/// any speed says nothing about a slide behind it), and an incident let pass there disarms only its own kind.
/// "Off the road" and "wide" are one kind (`ROAD`): the car's place across the road.
const HIT: u8 = 1;
const SLIDE: u8 = 2;
const ROAD: u8 = 4;

/// #591: what the car is in now, of the kinds `open`: the first of a hit, a slide, two wheels off the road, wide.
fn incident(crash: bool, slide: bool, off_road: bool, wide: bool, open: u8) -> Option<(&'static str, u8)> {
    [(crash, "hit", HIT), (slide, "slide", SLIDE), (off_road, "off the road", ROAD), (wide, "wide", ROAD)].into_iter().find(|&(on, _, kind)| on && open & kind != 0).map(|(_, what, kind)| (what, kind))
}

/// The names of the kinds in `kinds`.
fn kind_names(kinds: u8) -> String {
    [(HIT, "hit"), (SLIDE, "slide"), (ROAD, "wide or off the road")].iter().filter(|k| kinds & k.0 != 0).map(|k| k.1).collect::<Vec<_>>().join(", ")
}
/// A car slower than 5 km/h for this long (s) is put back on the track (the bench's rescue).
const STUCK_S: f32 = 4.0;
/// So is one that has come no further along the line for this long (s).
const ASTRAY_S: f32 = 12.0;
/// #582: the car is in the air with fewer wheels down than this (the driver's own measure, `GameAi::steer_rivals`),
/// and a flight is this long (s) at least: less is a bump.
const AIR_WHEELS: usize = 3;
const FLIGHT_MIN_S: f32 = 0.2;
/// RIVALS (#581): a route's practice, on the route's own line: for this long (s) after the wheels are back from a
/// flight, a car `TOLERANCE` off its lane is wide only if its side is also `LAND_ROOM` (m) or less from the corridor's
/// edge (the line's room either side): Atlantika's grass cut lands 2.5 m off the lane on hard road with metres to
/// spare, and that "incident" held the whole cut to 190 km/h. (The corridor alone was stricter than the lane where a
/// route is narrow: the line comes down 2.1 m from the edge at the cut's landing, RuhrStadt's side road runs between
/// walls, and their speeds came down by up to 15 km/h.)
const LAND_S: f32 = 1.0;
const LAND_ROOM: f32 = 0.5;
/// #592: the slip angle is noted only above this speed (m/s): a car pulling away or put back on the road slides
/// without telling anything about a bend
const SLIP_MIN_V: f32 = 15.0;

/// The checksum of a line's node positions (FNV-1a over the bits of every x and z).
pub fn checksum(line: &RacingLine) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for q in &line.nodes {
        for b in q.x.to_bits().to_le_bytes().into_iter().chain(q.z.to_bits().to_le_bytes()) {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
    }
    h
}

/// The embedded table of a shipped track.
pub fn shipped(track: u32) -> Option<&'static str> {
    Some(match track {
        1 => include_str!("../../../assets/ai/practice/track1.txt"),
        2 => include_str!("../../../assets/ai/practice/track2.txt"),
        3 => include_str!("../../../assets/ai/practice/track3.txt"),
        4 => include_str!("../../../assets/ai/practice/track4.txt"),
        5 => include_str!("../../../assets/ai/practice/track5.txt"),
        6 => include_str!("../../../assets/ai/practice/track6.txt"),
        7 => include_str!("../../../assets/ai/practice/track7.txt"),
        8 => include_str!("../../../assets/ai/practice/track8.txt"),
        _ => return None,
    })
}

/// #618: the lap (s) each car model drives alone on a table's racing line, from the notes the practice writes
/// (`carNN: lap M:SS.cc with its own table`; a car left on the shared table has the `with the table` lap instead).
/// Sorted by car id; a car without a lap note is not in the list.
pub fn laps(text: &str) -> Vec<(u32, f32)> {
    let mut own: Vec<(u32, f32)> = Vec::new();
    let mut shared: Vec<(u32, f32)> = Vec::new();
    for line in text.lines().filter_map(|l| l.strip_prefix("# car")) {
        let Some((id, rest)) = line.split_once(": lap ") else { continue };
        let Ok(id) = id.parse::<u32>() else { continue };
        let Some((time, how)) = rest.split_once(' ') else { continue };
        let Some((m, sec)) = time.split_once(':') else { continue };
        let (Ok(m), Ok(sec)) = (m.parse::<f32>(), sec.parse::<f32>()) else { continue };
        let lap = m * 60.0 + sec;
        match how.trim() {
            "with its own table" => own.push((id, lap)),
            "with the table" => shared.push((id, lap)),
            _ => {}
        }
    }
    for s in shared {
        if !own.iter().any(|o| o.0 == s.0) {
            own.push(s);
        }
    }
    own.sort_by_key(|o| o.0);
    own
}

/// The embedded route tables of a shipped track (`None`: the track has no routes).
pub fn shipped_routes(track: u32) -> Option<&'static str> {
    Some(match track {
        1 => include_str!("../../../assets/ai/practice/track1-routes.txt"),
        4 => include_str!("../../../assets/ai/practice/track4-routes.txt"),
        5 => include_str!("../../../assets/ai/practice/track5-routes.txt"),
        7 => include_str!("../../../assets/ai/practice/track7-routes.txt"),
        _ => return None,
    })
}

/// RIVALS (#577 phase 6): what practice found on one alternative route (`routes`): the speeds where its line's differ
/// from the main table's, and the seconds a lap by the route gains on one by the main line (`<= 0`: not driven).
#[derive(Debug, Clone, PartialEq)]
pub struct RouteTable {
    pub name: String,
    /// the checksum of the route's racing line (`checksum`): the table is for that line only
    pub line: u32,
    pub gain: f32,
    /// (node, m/s)
    pub caps: Vec<(usize, f32)>,
    /// #588: every car's own (`OwnRoute`), learned on its own main table; a car with none drives the shared one
    pub cars: Vec<OwnRoute>,
}

/// #588: one car model's own table of a route: its speeds where they differ from that car's own main table, and the
/// seconds the route gains it on its own main line.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnRoute {
    pub car: u32,
    pub gain: f32,
    /// (node, m/s)
    pub caps: Vec<(usize, f32)>,
}

/// Route tables as text: per route `route NAME line CHECKSUM gain SECONDS`, then `from NODE: speeds...` rows (km/h) as
/// in a track's table; then (#588) per car `car NN gain SECONDS` and its own rows.
pub fn format_routes(tables: &[RouteTable], notes: &[String]) -> String {
    let mut out = String::from("# Rivals route practice (#577 phase 6), written by `motorrace --practice-routes`: per alternative route the speeds\n# (km/h) its racing line allows where they differ from the track's table, and the seconds it gains on the main line\n# (0 or less: the drivers do not take it); first the shared ones (the fallback), then each car's own (#588: `car NN`,\n# against its own main table). Do not edit by hand: practise again (crates/motor-sim/src/practice.rs).\n");
    for note in notes {
        out.push_str(&format!("# {note}\n"));
    }
    for t in tables {
        out.push_str(&format!("route {} line {:08x} gain {:.3}\n", t.name, t.line, t.gain));
        out.push_str(&route_rows(&t.caps));
        for c in &t.cars {
            out.push_str(&format!("car {:02} gain {:.3}\n", c.car, c.gain));
            out.push_str(&route_rows(&c.caps));
        }
    }
    out
}

/// The `from NODE: speeds...` rows of a route's (node, m/s) list (runs of 16 at most).
fn route_rows(caps: &[(usize, f32)]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < caps.len() {
        let mut j = i + 1;
        while j < caps.len() && caps[j].0 == caps[j - 1].0 + 1 && j - i < 16 {
            j += 1;
        }
        let run: Vec<String> = caps[i..j].iter().map(|c| format!("{:.1}", c.1.min(NO_CAP * 2.0) * 3.6)).collect();
        out.push_str(&format!("from {}: {}\n", caps[i].0, run.join(" ")));
        i = j;
    }
    out
}

/// The route tables in `text` (rows that do not parse end the reading: what was read so far stands).
pub fn parse_routes(text: &str) -> Vec<RouteTable> {
    let mut out: Vec<RouteTable> = Vec::new();
    for row in text.lines() {
        let row = row.split('#').next().unwrap_or("").trim();
        if let Some(v) = row.strip_prefix("route ") {
            let f: Vec<&str> = v.split_whitespace().collect();
            let [name, "line", line, "gain", gain] = f[..] else { break };
            let (Ok(line), Ok(gain)) = (u32::from_str_radix(line, 16), gain.parse::<f32>()) else { break };
            out.push(RouteTable { name: name.to_string(), line, gain, caps: Vec::new(), cars: Vec::new() });
        } else if let Some(v) = row.strip_prefix("car ") {
            // #588: a car's own section of the last route
            let f: Vec<&str> = v.split_whitespace().collect();
            let (&[car, "gain", gain], Some(t)) = (&f[..], out.last_mut()) else { break };
            let (Ok(car), Ok(gain)) = (car.parse::<u32>(), gain.parse::<f32>()) else { break };
            t.cars.push(OwnRoute { car, gain, caps: Vec::new() });
        } else if let Some(v) = row.strip_prefix("from ") {
            let (Some((at, speeds)), Some(t)) = (v.split_once(':'), out.last_mut()) else { break };
            let Ok(at) = at.trim().parse::<usize>() else { break };
            // (the rows of the section open last: the route's shared ones, or a car's own)
            let caps = match t.cars.last_mut() {
                Some(c) => &mut c.caps,
                None => &mut t.caps,
            };
            for (k, sp) in speeds.split_whitespace().enumerate() {
                let Ok(kmh) = sp.parse::<f32>() else { return out };
                // (a speed over `NO_CAP` is "no cap here", where the main table has one)
                let v = kmh / 3.6;
                caps.push((at + k, if v > NO_CAP { f32::MAX } else { v.max(1.0) }));
            }
        }
    }
    out
}

/// A table as text: `nodes N`, `line CHECKSUM` (hex), then `from NODE: speeds...` (km/h, one per node from NODE on) for
/// every run of capped nodes: the shared table (every car's lowest); then (#583) per car of `cars` a section `car NN`
/// with its own table in the same rows. #592: `slips` adds to each section (the shared one, then the cars' in the
/// order of `cars`) its `slip from NODE: degrees...` rows, the largest slip angle a car had there on the held laps
/// (nodes under `SLIP_ROW` have none). `#` starts a comment.
pub fn format(line: &RacingLine, caps: &[f32], notes: &[String], cars: &[(u32, Vec<f32>)], slips: Option<(&[f32], &[Vec<f32>])>) -> String {
    let mut out = String::from("# Rivals practice table (#577 phase 5), written by `motorrace --practice`: the speed (km/h) the racing line\n# allows at each node on the Hard level, first the lowest any car found (the fallback), then each car's own\n# (#583: `car NN`). Do not edit by hand: practise again (crates/motor-sim/src/practice.rs).\n");
    for note in notes {
        out.push_str(&format!("# {note}\n"));
    }
    out.push_str(&format!("nodes {}\nline {:08x}\n", line.nodes.len(), checksum(line)));
    out.push_str(&rows(caps));
    if let Some((shared, _)) = slips {
        out.push_str(&slip_rows(shared));
    }
    for (k, (car, own)) in cars.iter().enumerate() {
        out.push_str(&format!("car {car:02}\n"));
        out.push_str(&rows(own));
        if let Some(slip) = slips.and_then(|s| s.1.get(k)) {
            out.push_str(&slip_rows(slip));
        }
    }
    out
}

/// #592: the slip angles (degrees) a table's rows keep: a node under this has none (read back as 0). Well under
/// `PACE_SLIP_FREE` (every slip angle kept made the eight tables 3.35 MB for 2.1).
const SLIP_ROW: f32 = 3.0;

/// #592: the `slip from NODE: degrees...` rows of a section (runs of 16 at most; none for a node under `SLIP_ROW`).
fn slip_rows(slip: &[f32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < slip.len() {
        if slip[i] < SLIP_ROW {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < slip.len() && slip[j] >= SLIP_ROW && j - i < 16 {
            j += 1;
        }
        let run: Vec<String> = slip[i..j].iter().map(|a| format!("{a:.1}")).collect();
        out.push_str(&format!("slip from {i}: {}\n", run.join(" ")));
        i = j;
    }
    out
}

/// #592: the slip angles (degrees, 0 where the rows have none) of the shared table (`car` `None`) or of car model
/// `car`'s own section in a table for `line`; a car with no section of its own gets the shared table's, as with its
/// caps. `None` when the text is not a table for this line or the section has no slip rows (a table practised before
/// #592: the drivers' pace then goes unchecked by it).
pub fn parse_slip(text: &str, line: &RacingLine, car: Option<u32>) -> Option<Vec<f32>> {
    let want = car.filter(|&c| parse_car(text, line, c).is_some());
    parse_rows(text, line, want, "slip from ", 1.0, 0.0)
}

/// The `from NODE: speeds...` rows of a table (runs of 16 at most; no row for a node with no cap).
fn rows(caps: &[f32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < caps.len() {
        if caps[i] > NO_CAP {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < caps.len() && caps[j] <= NO_CAP && j - i < 16 {
            j += 1;
        }
        let run: Vec<String> = caps[i..j].iter().map(|c| format!("{:.1}", c * 3.6)).collect();
        out.push_str(&format!("from {i}: {}\n", run.join(" ")));
        i = j;
    }
    out
}

/// The shared caps (m/s, `f32::MAX` = none) of a table for `line`, or `None` when the text is not a table for this
/// line. The cars' own sections (`parse_car`) are not read.
pub fn parse(text: &str, line: &RacingLine) -> Option<Vec<f32>> {
    parse_section(text, line, None)
}

/// #583: car model `car`'s own caps in a table for `line` (its `car NN` section), or `None` when the text is not a table
/// for this line or has no section for the car (the car then drives the shared table).
pub fn parse_car(text: &str, line: &RacingLine, car: u32) -> Option<Vec<f32>> {
    parse_section(text, line, Some(car))
}

/// The rows of the shared table (`None`) or of one car's section.
fn parse_section(text: &str, line: &RacingLine, want: Option<u32>) -> Option<Vec<f32>> {
    parse_rows(text, line, want, "from ", 3.6, f32::MAX)
}

/// The rows starting with `prefix` of the shared table (`None`) or of one car's section, each value divided by `per`,
/// `none` where no row has the node.
fn parse_rows(text: &str, line: &RacingLine, want: Option<u32>, prefix: &str, per: f32, none: f32) -> Option<Vec<f32>> {
    let n = line.nodes.len();
    let mut caps = vec![none; n];
    let (mut nodes_ok, mut line_ok, mut any) = (false, false, false);
    // the section the rows belong to (`None`: the shared table, before any `car` row)
    let mut section: Option<u32> = None;
    for row in text.lines() {
        let row = row.split('#').next().unwrap_or("").trim();
        if let Some(v) = row.strip_prefix("nodes ") {
            nodes_ok = v.trim().parse::<usize>().ok() == Some(n);
        } else if let Some(v) = row.strip_prefix("line ") {
            line_ok = u32::from_str_radix(v.trim(), 16).ok() == Some(checksum(line));
        } else if let Some(v) = row.strip_prefix("car ") {
            section = Some(v.trim().parse().ok()?);
        } else if let Some(v) = row.strip_prefix(prefix) {
            if section != want {
                continue;
            }
            let (at, speeds) = v.split_once(':')?;
            let at: usize = at.trim().parse().ok()?;
            for (k, s) in speeds.split_whitespace().enumerate() {
                let x: f32 = s.parse().ok()?;
                *caps.get_mut(at + k)? = if per == 1.0 { x } else { (x / per).max(1.0) };
                any = true;
            }
        }
    }
    (nodes_ok && line_ok && any).then_some(caps)
}

/// What a practice run did, for the tool's log.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// flying laps driven, the incidents in them, and the last and the best lap (ms)
    pub laps: u32,
    pub incidents: u32,
    pub last_ms: Option<u32>,
    pub best_ms: Option<u32>,
    /// the incidents of the last five laps
    pub late: u32,
    /// where the incidents of the last five laps were (node, what)
    pub where_late: Vec<(usize, &'static str)>,
    /// `Bench::sector`: the mean time (s) the flying laps took between the two nodes, and how many of them count
    pub sector_s: Option<f32>,
    pub sector_laps: u32,
    /// #588: the median of the same laps (one car's gain: a lap gone wrong without an incident, a rescue, does not decide
    /// it [O: an Avalanche alone on RuhrStadt's side road, -1.81 s by the mean, as quick as the others in a race])
    pub sector_median_s: Option<f32>,
    /// #582: on how many of the flying laps the car was in the air at each node (a flight of `FLIGHT_MIN_S` or more),
    /// and the speed (m/s) it last had there
    pub air: Vec<u16>,
    pub speed: Vec<f32>,
    /// #592: the largest slip angle (degrees: the car's velocity to its nose) the car had at each node on the flying
    /// laps, with all four wheels down above `SLIP_MIN_V` (0 = none seen)
    pub slip: Vec<f32>,
}

/// What a practice run drives on and looks at. The default is a track's own practice: the main line, the whole lap.
#[derive(Debug, Clone, Default)]
pub struct Bench<'a> {
    /// RIVALS (phase 6): drive this route every lap (a routes file's text and the route's place in it); the notes'
    /// caps are then the route's line's. `None`: the main line, no route taken
    pub route: Option<(&'a str, usize)>,
    /// only incidents between these two nodes count (a route's practice: the rest of the lap is the track's own)
    pub watch: Option<(usize, usize)>,
    /// only the caps between these two nodes come down for an incident (a route's practice: its own line; the main
    /// line before and after it has the track's table, which its own practice proved)
    pub learn: Option<(usize, usize)>,
    /// nodes on soft ground by design (a route over grass): wheels on it are no incident there
    pub soft: &'a [bool],
    /// time every flying lap between these two nodes (`Report::sector_s`)
    pub sector: Option<(usize, usize)>,
    /// RIVALS (phase 7): the stand-in's bench: the player's car (the human's slot, driven by the AI) with its grip level
    /// raised by this many levels (`standin::seat`). `None`: an AI car of the Hard level
    pub skill: Option<f32>,
    /// #588: the main line's caps the car drives off the route (a car's own table, `own_main`). `None`: the shared table
    pub main: Option<&'a [f32]>,
}

/// RIVALS (phase 6): how far past the end of a route's line incidents still count (nodes: a car that comes off the
/// route too fast shows it there), and how far either side of the line the lap is timed against the main line.
const ROUTE_WATCH: usize = 60;
/// A route's line this close (m) to the main line is the main line as far as a speed goes.
const ROUTE_NEAR: f32 = 1.0;
const ROUTE_SECTOR: usize = 250;

/// A route of a track as practice sees it.
#[derive(Debug, Clone)]
pub struct RouteInfo {
    pub name: String,
    /// the checksum of the route's racing line
    pub line: u32,
    /// the first and last node of the stretch practice learns (where the route's line is not the main line), of the
    /// stretch whose incidents count (`ROUTE_WATCH` further), and of the timed sector
    pub learn: (usize, usize),
    pub watch: (usize, usize),
    pub sector: (usize, usize),
    pub soft: Vec<bool>,
    /// the main line's table (`f32::MAX` = no cap)
    pub main: Vec<f32>,
    /// the nodes where the route's line is within `ROUTE_NEAR` of the main line: the main table's speed is where its
    /// practice starts there
    pub near: Vec<bool>,
}

/// The routes of `text` (a routes file) on `track`, as practice needs them. Empty when the text is not for this track.
pub fn routes(root: &Path, track: u32, text: &str) -> Result<Vec<RouteInfo>, String> {
    let mut race = bench(root, track, 1)?;
    race.set_routes(Some(text), None);
    let n = race.ai_line.nodes.len();
    let main = race.ai_caps().map_or_else(|| vec![f32::MAX; n], <[f32]>::to_vec);
    let back = |i: usize, d: usize| (i + n - d.min(n / 4)) % n;
    let on = |i: usize, d: usize| (i + d.min(n / 4)) % n;
    let main_line = &race.ai_line;
    let near = |r: &crate::ai::RouteLine| -> Vec<bool> { r.line.nodes.iter().zip(&main_line.nodes).map(|(a, b)| (a.x - b.x).hypot(a.z - b.z) < ROUTE_NEAR).collect() };
    Ok(race.ai_routes.iter().map(|r| RouteInfo { near: near(r), name: r.name.clone(), line: checksum(&r.line), learn: (r.from, r.to), watch: (r.from, on(r.to, ROUTE_WATCH)), sector: (back(r.from, ROUTE_SECTOR), on(r.to, ROUTE_SECTOR)), soft: r.soft.clone(), main: main.clone() }).collect())
}

/// Node `i` lies on the stretch from `span.0` on to `span.1` (round the ring of `n`).
fn within(span: (usize, usize), i: usize, n: usize) -> bool {
    (i + n - span.0) % n <= (span.1 + n - span.0) % n
}

/// One car alone on the Hard level under Rivals, a driver who makes no mistakes at the full pace: the practice bench.
fn bench(root: &Path, track: u32, car: u32) -> Result<Race, String> {
    bench_for(root, track, car, None, None)
}

/// `bench`, or with `skill` (phase 7) the stand-in's: the player's car with its grip raised by `skill` levels; with
/// `main` (#588) on these caps of the main line instead of the shared table.
fn bench_for(root: &Path, track: u32, car: u32, skill: Option<f32>, main: Option<&[f32]>) -> Result<Race, String> {
    let mut race = Race::load_with(root, track, &[car], skill.map(|_| 0), Some(100_000), Difficulty::Hard)?;
    race.ai_vector[10] = 0.0;
    race.set_fixed_tick(Some(PHYSICS_HZ.get()));
    race.set_ai_style(AiStyle::Rivals);
    // #593: the bench puts a car back by its own rules (`ASTRAY_S`)
    race.set_lost_reset(false);
    // #583: the bench starts from the shared table, not the car's own (the shared route table is practised and timed
    // on it); #588: a car's own route practice on its own (`Bench::main`). The notes' caps go over it
    if let Some(main) = main.filter(|m| m.len() == race.ai_line.nodes.len()) {
        race.set_practice_caps(main);
    } else if let Some(shared) = race.ai_caps().map(<[f32]>::to_vec) {
        race.set_practice_caps(&shared);
    }
    if let Some(skill) = skill {
        crate::standin::seat(&mut race, 0, skill);
    }
    let ai = &mut race.racers[0].ai;
    ai.set_temper(Temper { aggression: 0.5, eagerness: 1.0 });
    ai.set_style(AiStyle::Rivals, Character { pace: 1.0, aggression: 0.5, eagerness: 1.0, defence: 0.0, consistency: 1.0, composure: 1.0 });
    ai.set_headroom(1.0);
    // #617: the table is learned at the full, steady pace: no level's form
    ai.set_form(0.0);
    // (the track's own practice stays on the main line; a route's bench forces its route, `drive`)
    ai.route_force = Some(0);
    Ok(race)
}

/// The caps practice starts from: what the drivers of a track without a table go by (`GameAi::model_speed`: the law
/// in every bend, less over a crest, and no take-off where a bend follows), at the factor `START`. A place that
/// practice gives up on goes back to these, so it keeps the crest rule's protection.
pub fn start_caps(root: &Path, track: u32) -> Result<Vec<f32>, String> {
    let race = bench(root, track, 1)?;
    let ai = &race.racers[0].ai;
    // (a crest too flat to matter gives a take-off speed no car reaches: no cap)
    let k = start_factor();
    Ok((0..race.ai_line.nodes.len()).map(|j| ai.model_speed(j, k)).map(|v| if v > NO_CAP { f32::MAX } else { v }).collect())
}

/// `START`, or the factor in `MOTOR_PRACTICE_START` (diagnosis, #591): a change of 0.2 % moves no cap by much but sends
/// the chaotic learning down another branch, so several such runs measure how much a table's batch numbers owe to
/// chance (the practice lengths 56 / 60 / 64 share their first 56 laps: one branch, not three).
fn start_factor() -> f32 {
    // (a value that does not read stops the run: a silent 1.10 would repeat the baseline as if it were another branch)
    std::env::var("MOTOR_PRACTICE_START").map_or(START, |s| match s.trim().parse::<f32>() {
        Ok(k) if (0.5..=2.0).contains(&k) => k,
        _ => panic!("MOTOR_PRACTICE_START={s:?}: give a factor between 0.5 and 2 (START is {START})"),
    })
}

/// #588: car model `car`'s own main table on `track` (its `car NN` section of the embedded table), else the shared one;
/// no cap anywhere when the track has no table for its line.
pub fn own_main(root: &Path, track: u32, car: u32) -> Result<Vec<f32>, String> {
    let race = bench(root, track, car)?;
    let n = race.ai_line.nodes.len();
    let own = shipped(track).and_then(|t| parse_car(t, &race.ai_line, car));
    Ok(own.or_else(|| race.ai_caps().map(<[f32]>::to_vec)).unwrap_or_else(|| vec![f32::MAX; n]))
}

/// The racing line of `track` as the practice bench drives it (for `format` and the tool's checks).
pub fn line(root: &Path, track: u32) -> Result<RacingLine, String> {
    Ok(bench(root, track, 1)?.ai_line)
}

#[derive(Clone, Copy)]
struct Sample {
    t: f32,
    node: usize,
    v: f32,
    air: bool,
}

/// What practice knows about a track's line, node by node.
#[derive(Debug, Clone)]
pub struct Notes {
    /// the cap on the speed (m/s, `f32::MAX` = none)
    pub caps: Vec<f32>,
    /// the share a cap rises by per lap
    gain: Vec<f32>,
    /// the highest cap a lap was driven at with the car up against it and no incident blamed on the node (0 = none yet)
    good: Vec<f32>,
    /// #591: the highest speed the car drove at the node on a lap no incident was blamed on it (0 = none yet)
    clean: Vec<f32>,
    /// where slowing down does not cure the incident (see `FLOOR`): the kinds (`HIT`, `SLIDE`, `ROAD`) that do not
    /// count there, and where no cap rises (nothing there would stop it)
    pub incurable: Vec<u8>,
    /// where the caps started
    start: Vec<f32>,
    floor: Vec<f32>,
    /// per place (`SITE` nodes): the laps in a row with an incident there, this lap's included
    streak: Vec<u32>,
    hit: Vec<bool>,
    /// `hold` has been called: these are held laps
    held: bool,
    /// an incident was blamed on the node at some time: its cap is a limit this car found, not just where it stands
    cut: Vec<bool>,
}

impl Notes {
    /// A fresh practice: every bend at `START` times the law, the straights free.
    pub fn fresh(root: &Path, track: u32) -> Result<Notes, String> {
        let start = start_caps(root, track)?;
        let n = start.len();
        let sites = n / SITE + 1;
        Ok(Notes { caps: start.clone(), gain: vec![GAIN; n], good: vec![0.0; n], clean: vec![0.0; n], incurable: vec![0; n], floor: start.iter().map(|&c| if c == f32::MAX { 0.0 } else { c * FLOOR }).collect(), start, streak: vec![0; sites], hit: vec![false; sites], held: false, cut: vec![false; n] })
    }

    /// RIVALS (phase 6): a fresh practice of route `k` of `text` (a routes file): the track's own table everywhere, and
    /// on the route's line (where it is not the main line) every bend at `START` times the law again; only the stretch
    /// `RouteInfo::learn` rises. `main` is the main table the car drives (#588: its own, `own_main`; `info.main` = the
    /// shared one).
    pub fn fresh_route(root: &Path, track: u32, text: &str, k: usize, info: &RouteInfo, main: &[f32]) -> Result<Notes, String> {
        let mut race = bench(root, track, 1)?;
        race.set_routes(Some(text), None);
        let n = race.ai_line.nodes.len();
        let (from, to) = race.ai_routes.get(k).map(|r| (r.from, r.to)).ok_or_else(|| format!("practice: track {track} has no route {k}"))?;
        let law = race.racers[0].ai.route_model_speeds(k, start_factor());
        if main.len() != n {
            return Err(format!("practice: {} caps for a line of {n} nodes", main.len()));
        }
        let start: Vec<f32> = (0..n).map(|j| if (from..=to).contains(&j) && !info.near.get(j).is_some_and(|&b| b) { if law[j] > NO_CAP { f32::MAX } else { law[j] } } else { main[j] }).collect();
        let sites = n / SITE + 1;
        Ok(Notes {
            caps: start.clone(),
            gain: (0..n).map(|j| if within(info.learn, j, n) { GAIN } else { 0.0 }).collect(),
            good: vec![0.0; n],
            clean: vec![0.0; n],
            incurable: vec![0; n],
            floor: start.iter().map(|&c| if c == f32::MAX { 0.0 } else { c * FLOOR }).collect(),
            start,
            streak: vec![0; sites],
            hit: vec![false; sites],
            held: false,
            cut: vec![false; n],
        })
    }

    /// For held laps of a table: `caps` as they are and what `incurable` adds to the places no speed cures; nothing
    /// rises, an incident takes 2 % off. The rest (the floors, the places' streaks) stays as it was, so a car's notes go
    /// from one round of held laps to the next.
    pub fn hold(&mut self, caps: &[f32], incurable: &[u8]) -> Result<(), String> {
        if caps.len() != self.caps.len() || incurable.len() != caps.len() {
            return Err(format!("practice: {} caps for a line of {} nodes", caps.len(), self.caps.len()));
        }
        if !self.held {
            // what is proven is what the table holds when the held laps begin: a place found incurable goes back to it
            (self.held, self.start) = (true, caps.to_vec());
            self.good = vec![0.0; caps.len()];
            self.clean = vec![0.0; caps.len()];
            self.floor = caps.iter().map(|&c| if c == f32::MAX { 0.0 } else { c * HELD_FLOOR }).collect();
        }
        self.caps = caps.to_vec();
        self.gain = vec![GAIN_MIN; caps.len()];
        for (mine, &theirs) in self.incurable.iter_mut().zip(incurable) {
            *mine |= theirs;
        }
        Ok(())
    }

    /// The limits this car found: at every node an incident was ever blamed on, the highest cap it then drove cleanly
    /// (the cap as it stands is a little under or over that, wherever the last cut or rise left it; with no clean lap
    /// since, the cap as it stands); `f32::MAX` everywhere else. A cap the car never got into trouble at says nothing
    /// about the road, only how far this car got: a slow car's must not hold a quicker one back.
    pub fn limits(&self) -> Vec<f32> {
        (0..self.caps.len()).map(|k| if !self.cut[k] || self.caps[k] == f32::MAX { f32::MAX } else if self.good[k] > 0.0 { self.good[k] } else { self.caps[k] }).collect()
    }

    /// The highest cap this car drove cleanly at every node (0 = it never came up against one there).
    pub fn tested(&self) -> &[f32] {
        &self.good
    }

    /// Where the caps started (`start_caps`).
    pub fn start(&self) -> &[f32] {
        &self.start
    }
}

/// One car on the practice bench: its model, and the stand-in's skill (`Bench::skill`; `None` = an AI car).
pub type Seat = (u32, Option<f32>);

/// What `practise_track` found: the table, the notes for its file, whether the held laps came clean.
#[derive(Debug, Clone)]
pub struct Practised {
    pub caps: Vec<f32>,
    pub notes: Vec<String>,
    pub clean: bool,
    /// the quickest lap of the last round of held laps (ms)
    pub best_ms: Option<u32>,
    /// #583: every car's own table (proven clean alone on it), by car model; empty with a single seat (its table is
    /// `caps`)
    pub cars: Vec<(u32, Vec<f32>)>,
    /// #592: the largest slip angle (degrees) at each node on the last round of held laps: of any car on the shared
    /// table (`slip`), and of each car of `cars` on its own (`car_slip`, in the same order)
    pub slip: Vec<f32>,
    pub car_slip: Vec<Vec<f32>>,
}

/// Held laps per round, and the most rounds, before a table counts as proven (or not clean).
const VERIFY_LAPS: u32 = 6;
const ROUNDS: usize = 12;

/// A car's run on the bench: its seat, its notes afterwards, what the run did.
pub type Run = (Seat, Notes, Report);

/// The bench of a seat (`each_car`): what it drives on (a route, its own main table) besides its skill.
pub type BenchOf<'a, 'b> = &'b (dyn Fn(Seat) -> Bench<'a> + Sync);

/// The track's own practice: the main line, the whole lap, the seat's skill.
fn plain(seat: Seat) -> Bench<'static> {
    Bench { skill: seat.1, ..Bench::default() }
}

/// Every car of `items` on its own with its notes for `laps` flying laps (`drive_on` on the seat's bench `on`), `jobs`
/// at a time.
pub fn each_car(root: &Path, track: u32, items: Vec<(Seat, Notes)>, laps: u32, learn: bool, jobs: usize, on: BenchOf) -> Result<Vec<Run>, String> {
    let mut done = Vec::new();
    let mut items = items.into_iter();
    loop {
        let group: Vec<(Seat, Notes)> = items.by_ref().take(jobs.max(1)).collect();
        if group.is_empty() {
            break;
        }
        let got: Vec<Result<Run, String>> = std::thread::scope(|sc| {
            let hs: Vec<_> = group
                .into_iter()
                .map(|(seat, mut notes)| sc.spawn(move || drive_on(root, track, seat.0, &mut notes, laps, learn, &on(seat)).map(|rep| (seat, notes, rep))))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("a practice thread panicked".into()))).collect()
        });
        for g in got {
            done.push(g?);
        }
    }
    Ok(done)
}

/// #582: where the cars of `seats` fly on `track` (`motorrace --flights`): every car alone for `VERIFY_LAPS` held laps
/// with the track's embedded table on the racing line as it is built in, then `flights::zones` of what they did, each
/// with a note for the file (its length, the mean speed at the take-off, how far the line turns over it, how many
/// cars fly there). Each car drives its own table (#583), else the shared one. An error when the track has no table for its line: practise first. Held laps, not learning ones:
/// while it learns a car flies wherever it is thrown off, at speeds no table keeps [O: 81 m through a bend of 42
/// degrees on Olympos, by 4 cars of 14 on half their learning laps and by none with the table].
pub fn flights(root: &Path, track: u32, seats: &[Seat], jobs: usize, log: &dyn Fn(String)) -> Result<Vec<(crate::flights::Zone, String)>, String> {
    let race = bench(root, track, 1)?;
    let line = race.ai_line.clone();
    let n = line.nodes.len();
    let caps = race.ai_caps().ok_or_else(|| format!("track {track}: no practice table for its racing line: practise first (--practice)"))?.to_vec();
    let items = seats
        .iter()
        .map(|&seat| {
            let mut notes = Notes::fresh(root, track)?;
            // #583: the car's own table, where it has one
            let own = shipped(track).and_then(|t| parse_car(t, &line, seat.0));
            notes.hold(own.as_deref().unwrap_or(&caps), &vec![0; n])?;
            Ok((seat, notes))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let runs = each_car(root, track, items, VERIFY_LAPS, false, jobs, &plain)?;
    for ((car, _), _, rep) in &runs {
        log(format!("track {track} car{car:02}: {} held laps, {} incidents, best {}, in the air over {} nodes", rep.laps, rep.incidents, rep.best_ms.map_or("-".into(), fmt_ms), rep.air.iter().filter(|&&a| a > 0).count()));
    }
    let flew: Vec<&Report> = runs.iter().map(|r| &r.2).filter(|rep| rep.laps > 0 && rep.air.len() == n).collect();
    let air: Vec<Vec<f32>> = flew.iter().map(|rep| rep.air.iter().map(|&a| f32::from(a) / rep.laps as f32).collect()).collect();
    Ok(crate::flights::zones(&line, &air)
        .into_iter()
        .map(|z| {
            let m = crate::flights::length_m(&line, z);
            let mid = (z.from + ((z.to + n - z.from) % n) / 2) % n;
            let cars = air.iter().filter(|a| a[mid] >= 0.5).count();
            let v = flew.iter().map(|rep| rep.speed[z.from]).sum::<f32>() / flew.len().max(1) as f32;
            (z, format!("{m:.0} m, {:.0} km/h at the take-off, the line turns {:+.1} deg, {cars} of {} cars", v * 3.6, crate::flights::turn_deg(&line, z), flew.len()))
        })
        .collect())
}

/// Practise `track` with every car of `seats`, `jobs` at a time (`motorrace --practice`; phase 7: the stand-in's own
/// table). Every car learns alone for `laps` flying laps; at each node the lowest limit a car found wins, less `SAFETY`;
/// then rounds of held laps by every car with the table as it stands, each incident lowering the stretch before it, until
/// a round is clean (at most `ROUNDS`). `log` gets one line per step.
pub fn practise_track(root: &Path, track: u32, seats: &[Seat], laps: u32, jobs: usize, log: &dyn Fn(String)) -> Result<Practised, String> {
    let line = line(root, track)?;
    let n = line.nodes.len();
    let each = |items: Vec<(Seat, Notes)>, laps: u32, learn: bool| each_car(root, track, items, laps, learn, jobs, &plain);
    let fresh = seats.iter().map(|&seat| Notes::fresh(root, track).map(|notes| (seat, notes))).collect::<Result<Vec<_>, _>>()?;
    let learned = each(fresh, laps, true)?;
    let mut notes = vec![format!("track {track}, cars {}, {laps} learning laps each, safety {SAFETY}", seats.iter().map(|s| s.0.to_string()).collect::<Vec<_>>().join(","))];
    for ((car, _), _, rep) in &learned {
        log(format!("track {track} car{car:02}: learned over {} laps, {} incidents ({} in the last five), last lap {}, best {}", rep.laps, rep.incidents, rep.late, rep.last_ms.map_or("-".into(), fmt_ms), rep.best_ms.map_or("-".into(), fmt_ms)));
    }
    let mut caps = merge(&learned.iter().map(|r| &r.1).collect::<Vec<_>>(), n, SAFETY);
    // #583: every car's own table starts from its own learning (with a single seat, that is the shared table)
    let own: Vec<(Seat, Notes)> = if seats.len() > 1 { learned.iter().map(|(seat, notes, _)| (*seat, notes.clone())).collect() } else { Vec::new() };
    let mut incurable = merge_incurable(&learned, n);
    // held laps: every car with the table as it stands; an incident lowers the stretch before it
    let mut held: Vec<(Seat, Notes)> = learned.into_iter().map(|(seat, notes, _)| (seat, notes)).collect();
    let (mut clean, mut best_ms) = (false, None);
    let mut slip = vec![0.0f32; n];
    for round in 1..=ROUNDS {
        for (_, notes) in &mut held {
            notes.hold(&caps, &incurable)?;
        }
        let runs = each(held, VERIFY_LAPS, false)?;
        let incidents: u32 = runs.iter().map(|r| r.2.incidents).sum();
        let places: Vec<String> = runs.iter().flat_map(|r| r.2.where_late.iter().map(move |(node, what)| format!("car{:02} {what} at {node}", r.0 .0))).take(8).collect();
        log(format!("track {track} round {round}: {incidents} incidents in {VERIFY_LAPS} held laps by {} cars{}", runs.len(), if places.is_empty() { String::new() } else { format!(" ({})", places.join(", ")) }));
        caps = (0..n).map(|k| runs.iter().map(|r| r.1.caps[k]).fold(f32::MAX, f32::min)).collect();
        incurable = merge_incurable(&runs, n);
        best_ms = runs.iter().filter_map(|r| r.2.best_ms).min();
        slip = (0..n).map(|k| runs.iter().filter_map(|r| r.2.slip.get(k)).fold(0.0f32, |a, &b| a.max(b))).collect();
        if incidents == 0 {
            clean = true;
            for ((car, _), _, rep) in &runs {
                notes.push(format!("car{car:02}: lap {} with the table", rep.best_ms.map_or("-".into(), fmt_ms)));
            }
        }
        held = runs.into_iter().map(|(seat, notes, _)| (seat, notes)).collect();
        if clean {
            break;
        }
    }
    let places = incurable.iter().enumerate().filter(|&(k, &b)| b != 0 && incurable[(k + n - 1) % n] == 0).map(|(k, &b)| format!("{k} ({})", kind_names(b))).collect::<Vec<_>>();
    if !places.is_empty() {
        notes.push(format!("places no speed cures (from node): {}", places.join(", ")));
        log(format!("track {track}: places no speed cures, from node {}", places.join(", ")));
    }
    if !clean {
        notes.push(format!("NOT CLEAN after {ROUNDS} rounds of held laps: incidents remain"));
        log(format!("track {track}: NOT CLEAN after {ROUNDS} rounds"));
    }
    let (cars, car_slip) = own_tables(root, track, own, jobs, &mut notes, log)?.into_iter().map(|p| ((p.seat.0, p.caps), p.slip)).unzip();
    Ok(Practised { caps, notes, clean, best_ms, cars, slip, car_slip })
}

/// #591: the places no speed cures in any of `runs` (a line of `n` nodes): the kinds of every car's, together.
pub fn merge_incurable(runs: &[Run], n: usize) -> Vec<u8> {
    (0..n).map(|k| runs.iter().fold(0, |kinds, r| kinds | r.1.incurable[k])).collect()
}

/// The table of `notes` (one car's, or every car's): at each node the lowest limit a car found; where no car found
/// one, the highest speed any car drove cleanly (no car got further), else where practice started. Less the safety
/// margin.
fn merge(notes: &[&Notes], n: usize, safety: f32) -> Vec<f32> {
    let limits: Vec<Vec<f32>> = notes.iter().map(|x| x.limits()).collect();
    (0..n)
        .map(|k| {
            let found = limits.iter().map(|l| l[k]).fold(f32::MAX, f32::min);
            let tested = notes.iter().map(|x| x.tested()[k]).fold(0.0f32, f32::max);
            let c = if found != f32::MAX { found } else if tested > 0.0 { tested } else { notes[0].start()[k] };
            if c == f32::MAX { c } else { c * safety }
        })
        .collect()
}

/// #588: a route's table from `notes` (one car's, or every car's): `merge` on the learnt stretch `learn`, the main
/// table `main` everywhere else.
pub fn merge_route(notes: &[&Notes], learn: (usize, usize), main: &[f32], safety: f32) -> Vec<f32> {
    let n = main.len();
    let m = merge(notes, n, safety);
    (0..n).map(|j| if within(learn, j, n) { m[j] } else { main[j] }).collect()
}

/// What `prove_alone` found for one car: its table after the held laps, whether a round came clean, its quickest held
/// lap (ms) and the median of its timed sector (s) in the last round (`Report::sector_median_s`).
#[derive(Debug, Clone)]
pub struct Proven {
    pub seat: Seat,
    pub caps: Vec<f32>,
    pub clean: bool,
    pub best_ms: Option<u32>,
    pub sector_s: Option<f32>,
    /// #592: the largest slip angle (degrees) at each node in its last round (`Report::slip`)
    pub slip: Vec<f32>,
}

/// #583: every car's table proven alone in rounds of held laps on its bench `on`, as the shared table is (a car that
/// comes clean stops, at most `ROUNDS`; each car's places no speed cures are its own). `cars` holds each car's notes and
/// its table to start from; `what` names the rounds in the log.
pub fn prove_alone(root: &Path, track: u32, cars: Vec<(Seat, Notes, Vec<f32>)>, jobs: usize, on: BenchOf, what: &str, log: &dyn Fn(String)) -> Result<Vec<Proven>, String> {
    // per car: its notes, its places no speed cures, and what it came to
    let mut cars: Vec<(Notes, Vec<u8>, Proven)> = cars
        .into_iter()
        .map(|(seat, notes, caps)| {
            let incurable = notes.incurable.clone();
            (notes, incurable, Proven { seat, caps, clean: false, best_ms: None, sector_s: None, slip: Vec::new() })
        })
        .collect();
    for round in 1..=ROUNDS {
        let mut items = Vec::new();
        for (k, (notes, incurable, p)) in cars.iter_mut().enumerate() {
            if !p.clean {
                notes.hold(&p.caps, incurable)?;
                items.push((k, p.seat, notes.clone()));
            }
        }
        if items.is_empty() {
            break;
        }
        let order: Vec<usize> = items.iter().map(|i| i.0).collect();
        let runs = each_car(root, track, items.into_iter().map(|(_, seat, notes)| (seat, notes)).collect(), VERIFY_LAPS, false, jobs, on)?;
        let mut dirty = Vec::new();
        for (k, (seat, after, rep)) in order.into_iter().zip(runs) {
            let car = &mut cars[k];
            (car.2.caps, car.1, car.2.best_ms, car.2.sector_s) = (after.caps.clone(), after.incurable.clone(), rep.best_ms, rep.sector_median_s);
            car.2.slip = rep.slip;
            car.0 = after;
            car.2.clean = rep.incidents == 0;
            if !car.2.clean {
                dirty.push(format!("car{:02} {}", seat.0, rep.incidents));
            }
        }
        log(format!("track {track} {what}, round {round}: {}", if dirty.is_empty() { "all clean".to_string() } else { format!("incidents: {}", dirty.join(", ")) }));
    }
    Ok(cars.into_iter().map(|c| c.2).collect())
}

/// #583: every car's own table from its own learning laps (`merge` of its notes alone), proven alone (`prove_alone`);
/// only the clean ones are kept. A note per car goes to `notes`.
fn own_tables(root: &Path, track: u32, learned: Vec<(Seat, Notes)>, jobs: usize, notes: &mut Vec<String>, log: &dyn Fn(String)) -> Result<Vec<Proven>, String> {
    let n = learned.first().map_or(0, |l| l.1.caps.len());
    let start = learned
        .into_iter()
        .map(|(seat, notes)| {
            let caps = merge(&[&notes], n, OWN_SAFETY);
            (seat, notes, caps)
        })
        .collect();
    let cars = prove_alone(root, track, start, jobs, &plain, "own tables", log)?;
    for p in &cars {
        let lap = p.best_ms.map_or("-".into(), fmt_ms);
        notes.push(if p.clean { format!("car{:02}: lap {lap} with its own table", p.seat.0) } else { format!("car{:02}: not clean on its own table after {ROUNDS} rounds (lap {lap}): drives the shared table", p.seat.0) });
        log(format!("track {track} car{:02}: own table, best held lap {lap}{}", p.seat.0, if p.clean { "" } else { ", NOT CLEAN: left out" }));
    }
    // (a table that is not clean is left out: the car drives the shared one, which all cars proved. Held laps cut no
    // cap below `HELD_FLOOR`, and a place hit on every other lap is never marked incurable: the rounds can repeat
    // themselves [O: ASC on RedRock, a hit at node 370 on laps 1, 3 and 5 of every round])
    Ok(cars.into_iter().filter(|p| p.clean).collect())
}

/// Drive `car` alone on `track` for `laps` flying laps with `notes`. With `learn` the caps the car comes up against
/// rise by their gain at the end of every lap. An incident lowers the caps of the stretch before it (by twice their
/// gain, at least 2 %, never below their floor) and halves their gain. A place with an incident on `INCURABLE_LAPS`
/// laps in a row, each slower than the one before, is not cured by slowing down: it is marked incurable for that kind
/// of incident (#591), incidents of that kind there no longer count and do not hold back the other kinds, the stretch
/// gets back the highest speed the car drove there cleanly, and no cap there rises any more.
pub fn drive(root: &Path, track: u32, car: u32, notes: &mut Notes, laps: u32, learn: bool) -> Result<Report, String> {
    drive_on(root, track, car, notes, laps, learn, &Bench::default())
}

/// `drive` on `bench`: the main line or a route, the whole lap or a stretch of it, with a sector timed.
pub fn drive_on(root: &Path, track: u32, car: u32, notes: &mut Notes, laps: u32, learn: bool, on: &Bench) -> Result<Report, String> {
    let mut race = bench_for(root, track, car, on.skill, on.main)?;
    let n = race.ai_line.nodes.len();
    if notes.caps.len() != n {
        return Err(format!("practice: {} caps for a line of {n} nodes", notes.caps.len()));
    }
    // RIVALS (phase 6): a route's practice: the car takes that route every lap, and the notes are its line's
    let route = match on.route {
        Some((text, k)) => {
            if race.set_routes(Some(text), None) <= k {
                return Err(format!("practice: track {track} has no route {k}"));
            }
            race.racers[0].ai.route_force = Some(k as u8 + 1);
            Some(k)
        }
        None => None,
    };
    let apply = |race: &mut Race, caps: &[f32]| match route {
        Some(k) => race.racers[0].ai.set_route_caps(k, caps),
        None => race.set_practice_caps(caps),
    };
    apply(&mut race, &notes.caps);
    let (mut sector_at, mut sector_sum, mut sector_all) = (None::<f32>, 0.0f32, Vec::new());
    let dt = 1.0 / 60.0;
    let mut report = Report::default();
    let mut seen = vec![0.0f32; n];
    // this lap: the car came up against the cap of the node, an incident was blamed on it
    let (mut bound, mut blamed) = (vec![false; n], vec![false; n]);
    let mut hist: VecDeque<Sample> = VecDeque::new();
    let (mut t, mut calm, mut stuck, mut astray) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    // #591: the kinds of the incidents let pass since the car was last calm (`CALM_S`) at a place no speed cures
    let mut masked = 0u8;
    // the nodes the car has come along the line (back counts against it), and the furthest it has been
    let (mut run, mut furthest) = (0i64, 0i64);
    let mut prev_node = race.racers[0].ai.node();
    // the first lap, from the grid, is not a flying one: `flying` counts the laps after it
    let mut flying: i64 = -1;
    let mut late: Vec<(u32, usize, &'static str)> = Vec::new();
    // #582: the flight the car is in (its nodes so far, since when), and the nodes flown over this lap
    report.air = vec![0; n];
    report.slip = vec![0.0; n];
    let (mut hop, mut hop_t0): (Vec<usize>, f32) = (Vec::new(), 0.0);
    let mut flown = vec![false; n];
    // #581: when the wheels were last back from a flight of `FLIGHT_MIN_S` or more
    let mut landed: Option<f32> = None;
    let limit_s = 60.0 * 60.0 * 3.0;
    while flying < i64::from(laps) && t < limit_s {
        race.step(dt, Input::default());
        t += dt;
        let r = &race.racers[0];
        let tr = r.ai.traffic();
        let (node, v) = (tr.node, tr.speed);
        let (air, wheels) = (r.telemetry.contacts == 0, r.telemetry.contacts);
        hist.push_back(Sample { t, node, v, air });
        while hist.front().is_some_and(|s| s.t < t - 4.0) {
            hist.pop_front();
        }
        // what the car did at every node it has come past
        let ahead = (node + n - prev_node) % n;
        if ahead > 0 && ahead < n / 2 {
            for k in 1..=ahead {
                let q = (prev_node + k) % n;
                seen[q] = v;
                // #592: how near the grip's limit the car was there (read only: the drive is the same without it)
                if flying >= 1 && wheels >= 4 && v > SLIP_MIN_V {
                    let vel = race.racers[0].car.vel;
                    report.slip[q] = report.slip[q].max(vel.x.atan2(vel.z.abs().max(0.1)).abs().to_degrees());
                }
                bound[q] = notes.caps[q] != f32::MAX && v >= notes.caps[q] - BINDING;
            }
        }
        // the timed sector, on flying laps
        if let Some((a, b)) = on.sector.filter(|_| flying >= 1 && ahead > 0 && ahead < n / 2) {
            let passed = |x: usize| (x + n - prev_node) % n >= 1 && (x + n - prev_node) % n <= ahead;
            if passed(a) {
                sector_at = Some(t);
            }
            if let Some(t0) = sector_at.filter(|_| passed(b)) {
                (sector_sum, sector_at) = (sector_sum + (t - t0), None);
                sector_all.push(t - t0);
                report.sector_laps += 1;
            }
        }
        // #582: in the air: every node from where the wheels left the ground to where they are back, if that lasted
        if wheels < AIR_WHEELS {
            if hop.is_empty() {
                (hop_t0, hop) = (t, vec![prev_node]);
            }
            if ahead > 0 && ahead < n / 2 {
                hop.extend((1..=ahead).map(|k| (prev_node + k) % n));
            }
        } else if !hop.is_empty() {
            if t - hop_t0 >= FLIGHT_MIN_S {
                landed = Some(t);
                if flying >= 0 {
                    for &q in &hop {
                        flown[q] = true;
                    }
                }
            }
            hop.clear();
        }
        let lapped = node < prev_node && prev_node - node > n / 2;
        prev_node = node;
        if lapped {
            flying += 1;
            if flying >= 1 {
                for (count, flew) in report.air.iter_mut().zip(&flown) {
                    *count += u16::from(*flew);
                }
            }
            flown = vec![false; n];
            if flying >= 1 {
                report.laps += 1;
                report.last_ms = race.racers[0].progress.last_lap_ms;
                report.best_ms = match (report.best_ms, report.last_ms) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                for k in 0..n {
                    if !blamed[k] {
                        notes.clean[k] = notes.clean[k].max(seen[k]);
                    }
                    if bound[k] && !blamed[k] {
                        notes.good[k] = notes.good[k].max(notes.caps[k]);
                        // #591: not where an incident is let pass: nothing there would stop the rise [O: NeoCity's
                        // own tables 222 km/h into node 140 where the shared one had 183]
                        if learn && notes.incurable[k] == 0 {
                            notes.caps[k] *= 1.0 + notes.gain[k];
                        }
                    }
                }
                if learn {
                    apply(&mut race, &notes.caps);
                }
            }
            (bound, blamed) = (vec![false; n], vec![false; n]);
            for (streak, hit) in notes.streak.iter_mut().zip(notes.hit.iter_mut()) {
                *streak = if *hit { *streak + 1 } else { 0 };
                *hit = false;
            }
        }
        // the bench's rescue: a car that stands, or one that has not come any further along the line for `ASTRAY_S`
        // (off the road behind a barrier after a spin it drives to and fro above walking pace: a Dominator on Olympos
        // sat out the three hours that way, 10-27 m from the line [O, phase 8])
        stuck = if race.started() && race.racers[0].telemetry.kmh.abs() < 5.0 { stuck + dt } else { 0.0 };
        run += if ahead < n / 2 { ahead as i64 } else { ahead as i64 - n as i64 };
        if run > furthest || !race.started() {
            (furthest, astray) = (run, 0.0);
        } else {
            astray += dt;
        }
        if stuck > STUCK_S || astray > ASTRAY_S {
            // (nothing is blamed for a rescue: what put the car there has been, and the crawl of a trapped car says
            // nothing about the road: written into the notes it left a walking pace in the shared table [O, phase 8:
            // RuhrStadt 59 s a lap for 41 s])
            race.respawn(0);
            (stuck, astray, furthest, calm, landed, masked) = (0.0, 0.0, run, 0.0, None, 0);
            hop.clear();
            if std::env::var_os("MOTOR_PRACTICE_LOG").is_some() {
                eprintln!("  practice car{car:02} lap {flying} t {t:.2}: put back on the road at node {node}");
            }
            continue;
        }
        let dev = (tr.offset - tr.lane).abs();
        let body = &race.racers[0].car;
        let mut soft = body.wheel_mat.iter().flatten().filter(|&&m| race.world.materials.get(m).is_some_and(crate::world::Material::soft)).count();
        // RIVALS (phase 6): a route over grass: its ground is the road there (and for a moment either side of it)
        if (0..=2 * SOFT_REACH).any(|d| on.soft.get((node + n + d - SOFT_REACH) % n).is_some_and(|&s| s)) {
            soft = 0;
        }
        // RIVALS (#581): just down from a flight on a route's own line: wide is off the lane *and* at the corridor's
        // edge (the route line's room either side; the offset is + to the right)
        let on_route_line = route.is_some() && on.learn.is_some_and(|w| within(w, node, n));
        let just_landed = on_route_line && landed.is_some_and(|l| t - l <= LAND_S);
        let wide = if just_landed {
            let q = route.and_then(|k| race.ai_routes.get(k)).and_then(|r| r.line.nodes.get(node));
            dev > TOLERANCE && q.is_none_or(|q| (q.w_right - tr.offset).min(q.w_left + tr.offset) - tr.width * 0.5 < LAND_ROOM)
        } else {
            dev > TOLERANCE
        };
        let crash = hist.iter().find(|s| s.t >= t - CRASH_S).is_some_and(|s| s.v - v > CRASH && s.v > 20.0);
        let armed = calm >= CALM_S;
        if armed {
            masked = 0;
        }
        if soft == 0 && dev < TOLERANCE * 0.5 && tr.align > 0.985 && !air && v > 15.0 {
            calm += dt;
        } else if !armed {
            calm = 0.0;
        }
        // armed: every kind; just after an incident let pass at a place no speed cures (#591), every other kind
        let open = if armed { HIT | SLIDE | ROAD } else if masked != 0 { !masked & (HIT | SLIDE | ROAD) } else { 0 };
        let Some((what, kind)) = incident(crash, tr.align < ALIGN_MIN, soft >= SOFT_WHEELS, wide && !air, open) else { continue };
        calm = 0.0;
        if notes.incurable[node] & kind != 0 {
            // a place no speed cures, for this kind: the same goes on being this incident until the car is calm again,
            // anything else still counts [O: NeoCity before #587, grass at node 142 at any speed hid a 45-degree slide
            // at nodes 150-190 on every lap]
            masked |= kind;
            continue;
        }
        masked = 0;
        if flying < 0 || on.watch.is_some_and(|w| !within(w, node, n)) {
            // the launch from the grid is not practice; nor (a route's practice) the rest of the lap
            continue;
        }
        // the stretch to blame
        let mut t0 = t - BLAME_S;
        // (#581 tried blaming a route's incident `LAND_S` or more after a landing on the second before it only, not on
        // the flight: Atlantika's cut gained the same to the hundredth, RuhrStadt's side road's speeds moved: not kept)
        if let Some(first) = hist.iter().find(|s| s.t >= t - FLIGHT_BACK && s.air) {
            t0 = t0.min(first.t - FLIGHT_LEAD);
        }
        let from = hist.iter().find(|s| s.t >= t0).map_or(node, |s| s.node);
        let len = (node + n - from) % n;
        let learn = on.learn;
        let stretch = || (0..=len.min(n / 2)).map(move |d| (from + d) % n).filter(move |&k| learn.is_none_or(|w| within(w, k, n)));
        if stretch().next().is_none() {
            // (a route's practice: nothing of the route to blame)
            continue;
        }
        for k in stretch() {
            if notes.floor[k] == 0.0 {
                notes.floor[k] = seen[k].max(5.0) * if notes.held { HELD_FLOOR } else { FLOOR };
            }
        }
        let site = node / SITE;
        notes.hit[site] = true;
        // not cured by slowing down: lap after lap in a row, or with the whole stretch already at its floor
        let at_floor = notes.streak[site] + 1 >= INCURABLE_LAPS || stretch().all(|k| notes.caps[k] <= notes.floor[k] * 1.001);
        if at_floor {
            // lap after lap, slower each time, and still: the place is as it is. Its speed back, and no more blame
            // for this kind. #591: the speed back is the highest the car drove there cleanly, not where practice
            // started (a bend's start is the law at `START`, more than most cars ever drove there [O: NeoCity's own
            // tables 284 km/h at node 2710, the shared one 222]); with no clean lap there, where it started
            for k in stretch() {
                let back = notes.good[k].max(notes.clean[k]);
                notes.caps[k] = if back > 0.0 { back } else { notes.start[k] };
                notes.gain[k] = GAIN_MIN;
            }
            for d in 0..=2 * INCURABLE_REACH {
                notes.incurable[(node + n + d - INCURABLE_REACH) % n] |= kind;
            }
        } else {
            // the cut grows with the laps in a row the place has had an incident: 2 % a lap would take a dozen laps
            // to bring a car down from a take-off speed
            let again = 1.0 + notes.streak[site] as f32;
            for k in stretch() {
                let cut = ((2.0 * notes.gain[k]).max(0.02) * again).min(0.15);
                notes.caps[k] = notes.caps[k].min((seen[k].max(5.0) * (1.0 - cut)).max(notes.floor[k]));
                notes.gain[k] = (notes.gain[k] * 0.5).max(GAIN_MIN);
                (blamed[k], notes.cut[k]) = (true, true);
            }
        }
        apply(&mut race, &notes.caps);
        if flying >= 1 {
            report.incidents += 1;
            late.push((flying as u32, node, if at_floor { "incurable" } else { what }));
        }
        if std::env::var_os("MOTOR_PRACTICE_LOG").is_some() {
            eprintln!("  practice car{car:02} lap {flying} t {t:.2}: {what}{} at node {node}: {:.0} km/h, {dev:.2} m off its lane, {soft} wheels on grass, align {:.3}, {wheels} wheels down, blamed from node {from} ({len} nodes){}", if at_floor { " (incurable)" } else { "" }, v * 3.6, tr.align, landed.map_or(String::new(), |l| format!(", {:.2} s after a landing", t - l)));
        }
    }
    if t >= limit_s {
        return Err(format!("practice: track {track} car {car} did not get round ({} flying laps in three hours of driving)", flying.max(0)));
    }
    let last = report.laps.saturating_sub(4);
    report.where_late = late.iter().filter(|(lap, ..)| *lap >= last).map(|&(_, node, what)| (node, what)).collect();
    report.late = report.where_late.len() as u32;
    report.sector_s = (report.sector_laps > 0).then(|| sector_sum / report.sector_laps as f32);
    sector_all.sort_by(f32::total_cmp);
    report.sector_median_s = match sector_all.len() {
        0 => None,
        k if k % 2 == 1 => Some(sector_all[k / 2]),
        k => Some((sector_all[k / 2 - 1] + sector_all[k / 2]) * 0.5),
    };
    report.speed = seen;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use motor_data::aidat::Node;

    fn line(n: usize) -> RacingLine {
        RacingLine { nodes: (0..n).map(|i| Node { x: i as f32, z: (i as f32 * 0.1).sin() * 20.0, w_left: 5.0, w_right: 5.0, dir: [1.0, 0.0, 0.0], radius: 0.0, corner: 0 }).collect(), corners: Vec::new() }
    }

    #[test]
    fn laps_read_from_the_notes() {
        let text = "# x\n# car01: lap 0:27.21 with the table\n# car02: lap 1:02.50 with the table\n# car01: lap 0:26.38 with its own table\n# car03: not clean on its own table after 3 rounds (lap 0:30.00): drives the shared table\n";
        assert_eq!(laps(text), vec![(1, 26.38), (2, 62.5)]);
        let g = laps(shipped(5).unwrap());
        let at = |id: u32| g.iter().find(|l| l.0 == id).map(|l| l.1);
        assert_eq!((at(4), at(10)), (Some(25.16), Some(25.68)));
    }

    #[test]
    fn a_kind_let_pass_does_not_hide_the_others() {
        let all = HIT | SLIDE | ROAD;
        // the first of a hit, a slide, off the road, wide
        assert_eq!(incident(true, true, true, true, all), Some(("hit", HIT)));
        assert_eq!(incident(false, true, true, false, all), Some(("slide", SLIDE)));
        assert_eq!(incident(false, false, false, true, all), Some(("wide", ROAD)));
        // #591: grass let pass at a place no speed cures: the slide behind it still counts, the grass and the car's
        // place across the road do not
        assert_eq!(incident(false, true, true, true, !ROAD & all), Some(("slide", SLIDE)));
        assert_eq!(incident(false, false, true, true, !ROAD & all), None);
        assert_eq!(incident(true, false, false, false, 0), None);
        assert_eq!(kind_names(ROAD | SLIDE), "slide, wide or off the road");
    }

    #[test]
    fn a_table_reads_back_for_its_line_only() {
        let l = line(200);
        let mut caps = vec![f32::MAX; 200];
        for (k, c) in caps.iter_mut().enumerate().skip(40).take(50) {
            *c = 50.0 + k as f32 * 0.1;
        }
        caps[150] = 61.25;
        // #583: two cars with their own tables after the shared one
        let fast: Vec<f32> = caps.iter().map(|&c| if c == f32::MAX { c } else { c * 1.1 }).collect();
        let mut slow = vec![f32::MAX; 200];
        slow[10] = 30.0;
        let text = format(&l, &caps, &["a note".to_string()], &[(10, fast.clone()), (8, slow.clone())], None);
        let back = parse(&text, &l).expect("its own line");
        for k in 0..200 {
            if caps[k] == f32::MAX {
                assert_eq!(back[k], f32::MAX, "node {k}");
            } else {
                // km/h to one decimal
                assert!((back[k] - caps[k]).abs() < 0.02, "node {k}: {} for {}", back[k], caps[k]);
            }
        }
        // every car's own section, and none for a car without one
        let own = parse_car(&text, &l, 10).expect("car 10's own");
        assert!((0..200).all(|k| if fast[k] == f32::MAX { own[k] == f32::MAX } else { (own[k] - fast[k]).abs() < 0.02 }));
        let own = parse_car(&text, &l, 8).expect("car 8's own");
        assert!(own[10] == 30.0 && own.iter().filter(|&&c| c != f32::MAX).count() == 1);
        assert!(parse_car(&text, &l, 3).is_none());
        // another line (a node moved, a node more): not its table
        let mut moved = l.clone();
        moved.nodes[7].x += 0.5;
        assert!(parse(&text, &moved).is_none());
        assert!(parse(&text, &line(201)).is_none());
        assert!(parse_car(&text, &moved, 10).is_none());
        // no table at all
        assert!(parse("# not practised yet\n", &l).is_none());
        assert!(parse("nodes 200\nline 00000000\nfrom 3: 100.0\n", &l).is_none());
    }

    /// #592: the slip rows read back per section, a car without a section of its own gets the shared table's, and a
    /// table without them (practised before #592) or for another line has none.
    #[test]
    fn slip_rows_read_back_with_their_section() {
        let l = line(200);
        let caps = vec![40.0; 200];
        let mut shared = vec![0.5; 200];
        shared[20..40].fill(6.5);
        let mut own = vec![0.0; 200];
        own[100] = 3.0;
        let text = format(&l, &caps, &[], &[(10, caps.clone())], Some((&shared, &[own.clone()])));
        let back = parse_slip(&text, &l, None).expect("the shared slip");
        assert!((0..200).all(|k| back[k] == if (20..40).contains(&k) { 6.5 } else { 0.0 }), "under SLIP_ROW reads 0");
        let back = parse_slip(&text, &l, Some(10)).expect("car 10's own");
        assert!(back[100] == 3.0 && back.iter().filter(|&&a| a > 0.0).count() == 1);
        assert_eq!(parse_slip(&text, &l, Some(3)), parse_slip(&text, &l, None), "no section: the shared one's");
        // the caps read as before
        assert!(parse(&text, &l).is_some_and(|c| (c[30] - 40.0).abs() < 0.02));
        assert!(parse_slip(&format(&l, &caps, &[], &[], None), &l, None).is_none());
        assert!(parse_slip(&text, &line(201), None).is_none());
    }

    /// Phase 6: route tables read back: names, the line they are for, gains, the speeds node by node ("no cap" too).
    #[test]
    fn route_tables_read_back() {
        let tables = vec![
            RouteTable {
                name: "yard".into(),
                line: 0x1a2b_3c4d,
                gain: 0.781,
                caps: (300..340).map(|k| (k, 40.0 + k as f32 * 0.05)).chain([(400, f32::MAX), (401, 61.25)]).collect(),
                // #588: a car's own with rows, one with none (its own main table holds the whole route)
                cars: vec![OwnRoute { car: 11, gain: 1.204, caps: (305..330).map(|k| (k, 45.0 + k as f32 * 0.05)).chain([(402, f32::MAX)]).collect() }, OwnRoute { car: 8, gain: -0.5, caps: Vec::new() }],
            },
            RouteTable { name: "yard+side-road".into(), line: 7, gain: -0.25, caps: Vec::new(), cars: Vec::new() },
        ];
        let back = parse_routes(&format_routes(&tables, &["a note".to_string()]));
        assert_eq!(back.len(), 2);
        for (a, b) in tables.iter().zip(&back) {
            assert_eq!((&a.name, a.line, a.caps.len()), (&b.name, b.line, b.caps.len()));
            assert!((a.gain - b.gain).abs() < 1e-3);
            let same = |a: &[(usize, f32)], b: &[(usize, f32)]| {
                assert_eq!(a.len(), b.len());
                for (x, y) in a.iter().zip(b) {
                    assert!(x.0 == y.0 && (x.1 == y.1 || (x.1 - y.1).abs() < 0.02), "{x:?} read back as {y:?}");
                }
            };
            same(&a.caps, &b.caps);
            assert_eq!(a.cars.len(), b.cars.len());
            for (x, y) in a.cars.iter().zip(&b.cars) {
                assert!(x.car == y.car && (x.gain - y.gain).abs() < 1e-3);
                same(&x.caps, &y.caps);
            }
        }
        // nothing practised yet, a broken row: what was read before it stands
        assert!(parse_routes("# not practised yet\n").is_empty());
        assert_eq!(parse_routes("route a line 1 gain 0.5\nfrom 3: 100.0\nroute b line zz gain 1\nfrom 9: 50.0\n").len(), 1);
    }

    /// The shipped route tables are well formed, and belong to routes the track ships.
    #[test]
    fn the_shipped_route_tables_are_well_formed() {
        for track in 1..=8 {
            let Some(text) = shipped_routes(track) else {
                assert!(crate::routes::shipped(track).is_none(), "track {track}: routes without a table");
                continue;
            };
            let routes = crate::routes::shipped(track).expect("a table for routes the track ships");
            for t in parse_routes(text) {
                assert!(t.name.split('+').all(|part| routes.lines().any(|row| row.starts_with(&format!("route {part} from ")))), "track {track}: {}", t.name);
                assert!(t.caps.iter().all(|c| c.1 >= 5.0), "track {track}: {}", t.name);
                // #588: a car's own once per route, its speeds sane too
                let mut cars: Vec<u32> = Vec::new();
                for c in &t.cars {
                    assert!((1..=14).contains(&c.car) && !cars.contains(&c.car), "track {track}: {} car {}", t.name, c.car);
                    assert!(c.caps.iter().all(|x| x.1 >= 5.0), "track {track}: {} car {}", t.name, c.car);
                    cars.push(c.car);
                }
            }
            let rows = text.lines().map(|r| r.split('#').next().unwrap_or("").trim()).filter(|r| !r.is_empty());
            let parsed = parse_routes(text);
            assert_eq!(rows.clone().filter(|r| r.starts_with("route ")).count(), parsed.len(), "track {track}: a route row that does not parse");
            assert_eq!(rows.clone().filter(|r| r.starts_with("car ")).count(), parsed.iter().map(|t| t.cars.len()).sum::<usize>(), "track {track}: a car row that does not parse");
            assert!(rows.clone().all(|r| r.starts_with("route ") || r.starts_with("car ") || r.starts_with("from ")), "track {track}");
        }
    }

    #[test]
    fn the_shipped_tables_are_well_formed() {
        for track in 1..=8 {
            let text = shipped(track).expect("a table per shipped track");
            let mut runs = 0;
            let mut cars: Vec<u32> = Vec::new();
            for row in text.lines() {
                let row = row.split('#').next().unwrap_or("").trim();
                if let Some(v) = row.strip_prefix("car ") {
                    // #583: a car's own table, once per car model
                    let car: u32 = v.trim().parse().unwrap_or_else(|_| panic!("track {track}: {row}"));
                    assert!((1..=14).contains(&car) && !cars.contains(&car), "track {track}: {row}");
                    cars.push(car);
                } else if let Some(v) = row.strip_prefix("from ") {
                    let (at, speeds) = v.split_once(':').unwrap_or_else(|| panic!("track {track}: {row}"));
                    at.trim().parse::<usize>().unwrap_or_else(|_| panic!("track {track}: {row}"));
                    for s in speeds.split_whitespace() {
                        let kmh: f32 = s.parse().unwrap_or_else(|_| panic!("track {track}: {row}"));
                        assert!((18.0..=NO_CAP * 3.6 + 0.1).contains(&kmh), "track {track}: {kmh} km/h");
                    }
                    runs += 1;
                } else if let Some(v) = row.strip_prefix("slip from ") {
                    // #592: the lone car's slip angles (degrees, from `SLIP_ROW` on)
                    let (at, slips) = v.split_once(':').unwrap_or_else(|| panic!("track {track}: {row}"));
                    at.trim().parse::<usize>().unwrap_or_else(|_| panic!("track {track}: {row}"));
                    for s in slips.split_whitespace() {
                        let deg: f32 = s.parse().unwrap_or_else(|_| panic!("track {track}: {row}"));
                        assert!((SLIP_ROW..=90.0).contains(&deg), "track {track}: {deg} degrees");
                    }
                } else {
                    assert!(row.is_empty() || row.starts_with("nodes ") || row.starts_with("line "), "track {track}: {row}");
                }
            }
            assert!(runs == 0 || text.contains("\nline "), "track {track}: caps without a line checksum");
        }
        assert!(shipped(9).is_none());
    }

    /// #582: the bench sees where a car flies (needs the install, and Atlantika's table for its line).
    #[test]
    fn the_bench_sees_the_big_crest_of_atlantika() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let Some(caps) = bench(&root, 4, 10).unwrap().ai_caps().map(<[f32]>::to_vec) else { return };
        let mut notes = Notes::fresh(&root, 4).unwrap();
        notes.hold(&caps, &vec![0; caps.len()]).unwrap();
        let rep = drive(&root, 4, 10, &mut notes, 2, false).unwrap();
        assert_eq!((rep.laps, rep.air.len(), rep.speed.len()), (2, caps.len(), caps.len()));
        // the big crest (a second and more in the air from node 810 or so to 915 [O]) on both laps; the first
        // straight never
        assert!((830..900).all(|k| rep.air[k] == 2), "{:?}", &rep.air[800..930]);
        assert!((20..120).all(|k| rep.air[k] == 0), "{:?}", &rep.air[20..120]);
        assert!(rep.speed[850] > 50.0, "{}", rep.speed[850]);
    }

    /// #620: the ground under the racing line never steps more than `MAX_STEP` between two nodes on any track (the real
    /// road rises 0.28 m at most [O]); a cast that climbs onto what spans the road shows as a metre-high step (NeoCity
    /// nodes 2683-2720 at a 3 m probe window). Needs the install.
    #[test]
    fn the_ground_under_the_line_follows_the_road() {
        const MAX_STEP: f32 = 0.8;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        for track in 1..=8 {
            let Ok(race) = bench(&root, track, 10) else { continue };
            for (name, line) in [("racing line", &race.ai_line), ("file line", race.ai_file_line())] {
                let ground = race.ground_under(line);
                let worst = ground.windows(2).enumerate().map(|(k, w)| (k, (w[1] - w[0]).abs())).fold((0, 0.0f32), |a, b| if b.1 > a.1 { b } else { a });
                assert!(worst.1 <= MAX_STEP, "track {track} {name}: the ground steps {:.2} m at node {}", worst.1, worst.0);
            }
        }
    }
}
