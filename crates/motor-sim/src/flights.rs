//! RIVALS (#582; design, not RE): where the cars fly.
//!
//! A car in the air cannot turn: it flies straight and lands where its take-off pointed it. A racing line that bends
//! under a flight puts the car down beside its line, and practice answers by cutting the speed before the crest
//! [O: Atlantika node 320, a Hard Titan: 329 -> 271 km/h for a bend of 190 m that needs no braking; 45 flights a lap
//! over the eight tracks, the line turning 4-15 degrees under about 30 of them]. So the line has to run straight from
//! take-off to landing (`raceline::solved` weighs the bending there by `FLIGHT_WEIGHT`).
//!
//! Where that is cannot be worked out when a race loads: a flight's length goes with the speed, and the speed at a
//! take-off is whatever practice settled on there (124-312 km/h [O]). A speed guessed from the line's radii is off by
//! up to a factor of two at the very jumps and invents flights (505 m through a hairpin on NeoCity [O]). So the
//! practice bench writes down where its cars are in the air on held laps with the track's table (`practice::flights`,
//! `motorrace --flights`), one text file per track (`assets/ai/flights/trackN.txt`, embedded), and the line is solved
//! with it. A straighter line lets the cars take off faster and fly further, so the two are learned in turns: flights,
//! the tables again (`motorrace --practice`).
//!
//! Not every flight pays. Running the line straight over one moves the line's turning to before and after it: a gain
//! where the cars braked for the flight, a loss where they took it in their stride (a corner's exit under power, a
//! hop on a road with grass inside ai.dat's widths). So each zone is timed by practising its track with that zone
//! alone (`scripts/flights-prove.sh`) and only those that make the cars quicker stay in the file; the others are
//! kept as comments with what they cost [O: 21 of 42 gained alone, 18 are kept: re-notes/04 4.4.7].
//!
//! A file names the node count and the checksum of the ai.dat line it belongs to (as the routes files do: it must not
//! be keyed to the racing line it shapes) and is ignored for another. Node numbers are the racing line's: the file's
//! nodes under their own numbers, the nodes that fill the ring's closing step after them. A track without a file (a
//! mod's) keeps the plain line. Classic never reads any of this.

use crate::practice::checksum;
use motor_data::aidat::RacingLine;

/// A stretch the practising cars are in the air over: from the node their wheels leave the ground at to the node
/// they are back on it. `from > to` is a zone over the ring's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    pub from: usize,
    pub to: usize,
}

impl Zone {
    /// The zone's nodes in order, on a ring of `n` (none when it does not fit the ring).
    pub fn nodes(self, n: usize) -> impl Iterator<Item = usize> {
        let len = if self.from < n && self.to < n { (self.to + n - self.from) % n + 1 } else { 0 };
        (0..len).map(move |d| (self.from + d) % n)
    }
}

/// A node counts as flown over when at least one car in `VOTE_CARS` is in the air there on `VOTE_LAPS` of its laps
/// (the slow cars fly less far; one car's bounce is no flight).
const VOTE_CARS: usize = 4;
const VOTE_LAPS: f32 = 0.5;
/// Two flights with less ground than this between them (m) are one: nothing is steered in a fifth of a second.
const JOIN_M: f32 = 15.0;
/// A flight shorter than this (m) is a hop.
const MIN_M: f32 = 10.0;

/// The embedded flights of a shipped track.
pub fn shipped(track: u32) -> Option<&'static str> {
    Some(match track {
        1 => include_str!("../../../assets/ai/flights/track1.txt"),
        2 => include_str!("../../../assets/ai/flights/track2.txt"),
        3 => include_str!("../../../assets/ai/flights/track3.txt"),
        4 => include_str!("../../../assets/ai/flights/track4.txt"),
        5 => include_str!("../../../assets/ai/flights/track5.txt"),
        6 => include_str!("../../../assets/ai/flights/track6.txt"),
        7 => include_str!("../../../assets/ai/flights/track7.txt"),
        8 => include_str!("../../../assets/ai/flights/track8.txt"),
        _ => return None,
    })
}

/// The flights text a race of `track` goes by: the embedded file; or, for the bench (`motorrace --flights`,
/// `--practice`: flights and tables are learned in turns, and a zone is timed by practising with it alone),
/// `trackN.txt` in the folder the environment variable `MOTOR_FLIGHTS_DIR` names (no such file: no flights).
pub fn text(track: u32) -> Option<std::borrow::Cow<'static, str>> {
    match std::env::var_os("MOTOR_FLIGHTS_DIR") {
        Some(dir) => std::fs::read_to_string(std::path::Path::new(&dir).join(format!("track{track}.txt"))).ok().map(Into::into),
        None => shipped(track).map(Into::into),
    }
}

