//! RIVALS (#577 phase 6; design, not RE): alternative routes, learned from a player's recordings.
//!
//! ai.dat knows one road: a line and the width either side of it. A player knows more: on Atlantika a cut across the
//! grass inside an S-bend and a paved emergency lane behind a grass island, on RuhrStadt a concrete yard and a side
//! road [O: the recordings `ai-test.MDE`, `ai-test-2.MDE`, where the recorder leaves ai.dat's road by 16-59 m at the
//! same places every lap]. A **route** is such a place as ai.dat would have described it had its authors meant it as
//! road: for a run of the file's nodes, other positions, widths and slopes (the same node count, so every node number
//! means the same place along the lap on either way round).
//!
//! - `extract` finds the places in a recording (the car's centre past the road's edge on two laps or more), takes the
//!   path of the quickest pass, and probes the ground either side of it for the corridor: out to a wall, a drop, a
//!   step, or where paving ends. `format` / `parse` keep the routes of a track as text (`assets/ai/routes/trackN.txt`,
//!   embedded; a file names the node count and checksum of the ai.dat it was made for).
//! - `splice` puts a route into the file's line; `raceline::route_line` makes the racing line of that, which is the
//!   main racing line everywhere but round the route (`differing`). A Rivals race builds one such line per route
//!   (`Race::set_ai_style`) and each driver chooses at the approach which one it follows (`GameAi`).
//! - Practice (`practice`, `motorrace --practice-routes`) learns the speeds of each route's line and times it against
//!   the main line; a route that is not quicker is not driven.
//!
//! Classic never reads any of this.

use crate::practice::checksum;
use crate::World;
use glam::Vec3;
use motor_data::aidat::{Node, RacingLine};

motor_tune::tunable! {
    /// Rivals: 1 = the drivers know the track's alternative routes, 0 = everybody stays on the one line [design choice].
    /// range: 0..1
    /// applies: restart
    /// area: AI/Rivals
    pub ROUTES: f32 = 1.0;
}

/// One node of a route: what replaces the file's node of the same number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteNode {
    pub x: f32,
    pub z: f32,
    pub w_left: f32,
    pub w_right: f32,
    /// the ground's slope along the route (rise over run)
    pub slope: f32,
    /// grass, gravel or rock under the node (a tyre effect of 2 or 3): practice does not count wheels on it as a fault
    pub soft: bool,
}

/// An alternative route: `nodes` replace the file's nodes from `from` on.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub name: String,
    pub from: usize,
    pub nodes: Vec<RouteNode>,
}

impl Route {
    /// The file's nodes the route replaces.
    pub fn range(&self) -> std::ops::Range<usize> {
        self.from..self.from + self.nodes.len()
    }
}

/// The embedded routes of a shipped track (`None`: the track has none).
pub fn shipped(track: u32) -> Option<&'static str> {
    Some(match track {
        1 => include_str!("../../../assets/ai/routes/track1.txt"),
        4 => include_str!("../../../assets/ai/routes/track4.txt"),
        // OkkunSpeedway's gravel cut: since the paved line (#587) no car gains the 0.4 s it needs, so nobody takes it.
        // The pile-up past its end (node ~1694) was not the route's: traffic puts cars on the barrier there (#589, #590)
        5 => include_str!("../../../assets/ai/routes/track5.txt"),
        7 => include_str!("../../../assets/ai/routes/track7.txt"),
        _ => return None,
    })
}

/// The routes of a track as text: `nodes N` and `line CHECKSUM` (hex) of the ai.dat line they belong to, then per
/// route `route NAME from NODE` and one row per node: `x z left right slope road|soft`. `#` starts a comment.
pub fn format(file: &RacingLine, routes: &[Route], notes: &[String]) -> String {
    let mut out = String::from("# Rivals routes (#577 phase 6), written by `motorrace --route-from`: places where a recorded player leaves the road\n# ai.dat knows, as nodes that replace the file's (crates/motor-sim/src/routes.rs). Practise them afterwards\n# (`motorrace --practice-routes`).\n");
    for note in notes {
        out.push_str(&format!("# {note}\n"));
    }
    out.push_str(&format!("nodes {}\nline {:08x}\n", file.nodes.len(), checksum(file)));
    for r in routes {
        out.push_str(&format!("route {} from {}\n", r.name, r.from));
        for q in &r.nodes {
            out.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.4} {}\n", q.x, q.z, q.w_left, q.w_right, q.slope, if q.soft { "soft" } else { "road" }));
        }
    }
    out
}

/// The routes in `text` for the ai.dat line `file`, or `None` when the text is not for this line or is malformed.
pub fn parse(text: &str, file: &RacingLine) -> Option<Vec<Route>> {
    let n = file.nodes.len();
    let (mut nodes_ok, mut line_ok) = (false, false);
    let mut routes: Vec<Route> = Vec::new();
    for row in text.lines() {
        let row = row.split('#').next().unwrap_or("").trim();
        if row.is_empty() {
            continue;
        }
        if let Some(v) = row.strip_prefix("nodes ") {
            nodes_ok = v.trim().parse::<usize>().ok() == Some(n);
        } else if let Some(v) = row.strip_prefix("line ") {
            line_ok = u32::from_str_radix(v.trim(), 16).ok() == Some(checksum(file));
        } else if let Some(v) = row.strip_prefix("route ") {
            let mut it = v.split_whitespace();
            let (name, from) = (it.next()?, it.next()?);
            if from != "from" {
                return None;
            }
            routes.push(Route { name: name.to_string(), from: it.next()?.parse().ok()?, nodes: Vec::new() });
        } else {
            let f: Vec<&str> = row.split_whitespace().collect();
            let [x, z, wl, wr, slope, kind] = f[..] else { return None };
            let soft = match kind {
                "soft" => true,
                "road" => false,
                _ => return None,
            };
            routes.last_mut()?.nodes.push(RouteNode { x: x.parse().ok()?, z: z.parse().ok()?, w_left: wl.parse().ok()?, w_right: wr.parse().ok()?, slope: slope.parse().ok()?, soft });
        }
    }
    // a route lies inside the ring, clear of its ends, and no two share a node
    let ok = routes.iter().all(|r| !r.nodes.is_empty() && r.from >= 1 && r.from + r.nodes.len() < n);
    let mut spans: Vec<_> = routes.iter().map(Route::range).collect();
    spans.sort_by_key(|s| s.start);
    let apart = spans.windows(2).all(|w| w[0].end <= w[1].start);
    (nodes_ok && line_ok && ok && apart).then_some(routes)
}

/// The file's line with `route` in place of the nodes it replaces: their positions, widths and slopes, and directions
/// along the new path. Radii and sections stay the file's (the racing line makes its own).
pub fn splice(file: &RacingLine, route: &Route) -> RacingLine {
    let mut line = file.clone();
    let n = line.nodes.len();
    // (a node a chain carries over from the file as it is keeps the file's direction too)
    let mut moved = vec![false; route.nodes.len()];
    for (k, q) in route.nodes.iter().enumerate() {
        if let Some(node) = line.nodes.get_mut(route.from + k) {
            moved[k] = (node.x, node.z, node.w_left, node.w_right) != (q.x, q.z, q.w_left, q.w_right);
            (node.x, node.z, node.w_left, node.w_right) = (q.x, q.z, q.w_left, q.w_right);
        }
    }
    for (k, q) in route.nodes.iter().enumerate() {
        let i = route.from + k;
        if i == 0 || i + 1 >= n || !moved[k] {
            continue;
        }
        let (a, b) = (&line.nodes[i - 1], &line.nodes[i + 1]);
        let (tx, tz) = (b.x - a.x, b.z - a.z);
        let l = tx.hypot(tz).max(1e-6);
        // a unit vector: the ground part `g`, the slope's rise `slope x g`
        let g = 1.0 / (1.0 + q.slope * q.slope).sqrt();
        line.nodes[i].dir = [tx / l * g, q.slope * g, tz / l * g];
    }
    line
}

/// Routes closer together than this (nodes from the end of one to the start of the next) are also known as one way
/// through (`chain`): a car that takes the first is still on its line when the approach of the next begins.
pub const CHAIN_GAP: usize = 400;

/// Several routes in a row as one: their nodes, and the file's own nodes between them. `parts` in lap order, no two
/// sharing a node.
pub fn chain(file: &RacingLine, parts: &[&Route]) -> Option<Route> {
    let (first, last) = (parts.first()?, parts.last()?);
    let mut nodes = Vec::with_capacity(last.range().end.saturating_sub(first.from));
    let mut at = first.from;
    for r in parts {
        if r.from < at {
            return None;
        }
        nodes.extend(file.nodes.get(at..r.from)?.iter().map(|q| RouteNode { x: q.x, z: q.z, w_left: q.w_left, w_right: q.w_right, slope: q.dir[1] / q.dir[0].hypot(q.dir[2]).max(1e-6), soft: false }));
        nodes.extend_from_slice(&r.nodes);
        at = r.range().end;
    }
    Some(Route { name: parts.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join("+"), from: first.from, nodes })
}

/// The first and last node at which two lines of one node count differ (position, widths, direction or radius), `None`
/// when they are the same line or do not fit. Section numbers are not compared: they only count runs from node 0.
pub fn differing(main: &RacingLine, other: &RacingLine) -> Option<(usize, usize)> {
    if main.nodes.len() != other.nodes.len() {
        return None;
    }
    let same = |a: &Node, b: &Node| a.x == b.x && a.z == b.z && a.w_left == b.w_left && a.w_right == b.w_right && a.dir == b.dir && a.radius == b.radius;
    let first = main.nodes.iter().zip(&other.nodes).position(|(a, b)| !same(a, b))?;
    let last = main.nodes.iter().zip(&other.nodes).rposition(|(a, b)| !same(a, b))?;
    Some((first, last))
}

// ---- extraction from a recording

/// A recorded car's place at one moment.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub ms: u32,
    pub pos: [f32; 3],
}