/// The flights of a track as text: `nodes N` and `line CHECKSUM` (hex) of the ai.dat line `file`, then one row
/// `flight FROM TO` per zone with its note (what the bench saw there) as a comment. `#` starts a comment.
pub fn format(file: &RacingLine, zones: &[(Zone, String)], notes: &[String]) -> String {
    let mut out = String::from("# Rivals flights (#582), written by `motorrace --flights`: where the practising cars are in the air, in nodes of the\n# racing line. The line runs straight over them (crates/motor-sim/src/flights.rs, raceline.rs). Do not edit by hand:\n# learn them again, then practise again (`motorrace --practice`, `--practice-routes`).\n");
    for note in notes {
        out.push_str(&format!("# {note}\n"));
    }
    out.push_str(&format!("nodes {}\nline {:08x}\n", file.nodes.len(), checksum(file)));
    for (z, note) in zones {
        out.push_str(&format!("flight {} {}{}\n", z.from, z.to, if note.is_empty() { String::new() } else { format!("  # {note}") }));
    }
    out
}

/// The flights in `text` for the ai.dat line `file`; `None` when the text is not for this line or is malformed.
pub fn parse(text: &str, file: &RacingLine) -> Option<Vec<Zone>> {
    let (mut nodes_ok, mut line_ok) = (false, false);
    let mut zones = Vec::new();
    for row in text.lines() {
        let row = row.split('#').next().unwrap_or("").trim();
        if row.is_empty() {
            continue;
        }
        if let Some(v) = row.strip_prefix("nodes ") {
            nodes_ok = v.trim().parse::<usize>().ok() == Some(file.nodes.len());
        } else if let Some(v) = row.strip_prefix("line ") {
            line_ok = u32::from_str_radix(v.trim(), 16).ok() == Some(checksum(file));
        } else {
            // `flight FROM TO`, and nothing else
            let mut it = row.strip_prefix("flight ")?.split_whitespace();
            let (from, to) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
            if it.next().is_some() {
                return None;
            }
            zones.push(Zone { from, to });
        }
    }
    (nodes_ok && line_ok).then_some(zones)
}

/// The metres from node `i` of `line` to the next (the ring's closing step after the last).
fn step_m(line: &RacingLine, i: usize) -> f32 {
    let (a, b) = (&line.nodes[i], &line.nodes[(i + 1) % line.nodes.len()]);
    (b.x - a.x).hypot(b.z - a.z)
}

/// The metres along `line` from the first node of `zone` to its last.
pub fn length_m(line: &RacingLine, zone: Zone) -> f32 {
    let n = line.nodes.len();
    zone.nodes(n).filter(|&i| i != zone.to).map(|i| step_m(line, i)).sum()
}

/// How far `line` turns from the first node of `zone` to its last (degrees, positive = to the right): what a car in
/// the air over it cannot follow.
pub fn turn_deg(line: &RacingLine, zone: Zone) -> f32 {
    let n = line.nodes.len();
    if zone.from >= n || zone.to >= n {
        return 0.0;
    }
    let (a, b) = (&line.nodes[zone.from].dir, &line.nodes[zone.to].dir);
    // (x right, z forward: `b` to the right of `a` is a right turn)
    (b[0] * a[2] - b[2] * a[0]).atan2(a[0] * b[0] + a[2] * b[2]).to_degrees()
}

/// The zones of what the bench saw on the racing line `line`: `air[c][i]` is the share of car `c`'s laps on which it
/// was in the air at node `i`. A node counts where enough cars fly on enough of their laps; flights with hardly any
/// ground between them are joined, hops dropped.
pub fn zones(line: &RacingLine, air: &[Vec<f32>]) -> Vec<Zone> {
    let n = line.nodes.len();
    let cars = air.iter().filter(|a| a.len() == n).count();
    if n < 8 || cars == 0 {
        return Vec::new();
    }
    let flown: Vec<bool> = (0..n).map(|i| air.iter().filter(|a| a.len() == n && a[i] >= VOTE_LAPS).count() * VOTE_CARS >= cars).collect();
    // start the walk on the ground so that no flight is split by the ring's end
    let Some(start) = (0..n).find(|&i| !flown[i]) else { return Vec::new() };
    let mut runs: Vec<Zone> = Vec::new();
    let mut d = 0;
    while d < n {
        let i = (start + d) % n;
        if !flown[i] {
            d += 1;
            continue;
        }
        let mut e = d;
        while e + 1 < n && flown[(start + e + 1) % n] {
            e += 1;
        }
        runs.push(Zone { from: i, to: (start + e) % n });
        d = e + 1;
    }
    // (the walk starts on the ground, so the runs are in order round the ring and the first never joins the last
    // through the start; a gap over the start is the last one's)
    let gap = |a: Zone, b: Zone| length_m(line, Zone { from: a.to, to: b.from });
    let mut joined: Vec<Zone> = Vec::new();
    for r in runs {
        match joined.last_mut() {
            Some(last) if gap(*last, r) < JOIN_M => last.to = r.to,
            _ => joined.push(r),
        }
    }
    if joined.len() > 1 && gap(joined[joined.len() - 1], joined[0]) < JOIN_M {
        let first = joined.remove(0);
        if let Some(last) = joined.last_mut() {
            last.to = first.to;
        }
    }
    joined.retain(|&z| length_m(line, z) >= MIN_M);
    joined.sort_by_key(|z| z.from);
    joined
}

#[cfg(test)]
mod tests {
    use super::*;
    use motor_data::aidat::Node;

    /// A circle of `n` nodes a metre apart.
    fn ring(n: usize) -> RacingLine {
        let r = n as f32 / std::f32::consts::TAU;
        let nodes = (0..n)
            .map(|i| {
                let t = i as f32 / r;
                Node { x: r * t.sin(), z: r * t.cos(), w_left: 6.0, w_right: 6.0, dir: [t.cos(), 0.0, -t.sin()], radius: r, corner: 0 }
            })
            .collect();
        RacingLine { nodes, corners: Vec::new() }
    }

    #[test]
    fn a_file_reads_back_and_belongs_to_its_line() {
        let file = ring(400);
        let zones = vec![(Zone { from: 30, to: 61 }, "31 m, 250 km/h".to_string()), (Zone { from: 390, to: 12 }, String::new())];
        let text = format(&file, &zones, &["track 9".to_string()]);
        assert_eq!(parse(&text, &file), Some(zones.iter().map(|z| z.0).collect()));
        // another ai.dat: not its flights
        let mut other = file.clone();
        other.nodes[7].x += 0.5;
        assert_eq!(parse(&text, &other), None);
        assert_eq!(parse(&text, &ring(401)), None);
        // a file with no flight is a file all the same; a broken row is not
        assert_eq!(parse(&format(&file, &[], &[]), &file), Some(Vec::new()));
        assert_eq!(parse(&text.replace("flight 30 61", "flight 30"), &file), None);
        assert_eq!(parse(&text.replace("flight 30 61", "flights 30 61"), &file), None);
    }

    #[test]
    fn a_zone_knows_its_nodes_length_and_turn() {
        let line = ring(400);
        let z = Zone { from: 390, to: 9 };
        assert_eq!(z.nodes(400).collect::<Vec<_>>(), (390..400).chain(0..10).collect::<Vec<_>>());
        assert_eq!(Zone { from: 5, to: 400 }.nodes(400).count(), 0);
        assert!((length_m(&line, z) - 19.0).abs() < 0.1, "{}", length_m(&line, z));
        // 19 m of a circle of 400 m round: 17.1 degrees, to the right (x right, z forward, clockwise from above)
        assert!((turn_deg(&line, z) - 17.1).abs() < 0.2, "{}", turn_deg(&line, z));
    }

    #[test]
    fn enough_cars_on_enough_laps_make_a_zone() {
        let line = ring(400);
        let car = |spans: &[(usize, usize, f32)]| -> Vec<f32> {
            let mut a = vec![0.0; 400];
            for &(from, to, share) in spans {
                for i in (Zone { from, to }).nodes(400) {
                    a[i] = share;
                }
            }
            a
        };
        // four cars: one flies 100..140 every lap and the others not at all (one in four: a zone); all hop 200..205
        // (too short); two fly 300..320 and 328..350 (8 m of ground between: one zone); one flies 60..90 on a third
        // of its laps (not enough); two fly over the ring's end
        let air = vec![
            car(&[(100, 140, 1.0), (200, 205, 1.0), (300, 320, 1.0), (328, 350, 0.6), (60, 90, 0.3), (395, 20, 1.0)]),
            car(&[(200, 205, 1.0), (300, 320, 0.5), (328, 350, 1.0), (397, 15, 1.0)]),
            car(&[(200, 205, 1.0)]),
            car(&[(200, 205, 1.0)]),
        ];
        assert_eq!(zones(&line, &air), vec![Zone { from: 100, to: 140 }, Zone { from: 300, to: 350 }, Zone { from: 395, to: 20 }]);
        // eight cars and still the one: no zone at 100
        let mut more = air.clone();
        more.extend((0..4).map(|_| vec![0.0; 400]));
        assert!(!zones(&line, &more).contains(&Zone { from: 100, to: 140 }));
        // a car's notes for another line are left out; nothing at all is no zone
        assert_eq!(zones(&line, &[vec![1.0; 12]]), Vec::new());
        assert_eq!(zones(&line, &[vec![1.0; 400]]), Vec::new());
    }
}