/// Something solid that stands in the scene (a cone, a board), as its box on the ground: the centre and the half
/// extents along its own two ground axes (world x, z). A route's corridor ends at it; `extract` reports a route that
/// runs through one.
#[derive(Debug, Clone, Copy)]
pub struct Solid {
    pub centre: [f32; 2],
    pub half_x: [f32; 2],
    pub half_z: [f32; 2],
    /// kg
    pub mass: f32,
}

impl Solid {
    /// Points along the box's outline, at most `SOLID_STEP` apart, and its centre.
    fn outline(&self) -> Vec<[f32; 2]> {
        let c = |sx: f32, sz: f32| [self.centre[0] + self.half_x[0] * sx + self.half_z[0] * sz, self.centre[1] + self.half_x[1] * sx + self.half_z[1] * sz];
        let corners = [c(-1.0, -1.0), c(1.0, -1.0), c(1.0, 1.0), c(-1.0, 1.0)];
        let mut out = vec![self.centre];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let steps = ((b[0] - a[0]).hypot(b[1] - a[1]) / SOLID_STEP).ceil().max(1.0) as usize;
            out.extend((0..steps).map(|j| {
                let t = j as f32 / steps as f32;
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            }));
        }
        out
    }
}

/// How `extract` reads a recording.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    /// the car's centre this far past the road's edge (m) is off the road, ...
    pub over: f32,
    /// ... and a place counts when it gets this far past it, ...
    pub min_excess: f32,
    /// ... on this many laps, ...
    pub min_laps: usize,
    /// ... at this speed or more (km/h: a crash or a recovery is no route).
    pub min_kmh: f32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { over: 1.5, min_excess: 6.0, min_laps: 2, min_kmh: 100.0 }
    }
}

/// A route found in a recording, with what the tool prints about it.
#[derive(Debug, Clone)]
pub struct Found {
    pub route: Route,
    /// the laps (1-based) the recorder left the road here, and the one whose path was taken
    pub laps: Vec<u32>,
    pub lap: u32,
    /// how far past the road's edge the path gets (m), its length (m) and the speed of the pass (km/h)
    pub excess: f32,
    pub length: f32,
    pub kmh: f32,
    /// nodes on soft ground
    pub soft: usize,
    /// the narrowest the corridor gets (m, both sides added)
    pub narrowest: f32,
    /// solid objects within a car's half width of the path: light ones (a cone: the recorder drove through it) and
    /// heavy ones (over `HEAVY` kg)
    pub solids: usize,
    pub heavy: usize,
}

/// The file's nodes a route starts before the place the recorder leaves the road, and ends after it comes back.
const LEAD: usize = 60;
/// Over this many nodes at either end the route's nodes move from the file's to the recorded path.
const RAMP: usize = 40;
/// The corridor probe: the step across the ground (m), how far it goes on paving and on soft ground, the rise or fall
/// in one step that ends the way, how high above the ground a wall is looked for.
const PROBE_STEP: f32 = 0.25;
const PROBE_PAVED: f32 = 10.0;
const PROBE_SOFT: f32 = 3.5;
/// A station within this many nodes of one on soft ground counts as leaving or joining the road.
const SOFT_NEAR: usize = 25;
const PROBE_LEVEL: f32 = 0.35;
const PROBE_WALL: f32 = 0.5;
/// The corridor is also walked along, every this far (m) out from the path.
const ALONG_STEP: f32 = 0.5;
/// How fast a corridor closes in ahead of a narrow place (m sideways per m along the path): what a car changing lanes
/// at 4 m/s covers at 180 km/h.
const TAPER: f32 = 0.08;
/// No corridor side is narrower than this (m): the recorded car got through.
const MIN_SIDE: f32 = 1.2;
/// The recorded path is resampled this fine (m) and smoothed over this many of those steps either side.
const DENSE: f32 = 0.5;
const SMOOTH: usize = 4;
/// A car's half width (m), for the solids on the path.
const CAR_HALF: f32 = 1.05;
/// A solid's outline is sampled this fine (m); it narrows the corridor of the stations within `SOLID_SLAB` of it along
/// the path, to this far (m) short of it.
const SOLID_STEP: f32 = 0.4;
const SOLID_SLAB: f32 = 1.0;
const SOLID_CLEAR: f32 = 0.1;
/// A heavy solid this close to the path's centre (m) is driven through, not past.
const SOLID_THROUGH: f32 = 0.3;
/// A solid heavier than this (kg) on the path is not something to drive through.
pub const HEAVY: f32 = 10.0;

fn soft_ground(world: &World, material: usize) -> bool {
    world.materials.get(material).is_some_and(crate::world::Material::soft)
}

/// The ground under `(x, z)` near the height `y`: its height and whether it is soft.
fn ground(world: &World, x: f32, y: f32, z: f32) -> Option<(f32, bool)> {
    let top = Vec3::new(x, y + 1.5, z);
    let h = world.raycast(top, top - Vec3::Y * 8.0)?;
    (h.normal.y >= 0.5).then(|| (h.point.y, soft_ground(world, h.material)))
}

/// How far the drivable ground reaches from `(x, y, z)` towards `(nx, nz)` (a unit vector): to a wall, a drop or a step,
/// over no more than `soft` metres of soft ground (0: where the paving ends) and `PROBE_PAVED` metres in all.
fn reach(world: &World, x: f32, y: f32, z: f32, nx: f32, nz: f32, soft: f32) -> f32 {
    let max = PROBE_PAVED;
    let (mut at, mut py, mut on_soft) = (0.0f32, y, 0.0f32);
    while at < max {
        let d = at + PROBE_STEP;
        let (a, b) = (Vec3::new(x + nx * at, py + PROBE_WALL, z + nz * at), Vec3::new(x + nx * d, py + PROBE_WALL, z + nz * d));
        if let Some(h) = world.raycast(a, b) {
            return at + PROBE_STEP * h.t;
        }
        let top = Vec3::new(b.x, py + 0.8, b.z);
        let Some(h) = world.raycast(top, top - Vec3::Y * 1.6) else { return at };
        if soft_ground(world, h.material) {
            on_soft += PROBE_STEP;
        }
        if h.normal.y < 0.6 || (h.point.y - py).abs() > PROBE_LEVEL || on_soft > soft {
            return at;
        }
        (at, py) = (d, h.point.y);
    }
    max
}

/// The places where the recorder of `run` (one car's samples in order, a whole race) leaves the road of `file` (ai.dat's
/// line) and comes back, as routes: see the module's notes. `world` is the track's collision world, `solids` the scene's
/// rigid bodies.
pub fn extract(file: &RacingLine, world: &World, solids: &[Solid], run: &[Sample], rules: &Rules) -> Vec<Found> {
    let n = file.nodes.len();
    if n < 4 * (LEAD + RAMP) || run.len() < 8 {
        return Vec::new();
    }
    let d2 = |i: usize, p: [f32; 3]| (file.nodes[i % n].x - p[0]).powi(2) + (file.nodes[i % n].z - p[2]).powi(2);
    let frame = |i: usize| {
        let q = &file.nodes[i];
        let g = q.dir[0].hypot(q.dir[2]).max(1e-6);
        (q.dir[0] / g, q.dir[2] / g)
    };
    // every sample's node, lap and how far its centre is past the road's edge
    let mut node = (0..n).min_by(|&a, &b| d2(a, run[0].pos).total_cmp(&d2(b, run[0].pos))).unwrap_or(0);
    let mut lap = 1u32;
    let mut at: Vec<(usize, u32, f32)> = Vec::with_capacity(run.len());
    for s in run {
        let old = node;
        for _ in 0..n {
            let here = d2(node, s.pos);
            if d2(node + 1, s.pos) < here {
                node = (node + 1) % n;
            } else if d2(node + n - 1, s.pos) < here {
                node = (node + n - 1) % n;
            } else {
                break;
            }
        }
        if node < old && old - node > n / 2 {
            lap += 1;
        }
        let q = &file.nodes[node];
        let (dx, dz) = frame(node);
        let off = (s.pos[0] - q.x) * dz - (s.pos[2] - q.z) * dx;
        at.push((node, lap, (off - q.w_right).max(-off - q.w_left)));
    }
    // the stretches off the road: (first sample, last sample)
    let mut stretches: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for (k, a) in at.iter().enumerate() {
        if a.2 > rules.over {
            open = Some((open.map_or(k, |o| o.0), k));
        } else if let Some(o) = open.filter(|o| k - o.1 > 2) {
            stretches.push(o);
            open = None;
        }
    }
    stretches.extend(open);
    let path_m = |a: usize, b: usize| (a..b).map(|k| (run[k + 1].pos[0] - run[k].pos[0]).hypot(run[k + 1].pos[2] - run[k].pos[2])).sum::<f32>();
    let kmh = |a: usize, b: usize| path_m(a, b) / ((run[b].ms.saturating_sub(run[a].ms)).max(1) as f32 / 1000.0) * 3.6;
    stretches.retain(|&(a, b)| {
        let excess = at[a..=b].iter().map(|x| x.2).fold(0.0, f32::max);
        // within one lap, not over the ring's end, long enough to be a way through
        b > a + 2 && at[a].1 == at[b].1 && at[a].0 < at[b].0 && excess >= rules.min_excess && kmh(a, b) >= rules.min_kmh
    });
    // the same place on several laps: stretches whose node spans overlap
    stretches.sort_by_key(|&(a, _)| at[a].0);
    let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut end = 0usize;
    for s in stretches {
        match groups.last_mut() {
            Some(g) if at[s.0].0 <= end => g.push(s),
            _ => groups.push(vec![s]),
        }
        end = end.max(at[s.1].0);
    }
    let outlines: Vec<Vec<[f32; 2]>> = solids.iter().map(Solid::outline).collect();
    let mut found = Vec::new();
    for g in groups {
        let mut laps: Vec<u32> = g.iter().map(|s| at[s.0].1).collect();
        laps.sort_unstable();
        laps.dedup();
        if laps.len() < rules.min_laps {
            continue;
        }
        if at[g[0].0].0 < LEAD + 8 {
            continue;
        }
        // the quickest pass that does not run through something heavy (a board the recorder knocked away on an earlier
        // lap still stands there when a race starts); with none, the quickest, and the caller is told
        let mut passes = g.clone();
        passes.sort_by(|x, y| kmh(y.0, y.1).total_cmp(&kmh(x.0, x.1)));
        let mut best: Option<Found> = None;
        for &(a, b) in &passes {
            let (first, last) = (at[a].0, at[b].0);
            if first < LEAD + 8 || last + LEAD + 8 >= n {
                continue;
            }
            let (from, to) = (first - LEAD, last + LEAD);
            let Some((route, hit)) = build(file, world, solids, &outlines, run, &at, (a, b), from, to) else { continue };
            let inner = &route.nodes[RAMP.min(route.nodes.len() / 2)..route.nodes.len() - RAMP.min(route.nodes.len() / 2)];
            let f = Found {
                laps: laps.clone(),
                lap: at[a].1,
                excess: at[a..=b].iter().map(|x| x.2).fold(0.0, f32::max),
                length: path_m(a, b),
                kmh: kmh(a, b),
                soft: route.nodes.iter().filter(|q| q.soft).count(),
                narrowest: inner.iter().map(|q| q.w_left + q.w_right).fold(f32::MAX, f32::min),
                solids: hit.iter().filter(|&&k| solids[k].mass <= HEAVY).count(),
                heavy: hit.iter().filter(|&&k| solids[k].mass > HEAVY).count(),
                route: Route { name: format!("route-{from}"), ..route },
            };
            let clean = f.heavy == 0;
            if clean || best.is_none() {
                best = Some(f);
            }
            if clean {
                break;
            }
        }
        found.extend(best);
    }
    found
}

/// The route over the file's nodes `from..=to` along the recorded pass `pass` (first and last sample off the road), and
/// the solids (indices into `outlines`) the path runs through.
#[allow(clippy::too_many_arguments)]
fn build(file: &RacingLine, world: &World, solids: &[Solid], outlines: &[Vec<[f32; 2]>], run: &[Sample], at: &[(usize, u32, f32)], pass: (usize, usize), from: usize, to: usize) -> Option<(Route, Vec<usize>)> {
    // the pass with a run-up and a run-out: the samples tracked on the nodes a little beyond the route's ends
    let lap = at[pass.0].1;
    let mut a = pass.0;
    while a > 0 && at[a - 1].1 == lap && at[a - 1].0 + 25 >= from && at[a - 1].0 <= at[a].0 {
        a -= 1;
    }
    let mut b = pass.1;
    while b + 1 < run.len() && at[b + 1].1 == lap && at[b + 1].0 <= to + 25 && at[b + 1].0 >= at[b].0 {
        b += 1;
    }
    let pts: Vec<[f32; 3]> = run[a..=b].iter().map(|s| s.pos).collect();
    if pts.len() < 6 {
        return None;
    }
    // a smooth dense path through the samples (Catmull-Rom, then a moving average)
    let cr = |p0: f32, p1: f32, p2: f32, p3: f32, t: f32| 0.5 * ((2.0 * p1) + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t);
    let mut dense: Vec<[f32; 3]> = Vec::new();
    for k in 0..pts.len() - 1 {
        let (p0, p1, p2, p3) = (pts[k.saturating_sub(1)], pts[k], pts[k + 1], pts[(k + 2).min(pts.len() - 1)]);
        let steps = ((p2[0] - p1[0]).hypot(p2[2] - p1[2]) / DENSE).ceil().max(1.0) as usize;
        for j in 0..steps {
            let t = j as f32 / steps as f32;
            dense.push([cr(p0[0], p1[0], p2[0], p3[0], t), cr(p0[1], p1[1], p2[1], p3[1], t), cr(p0[2], p1[2], p2[2], p3[2], t)]);
        }
    }
    dense.push(pts[pts.len() - 1]);
    let m = dense.len();
    let smooth: Vec<[f32; 3]> = (0..m)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(SMOOTH), (i + SMOOTH).min(m - 1));
            // (the same reach either side, so the ends stay where they are)
            let r = (i - lo).min(hi - i);
            let mut s = [0.0f32; 3];
            for q in &dense[i - r..=i + r] {
                s = [s[0] + q[0], s[1] + q[1], s[2] + q[2]];
            }
            let c = (2 * r + 1) as f32;
            [s[0] / c, s[1] / c, s[2] / c]
        })
        .collect();
    let mut len = vec![0.0f32; m];
    for i in 1..m {
        len[i] = len[i - 1] + (smooth[i][0] - smooth[i - 1][0]).hypot(smooth[i][2] - smooth[i - 1][2]);
    }
    let point = |s: f32| -> [f32; 3] {
        let i = len.partition_point(|&l| l <= s).clamp(1, m - 1);
        let t = ((s - len[i - 1]) / (len[i] - len[i - 1]).max(1e-6)).clamp(0.0, 1.0);
        let (p, q) = (smooth[i - 1], smooth[i]);
        [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t]
    };
    // where the path crosses the cross-sections of the route's first and last node
    let dirs = |i: usize| {
        let q = &file.nodes[i];
        let g = q.dir[0].hypot(q.dir[2]).max(1e-6);
        (q.dir[0] / g, q.dir[2] / g)
    };
    let crossing = |i: usize| -> Option<f32> {
        let (q, (dx, dz)) = (&file.nodes[i], dirs(i));
        (0..m).filter(|&k| (smooth[k][0] - q.x).hypot(smooth[k][2] - q.z) < 40.0).min_by(|&x, &y| ((smooth[x][0] - q.x) * dx + (smooth[x][2] - q.z) * dz).abs().total_cmp(&((smooth[y][0] - q.x) * dx + (smooth[y][2] - q.z) * dz).abs())).map(|k| len[k])
    };
    let (s0, s1) = (crossing(from)?, crossing(to)?);
    if s1 - s0 < 10.0 {
        return None;
    }
    // the file's own spacing along the route's nodes, kept in proportion
    let count = to - from + 1;
    let mut arc = vec![0.0f32; count];
    for k in 1..count {
        let (p, q) = (&file.nodes[from + k - 1], &file.nodes[from + k]);
        arc[k] = arc[k - 1] + (q.x - p.x).hypot(q.z - p.z);
    }
    let total = arc[count - 1].max(1e-3);
    let smoothstep = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // the recorded path's stations with their corridor
    struct Station {
        p: [f32; 3],
        /// the unit normal to the right, and how far the corridor reaches to the left and to the right
        n: [f32; 2],
        wl: f32,
        wr: f32,
    }
    let mut stations = Vec::with_capacity(count);
    let mut hit: Vec<usize> = Vec::new();
    let under: Vec<([f32; 3], f32, bool)> = (0..count)
        .map(|k| {
            let p = point(s0 + (s1 - s0) * arc[k] / total);
            let (y, soft) = ground(world, p[0], p[1], p[2]).unwrap_or((p[1], false));
            (p, y, soft)
        })
        .collect();
    for k in 0..count {
        let s = s0 + (s1 - s0) * arc[k] / total;
        let (p, ahead, behind) = (under[k].0, point(s + 1.0), point(s - 1.0));
        let (tx, tz) = (ahead[0] - behind[0], ahead[2] - behind[2]);
        let l = tx.hypot(tz).max(1e-6);
        // the normal to the right of the direction (dx, dz) is (dz, -dx)
        let (nx, nz) = (tz / l, -tx / l);
        let y = under[k].1;
        // where the path is on soft ground, or about to be or just was (it leaves the road here: the verge is part of
        // the way), the corridor takes in `PROBE_SOFT` of soft ground; elsewhere it ends with the paving
        let near_soft = under[k.saturating_sub(SOFT_NEAR)..=(k + SOFT_NEAR).min(count - 1)].iter().any(|u| u.2);
        let budget = if near_soft { PROBE_SOFT } else { 0.0 };
        let (wl, wr) = (reach(world, p[0], y, p[2], -nx, -nz, budget), reach(world, p[0], y, p[2], nx, nz, budget));
        // the scene's solids beside the station end the corridor. One within a car's half width of the path: a light
        // one (a cone) the recorder drove through, and so will the drivers; a heavy one (a board) the recorder
        // brushed past or had knocked away before: it ends the corridor all the same, and the line keeps its margin
        // from it on the other side. Only a heavy one right on the path counts as driven through
        let (mut wl, mut wr) = (wl.max(MIN_SIDE), wr.max(MIN_SIDE));
        for (i, outline) in outlines.iter().enumerate() {
            let heavy = solids[i].mass > HEAVY;
            let mut on_path = false;
            for q in outline {
                let (ox, oz) = (q[0] - p[0], q[1] - p[2]);
                let (along, side) = ((ox * tx + oz * tz) / l, ox * nx + oz * nz);
                if along.abs() > SOLID_SLAB {
                    continue;
                }
                if side.abs() < if heavy { SOLID_THROUGH } else { CAR_HALF } {
                    on_path = true;
                } else if side > 0.0 {
                    wr = wr.min((side - SOLID_CLEAR).max(SOLID_THROUGH));
                } else {
                    wl = wl.min((-side - SOLID_CLEAR).max(SOLID_THROUGH));
                }
            }
            if on_path && !hit.contains(&i) {
                hit.push(i);
                if std::env::var_os("MOTOR_ROUTE_LOG").is_some() {
                    let near = outline.iter().map(|q| (q[0] - p[0]).hypot(q[1] - p[2])).fold(f32::MAX, f32::min);
                    eprintln!("  route {from}: lap {lap} runs through solid {i} at node {} (station {:.1} {:.1}, the solid's outline {near:.2} m from it, centre {:.1} {:.1})", from + k, p[0], p[2], outline[0][0], outline[0][1]);
                }
            }
        }
        stations.push(Station { p: [p[0], y, p[2]], n: [nx, nz], wl, wr });
    }
    // the probes across the path are a station apart: something thinner than that (a post, the end of a wall) can
    // stand between two of them. So the corridor is walked along as well: from every station to the next, side by
    // side every `ALONG_STEP` out from the path; where the way is shut, the corridor of both ends there
    for k in 0..count - 1 {
        for side in [-1.0f32, 1.0] {
            let width = |s: &Station| if side < 0.0 { s.wl } else { s.wr };
            let mut u = ALONG_STEP;
            while u <= width(&stations[k]).min(width(&stations[k + 1])) {
                let (a, b) = (&stations[k], &stations[k + 1]);
                let from = Vec3::new(a.p[0] + a.n[0] * u * side, a.p[1] + PROBE_WALL, a.p[2] + a.n[1] * u * side);
                let to = Vec3::new(b.p[0] + b.n[0] * u * side, b.p[1] + PROBE_WALL, b.p[2] + b.n[1] * u * side);
                if world.raycast(from, to).is_some() {
                    let w = (u - ALONG_STEP * 0.5).max(MIN_SIDE.min(u));
                    for s in &mut stations[k..=k + 1] {
                        if side < 0.0 {
                            s.wl = s.wl.min(w);
                        } else {
                            s.wr = s.wr.min(w);
                        }
                    }
                    break;
                }
                u += ALONG_STEP;
            }
        }
    }
    // a corridor that narrows does so gradually: before the end of a wall that stands into it, it closes in at `TAPER`
    // (a car in a lane out there has to get across in time; the drivers read the road a second ahead at the most)
    for k in (0..count - 1).rev() {
        let d = (stations[k + 1].p[0] - stations[k].p[0]).hypot(stations[k + 1].p[2] - stations[k].p[2]);
        let (wl, wr) = (stations[k + 1].wl + d * TAPER, stations[k + 1].wr + d * TAPER);
        stations[k].wl = stations[k].wl.min(wl);
        stations[k].wr = stations[k].wr.min(wr);
    }
    // from the file's nodes to the stations over a ramp at either end: the centre and both edges
    let mix = |a: f32, b: f32, w: f32| a + (b - a) * w;
    let mut centre: Vec<[f32; 2]> = Vec::with_capacity(count);
    let mut edges: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(count);
    let mut weight = Vec::with_capacity(count);
    for (k, st) in stations.iter().enumerate() {
        let w = smoothstep(k as f32 / RAMP as f32) * smoothstep((count - 1 - k) as f32 / RAMP as f32);
        let (q, (dx, dz)) = (&file.nodes[from + k], dirs(from + k));
        let (nx, nz) = (dz, -dx);
        centre.push([mix(q.x, st.p[0], w), mix(q.z, st.p[2], w)]);
        let (left, right) = ([st.p[0] - st.n[0] * st.wl, st.p[2] - st.n[1] * st.wl], [st.p[0] + st.n[0] * st.wr, st.p[2] + st.n[1] * st.wr]);
        edges.push(([mix(q.x - nx * q.w_left, left[0], w), mix(q.z - nz * q.w_left, left[1], w)], [mix(q.x + nx * q.w_right, right[0], w), mix(q.z + nz * q.w_right, right[1], w)]));
        weight.push(w);
    }
    // the ground along the new centre, smoothed, for the slopes
    let mut height: Vec<f32> = Vec::with_capacity(count);
    let mut soft: Vec<bool> = Vec::with_capacity(count);
    for (k, c) in centre.iter().enumerate() {
        let (y, s) = ground(world, c[0], stations[k].p[1], c[1]).unwrap_or((stations[k].p[1], false));
        height.push(y);
        soft.push(s);
    }
    let avg = |v: &[f32], i: usize, r: usize| {
        let (lo, hi) = (i.saturating_sub(r), (i + r).min(v.len() - 1));
        v[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
    };
    let flat: Vec<f32> = (0..count).map(|i| avg(&height, i, 6)).collect();
    let mut nodes = Vec::with_capacity(count);
    for k in 0..count {
        let (a, b) = (k.saturating_sub(1), (k + 1).min(count - 1));
        let (tx, tz) = (centre[b][0] - centre[a][0], centre[b][1] - centre[a][1]);
        let l = tx.hypot(tz).max(1e-6);
        let (nx, nz) = (tz / l, -tx / l);
        let (c, (el, er)) = (centre[k], edges[k]);
        let (wl, wr) = (-((el[0] - c[0]) * nx + (el[1] - c[1]) * nz), (er[0] - c[0]) * nx + (er[1] - c[1]) * nz);
        // the slope over a few nodes either side; at the ends the file's own
        let (i0, i1) = (k.saturating_sub(4), (k + 4).min(count - 1));
        let run_m = (i0..i1).map(|i| (centre[i + 1][0] - centre[i][0]).hypot(centre[i + 1][1] - centre[i][1])).sum::<f32>().max(1e-3);
        let q = &file.nodes[from + k];
        let file_slope = q.dir[1] / q.dir[0].hypot(q.dir[2]).max(1e-6);
        nodes.push(RouteNode { x: c[0], z: c[1], w_left: wl.max(SOLID_THROUGH), w_right: wr.max(SOLID_THROUGH), slope: mix(file_slope, (flat[i1] - flat[i0]) / run_m, weight[k]), soft: soft[k] });
    }
    Some((Route { name: String::new(), from, nodes }, hit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> RacingLine {
        RacingLine { nodes: (0..n).map(|i| Node { x: 0.0, z: i as f32, w_left: 5.0, w_right: 5.0, dir: [0.0, 0.0, 1.0], radius: 0.0, corner: 0 }).collect(), corners: Vec::new() }
    }

    fn route(from: usize, count: usize) -> Route {
        Route { name: "yard".into(), from, nodes: (0..count).map(|k| RouteNode { x: 12.5, z: (from + k) as f32, w_left: 3.25, w_right: 2.0, slope: 0.0312, soft: k % 2 == 0 }).collect() }
    }

    #[test]
    fn routes_read_back_for_their_line_only() {
        let l = line(400);
        let routes = vec![route(100, 30), route(200, 12)];
        let text = format(&l, &routes, &["a note".to_string()]);
        assert_eq!(parse(&text, &l).expect("its own line"), routes);
        // another line: not its routes
        let mut moved = l.clone();
        moved.nodes[7].x += 0.5;
        assert!(parse(&text, &moved).is_none());
        assert!(parse(&text, &line(401)).is_none());
        // two routes over the same nodes, a route over the ring's end, a broken row
        assert!(parse(&format(&l, &[route(100, 30), route(120, 30)], &[]), &l).is_none());
        assert!(parse(&format(&l, &[route(390, 30)], &[]), &l).is_none());
        assert!(parse(&text.replace("soft", "wet"), &l).is_none());
        assert!(parse("# nothing\n", &l).is_none());
    }

    #[test]
    fn a_spliced_line_keeps_the_node_count_and_follows_the_route() {
        let l = line(400);
        let r = route(100, 30);
        let v = splice(&l, &r);
        assert_eq!(v.nodes.len(), 400);
        assert_eq!((v.nodes[99].x, v.nodes[130].x), (0.0, 0.0));
        assert_eq!((v.nodes[100].x, v.nodes[129].x, v.nodes[110].w_left, v.nodes[110].w_right), (12.5, 12.5, 3.25, 2.0));
        // inside the route the direction is along it, a unit vector with the route's slope
        let d = v.nodes[110].dir;
        assert!((d[0].hypot(d[1]).hypot(d[2]) - 1.0).abs() < 1e-5 && d[0].abs() < 1e-6 && (d[1] / d[2] - 0.0312).abs() < 1e-5, "{d:?}");
        assert_eq!(differing(&l, &v).map(|w| (w.0, w.1)), Some((100, 129)));
        assert_eq!(differing(&l, &l), None);
    }

    #[test]
    fn routes_in_a_row_chain_into_one_with_the_files_nodes_between() {
        let l = line(400);
        let (a, b) = (route(100, 30), route(150, 20));
        let c = chain(&l, &[&a, &b]).expect("in order");
        assert_eq!((c.name.as_str(), c.from, c.nodes.len()), ("yard+yard", 100, 70));
        assert_eq!((c.nodes[29].x, c.nodes[30].x, c.nodes[49].x, c.nodes[50].x), (12.5, 0.0, 0.0, 12.5));
        // spliced, the chain is both routes spliced; the carried nodes are the file's own, direction and all
        let (both, one) = (splice(&l, &c), splice(&splice(&l, &a), &b));
        for k in 0..400 {
            assert_eq!((both.nodes[k].x, both.nodes[k].w_left, both.nodes[k].dir), (one.nodes[k].x, one.nodes[k].w_left, one.nodes[k].dir), "node {k}");
        }
        assert_eq!(both.nodes[140].dir, l.nodes[140].dir);
        // out of order: no chain
        assert!(chain(&l, &[&b, &a]).is_none());
    }

    /// The shipped route files are well formed: every row parses, routes do not overlap. (Whether a file fits the
    /// install's ai.dat is checked when a race loads it: `tests/` with an install.)
    #[test]
    fn the_shipped_routes_are_well_formed() {
        for track in 1..=8 {
            let Some(text) = shipped(track) else { continue };
            let (mut nodes, mut rows, mut routes) = (0usize, 0usize, 0usize);
            for row in text.lines() {
                let row = row.split('#').next().unwrap_or("").trim();
                if let Some(v) = row.strip_prefix("nodes ") {
                    nodes = v.trim().parse().unwrap_or_else(|_| panic!("track {track}: {row}"));
                } else if row.starts_with("route ") {
                    routes += 1;
                } else if !row.is_empty() && !row.starts_with("line ") {
                    assert_eq!(row.split_whitespace().count(), 6, "track {track}: {row}");
                    rows += 1;
                }
            }
            assert!(nodes > 0 && routes > 0 && rows > routes * 2 * RAMP, "track {track}: {routes} routes, {rows} rows");
        }
    }
}
