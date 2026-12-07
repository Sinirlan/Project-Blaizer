//! The game's AI driver, ported from the per-substep AI step 0x407800 and the ai.dat loader
//! 0x408d74 (re-notes/04-track-car-data.md §4.3–4.4).
//!
//! ai.dat nodes carry a *signed turn radius* (m, 0 = straight); corner records carry the
//! corner's signed minimum radius. Target speed v = sqrt(|R| · 9.82 · AI[8]).
//! Places where the port simplifies are marked APPROX.
//! Re-checked against the disassembly for #133: look-ahead and braking window signs, throttle
//! ramp writes, the traffic passes and the corner-29 hack (re-notes/04 §4.4.1).

use crate::car::{Car, Handling, Input};
use crate::racecraft::{Approach, Character, FirstCorner, Perception, Racecraft, Road, Side, COVER_ROOM, EDGE_MARGIN, LAUNCH_ABREAST, LAUNCH_SIGHT, LAUNCH_TURN, ATTACK_PUSH_HARD, BRAKE_PLAN, PACE_SLIP_AHEAD, PACE_SLIP_FREE, PACE_SLIP_FULL, CORNER_BASE, CORNER_SIGHT, CREST_FREE, CREST_G, CREST_KEEP, CREST_LAND, CREST_SETTLE, CREST_STILL, EAGER_SPREAD, FLIGHT_NOSE, FLIGHT_NOSE_AIR, EDGE_GUARD_MARGIN, EDGE_GUARD_T, FLIGHT_TURN, HOLD_ACC, HOLD_DAMP, HOLD_RATE, HOLD_SPEED, LAND_EASE, LANE_RATE, PEDAL_BAND, PEDAL_HOLD, PEDAL_LEAD, RECOVER_ALIGN, RECOVER_LEAD_MIN, RECOVER_SPEED, ROAD_AHEAD, ROUTE_MIN_GAIN, ROOM_STEP, ROOM_STEPS, SLIDE_SHARE, STEER_FF, STEER_LEAD};
use crate::session::AiStyle;
use crate::world::{Material, Surface};
use glam::Vec3;
use motor_data::aidat::RacingLine;

motor_tune::tunable! {
    /// Rain (#640, our design): the margin on the corner speed both AIs plan with in a wet race, which is the dry one
    /// times `sqrt(WET_SLIDE x WET_LATERAL)` (a steady bend slides when its sideways speed, which grows with `v^2` and
    /// the slip time, `1 / WET_LATERAL` longer in the wet, passes the slide limit, `WET_SLIDE` lower) times this.
    /// motorrace wet batches (tracks 2-8, Medium, wet factors 0.85 / 0.75 / 0.85): at 1.0 the AI spins as little as dry
    /// but is 9-14 % slower; 1.05 spins as often as dry (Classic) and is 7-10 % slower; 1.1 spins 1.5-2x dry [O, #640].
    /// range: 0.5..1.3
    /// area: AI/Wet
    pub AI_WET_CORNER: f32 = 1.05;
    /// Rain (#640, our design): the margin on the deceleration both AIs plan their braking with in a wet race, which is
    /// the dry one times `WET_BRAKE` (the braking distance grows by `1 / WET_BRAKE`) times this. 1.1 only added spins
    /// (Classic 11 -> 20 a race at `AI_WET_CORNER` 1.1) [O, #640].
    /// range: 0.5..1.3
    /// area: AI/Wet
    pub AI_WET_BRAKE: f32 = 1.0;
    /// Rain (#736): the AIs plan a node under cover on the wettest road within this far of it along the line: the dry
    /// bands under beams and gantries (about 3 m) do not make a corner dry, and a tunnel counts as dry from this far in.
    /// range: 0..60
    /// unit: m
    /// applies: restart
    /// area: AI/Wet
    pub AI_COVER_REACH: f32 = 10.0;
    /// Rain (#744 phase 4, our design): the margin on the float both AIs expect of their tyres in standing water (the
    /// car's own law, `WATER_FLOAT_*`): a bend in water is planned at the speed where the float's grip loss
    /// (`WATER_FLOAT_GRIP`) leaves it its wet grip, the braking through water with the float's share of the brake gone.
    /// 0 = the AIs ignore the water. motorrace heavy-rain batches (64 races; spins a race, winners' times against
    /// `--no-water`): 0.6 Rivals 4.3, +2.7 %, Classic 12.0, +1.9 %; 0.8 Rivals 3.8, +2.2 %, Classic 11.8, +2.2 %; 1.0
    /// Rivals 4.2, +3.0 %, Classic 11.3, +2.7 % (no plan: Rivals 6.2, +1.2 %, Classic 11.8, +1.5 %) [O, #744 phase 4].
    /// range: 0..2
    /// area: AI/Wet
    pub AI_WATER_FLOAT: f32 = 0.8;
    /// Rain (#744 phase 4): how far either side of its line the AIs look for standing water (m): the mean float of the
    /// line and the two points this far off it, across (about where the wheels run), counts for the node.
    /// range: 0..4
    /// unit: m
    /// area: AI/Wet
    pub AI_WATER_BAND: f32 = 1.0;
}

motor_tune::tunable! {
    /// The gravity the AI plans its corner speed with: v = sqrt(|R| · this · AI[8]) [O] 0x4cf020 (not the world's).
    /// range: 5..20
    /// unit: m/s²
    pub G_AI: f32 = 9.82;
    /// Corner speed factor of an eager driver (target speed × this when its mood allows) [O] 0x4cf018.
    /// range: 1..2.5
    CORNER_BOOST: f32 = 1.5625;
    /// The AI brakes when its speed is above the corner's target speed × this [O] 0x4cf028.
    /// range: 1..2.5
    BRAKE_ABOVE: f32 = 1.52;
    /// The AI eases off the throttle above the target speed × this [O] 0x4cf02c.
    /// range: 0.5..1.2
    EASE_ABOVE: f32 = 0.95;
    /// How fast the AI's throttle ramps back up after easing off [O] 0x4cf030.
    /// range: 0..2
    /// unit: /s
    THROTTLE_RAMP: f32 = 0.25;
    /// The AI steers without its lateral-speed damping below this speed unless it is close to its line, and starts a
    /// recovery below it when it is far off the track (50 km/h) [O] 0x4cf080.
    /// range: 1..40
    /// unit: m/s
    SLOW: f32 = 13.888_889;
    /// Below this speed with the pedal down the AI counts as stuck and, after 2 s, backs up (5 km/h) [O] 0x4cf068.
    /// range: 0..10
    /// unit: m/s
    CRAWL: f32 = 1.388_889;
    /// The AI's target speed on straights (no corner ahead) [D].
    /// range: 30..200
    /// unit: m/s
    NO_LIMIT: f32 = 100.0;
}

/// RIVALS (phase 5): the curvature at a node is that of the circle through the nodes this far either side of it.
const CURVE_SPAN: usize = 5;
/// RIVALS (phase 5): a crest's vertical curvature at a node is the change of slope between the nodes this far either side.
const CREST_SPAN: usize = 10;
/// The car's downforce per m/s of speed (m/s², `car::DOWNFORCE` as a positive number), for the take-off speed of a crest.
const DOWNFORCE_PER_SPEED: f32 = 0.05;
/// RIVALS (phase 6): a route's approach begins where its first node is within the car's braking distance and this many
/// nodes more, at the most `ROUTE_SIGHT_MAX` nodes before it; closer than `ROUTE_LEAD_MIN` nodes it is too late to choose.
const ROUTE_SIGHT_MIN: usize = 40;
const ROUTE_SIGHT_MAX: usize = 400;
const ROUTE_LEAD_MIN: usize = 15;
/// RIVALS (phase 6): a car on another line this far (m) past this line's road edge is not on this road.
const ROUTE_APART: f32 = 6.0;
/// RIVALS (phase 8): the flight a driver expects (`ballistic`). A car leaves the ground when its path, thrown on from a
/// node with the ground's slope over the last `LIFT_BACK` metres, gets `LIFT_GAP` above the ground (the springs reach
/// that far) within `LIFT_REACH` metres without first dipping `LIFT_DIP` below it. Fitted to the five flights of a lap
/// of Atlantika [O: take-off and landing within a few nodes, the times within 0.1 s, nothing else foreseen; the
/// line's own slopes are too smooth to tell: by them the car would fly at 278 km/h over a crest it flies 1.2 s from at 230].
const LIFT_BACK: f32 = 5.0;
const LIFT_GAP: f32 = 0.12;
const LIFT_REACH: f32 = 25.0;
const LIFT_DIP: f32 = 0.02;
/// The speeds (m/s) between which the lowest speed a car leaves the ground at is looked for (`lift_speeds`).
const LIFT_V: (f32, f32) = (15.0, 130.0);
/// RIVALS (phase 8): a driver looks this far behind its node (m) for the start of a flight it is about to be in.
const FLIGHT_BEHIND: f32 = 15.0;
/// RIVALS (phase 8): a driver that turns in before a take-off keeps its side this far (m) from the road's edge.
const AIM_MARGIN: f32 = 0.5;

/// RIVALS (#594): the line nodes a recovering car aims at, as metres along the line from its node per metre of its
/// offset (flattest way back first; 0 = square to the line, below 0 behind the car): each attempt takes the first whose
/// straight way is clear of the walls (`set_walls`), starting after the one that failed last.
const RECOVER_LEADS: [f32; 5] = [1.5, 0.8, 0.4, 0.0, -0.5];
/// RIVALS (#594): the recovery's steering per radian between the heading and the aim point (full lock from ~30 degrees).
const RECOVER_GAIN: f32 = 2.0;
/// RIVALS (#594): a way back is clear when the car's side keeps this far (m) off the walls beside the line.
const RECOVER_MARGIN: f32 = 0.5;
/// RIVALS (#594): the way back is looked along in steps of this (m), from this far out from the car.
const RECOVER_STEP: f32 = 1.0;
const RECOVER_SKIP: f32 = 2.0;
/// RIVALS (#594): the walls of this many nodes either side of a point count for it (half a car length and more: a wall
/// corner between two nodes, the car's nose).
const RECOVER_WINDOW: usize = 4;
/// RIVALS (#594): a recovering car pointing away from its aim point drives slower, down to this share of
/// `RECOVER_SPEED` (pointing straight away): it turns round on the spot rather than in a wide circle.
const RECOVER_TURN_SHARE: f32 = 0.25;
/// RIVALS (#594): it brakes once it is this much (m/s) above that speed.
const RECOVER_BRAKE_OVER: f32 = 3.0;

/// Per-corner controller parameters built by the loader (0x408d74).
#[derive(Debug, Clone, Copy)]
struct CornerParams {
    gain: f32,   // 0.5 k
    damp: f32,   // 3.9 / k
    ff: f32,     // k · AI[9]
    learn: f32,  // starts at 1.0 and is never changed
    min_radius: f32,
}

/// Driver profile values (League/Profiles/*.adp "Aggressiveness", "Eagerness", 0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Temper {
    pub aggression: f32,
    pub eagerness: f32,
}

impl Default for Temper {
    fn default() -> Self {
        Temper { aggression: 0.5, eagerness: 0.5 }
    }
}

/// What a car shows the others each frame (the fields traffic reads at `A+0x30..0x54`, 0x407f09).
#[derive(Debug, Clone, Copy)]
pub struct Traffic {
    pub slot: usize,
    pub node: usize,
    /// signed offset from the line (A+0x50) and the lane being steered to (A+0x4c), m
    pub offset: f32,
    pub lane: f32,
    pub speed: f32,
    /// traffic width / length (A+0x44 / A+0x48), m: `TRAFFIC_WIDTH` / `TRAFFIC_LENGTH` for every car [O, #379]
    pub width: f32,
    pub length: f32,
    /// heading · node direction (A+0x54)
    pub align: f32,
    /// RIVALS (#577): metres driven since the start (`race::Progress::distance`, set once a frame): tells a car that is a
    /// lap up from one on the same lap, also across the finish line. The original's traffic never reads it
    pub race_m: f32,
    /// RIVALS: metres along the line from node 0 (the node's arc length plus the car's projection on its direction): the
    /// racecraft layer's gaps. Node numbers are not metres across the ring's closing segment, which lies over the grid
    /// (14-72 m between the last node and node 0 on the eight tracks), so on the grid every car looked level with the
    /// others. The original's traffic never reads it
    pub s: f32,
    /// RIVALS: the AI steers this car, so `lane` is where it is heading; false for a car the AI only tracks (the human's,
    /// a network car), whose lane is never written (#404). The original's traffic never reads it
    pub steered: bool,
    /// RIVALS (phase 6): where the car is on the ground (x, z), and the route whose line its node, offset and lane are
    /// on (0 = the main line, k = the track's route k - 1). A car on another line reads them through its own line
    /// (`GameAi::in_my_frame`). The original's traffic never reads either
    pub pos: (f32, f32),
    pub route: u8,
}

/// The terms of the last tick's pedal and steering (diagnosis: `aiaudit`, #403).
#[derive(Debug, Clone, Copy, Default)]
pub struct AiTerms {
    /// A+0x40 before the ramp: -0.89 brake, -0.5 reverse, 0 / 0.5 / 1.0
    pub pedal: f32,
    /// target speed of the current node and of the look target, m/s
    pub v_cur: f32,
    pub v_look: f32,
    pub look: usize,
    pub window: i32,
    /// the look target is a corner and the car is inside its braking window
    pub in_window: bool,
    /// `(lane − offset)·gain/(wl + wr)` with the alignment factor, the lateral damping and the feed-forward
    pub lane_term: f32,
    pub damp: f32,
    pub ff: f32,
    /// gain × (2 − |align|) below 0.9 alignment (1 otherwise)
    pub align_k: f32,
    /// the lane term per metre of `lane − offset`: gain (with `align_k`) / (wl + wr)
    pub lane_k: f32,
    /// the traffic pass shifted the lane this tick (steer × 2)
    pub shifted: bool,
    /// the corner boost was on
    pub boost: bool,
    /// 0 the steering law, 1 full lock below 0.5 alignment, 2 facing backwards, 3 recovery, +4 reversing
    pub mode: u8,
    /// RIVALS (phase 8, `GameAi::steer_rivals`): the car's turning rate at full lock (rad/s), the turning the bend asks
    /// for and the correction's (rad/s; `lane_term`, `damp` and `ff` are the same in lock), the most the tyres hold
    /// (rad/s), the shares of the correction and of its lane pull that are on (1 = all; 0 before a take-off and in the
    /// air), and the flight the driver expects
    pub turn: f32,
    pub w_bend: f32,
    pub w_fix: f32,
    /// #599: the edge guard's turn (rad/s)
    pub w_guard: f32,
    pub w_most: f32,
    pub hold: f32,
    pub pull: f32,
    pub flight: Option<Flight>,
}

/// The per-car part of `GameAi` (not the shared track data): what rewinding saves and restores.
#[derive(Debug, Clone)]
pub struct AiState {
    node: usize,
    pos: (f32, f32),
    look: usize,
    brake_window: i32,
    lane: f32,
    side_lock: f32,
    lat_prev: f32,
    ramp: f32,
    reverse: bool,
    reverse_t: f32,
    recover: bool,
    recover_try: u8,
    recover_aim: usize,
    mood: [f32; 3],
    temper: Temper,
    rng: u32,
    decel: f32,
    offset: f32,
    speed: f32,
    align: f32,
    lat_vel: f32,
    speed_cap: f32,
    /// RIVALS: the racecraft layer's state (`AiStyle::Rivals` only; a fresh one under Classic)
    racecraft: Racecraft,
    /// RIVALS (phase 6): the route the car is on and the ones it has made its mind up about (`GameAi::route`)
    route: u8,
    route_rolled: u32,
    routes_taken: u32,
    /// RIVALS (phase 8): how much of the lane correction and of its pull is on (`GameAi::steer_rivals`)
    hold_k: f32,
    pull_k: f32,
}

/// RIVALS (phase 6): everything `GameAi` reads from the line it follows (its fields of the same names).
#[derive(Debug, Clone, Default)]
struct LineData {
    x: Vec<f32>,
    z: Vec<f32>,
    wl: Vec<f32>,
    wr: Vec<f32>,
    dir: Vec<(f32, f32)>,
    radius: Vec<f32>,
    corner_of: Vec<usize>,
    corners: Vec<CornerParams>,
    arc: Vec<f32>,
    ring_m: f32,
    curve: Vec<f32>,
    crest: Vec<f32>,
    bend_ahead: Vec<f32>,
    cap: Vec<f32>,
    ground: Vec<f32>,
    lift: Vec<f32>,
    cover: Cover,
    water: Water,
}

/// Rain (#736): what a driver knows of the cover over a line's nodes (`GameAi::set_cover`); empty = none, the plan of a
/// race that is wet (or dry) everywhere.
#[derive(Debug, Clone, Default)]
struct Cover {
    /// how open to the sky the road at each node is, 0 under cover .. 1 open
    open: Vec<f32>,
    /// the running sums of the braking factor over the nodes before node k (k = 0 ..= n), by node and by metre
    nodes: Vec<f64>,
    metres: Vec<f64>,
}

impl Cover {
    /// The sum of `sums` from node `from` on to node `to` (round the ring; `from == to`: nothing).
    fn span(sums: &[f64], from: usize, to: usize) -> f64 {
        let d = sums[to] - sums[from];
        if to >= from { d } else { d + sums[sums.len() - 1] }
    }
}

/// Rain (#744 phase 4): what a driver knows of the water standing on a line's nodes (`GameAi::set_water`); empty = none,
/// the plan of before.
#[derive(Debug, Clone, Default)]
struct Water {
    /// the float a tyre would have at full speed at each node (0..1: the car's law on the depth, `WATER_FLOAT_DEPTH_*`)
    float: Vec<f32>,
    /// the running sums of the braking factor (`GameAi::factor`) times `float` over the nodes before node k (k = 0 ..= n),
    /// by node and by metre (`Cover::span` reads them)
    nodes: Vec<f64>,
    metres: Vec<f64>,
}

/// RIVALS (phase 6): one of the track's alternative routes, as a car knows it.
#[derive(Debug, Clone)]
struct Alt {
    /// the first and last node at which the route's line is not the main line
    from: usize,
    to: usize,
    /// the line the car is *not* on: the route's while it follows the main line, the main line's while it follows the
    /// route (`GameAi::use_route` swaps the two)
    line: LineData,
    /// seconds the route gains on the main line, as practised (`<= 0`: not driven)
    gain: f32,
    /// the track's routes this line takes, one bit each: one for a route of its own, several for routes in a row
    /// driven as one way through (`routes::chain`)
    parts: u32,
}

/// A track's route as `Race` hands it to the cars (`GameAi::set_routes`).
#[derive(Debug, Clone)]
pub struct RouteLine {
    pub name: String,
    /// the route's racing line: the main line everywhere but from node `from` to node `to`
    pub line: RacingLine,
    pub from: usize,
    pub to: usize,
    /// the practised speeds on that line (one per node; none: the corner speed law), and the seconds it gains
    pub caps: Option<Vec<f32>>,
    /// #583: the speeds the route's own practice found (node, m/s), what `caps` lays over the shared table: a car with
    /// a table of its own lays them over that one instead (`GameAi::set_routes`)
    pub rows: Vec<(usize, f32)>,
    pub gain: f32,
    /// #588: the cars' own tables of the route (rows over their own main table, gain against their own main line); a
    /// car model with none takes `rows` and `gain`
    pub own: Vec<crate::practice::OwnRoute>,
    /// the nodes on soft ground (grass, gravel): practice does not count wheels on it as a fault there
    pub soft: Vec<bool>,
    /// the track's routes this line takes, bit k = the k-th route of the track in lap order: one bit for a route of
    /// its own, several for routes in a row as one way through (`routes::chain`)
    pub parts: u32,
    /// RIVALS (phase 8): the ground under the line's nodes and the speeds a car leaves it at (`GameAi::set_ground`;
    /// empty: none known)
    pub ground: Vec<f32>,
    pub lift: Vec<f32>,
}

pub struct GameAi {
    // shared track data
    x: Vec<f32>,
    z: Vec<f32>,
    wl: Vec<f32>,
    wr: Vec<f32>,
    dir: Vec<(f32, f32)>,
    radius: Vec<f32>,
    corner_of: Vec<usize>,
    corners: Vec<CornerParams>,
    /// RIVALS: the arc length at each node from node 0 (m) and the length of the ring with its closing segment
    arc: Vec<f32>,
    ring_m: f32,
    /// RIVALS (phase 5): the line's curvature at each node (1/m, positive = a right turn), from the circle through the
    /// nodes five either side; also where a wide bend counts as a straight (`radius` 0). The steering feed-forward
    curve: Vec<f32>,
    /// RIVALS (phase 5): how the road falls away at each node (1/m, the vertical curvature of a crest; 0 on the flat
    /// and in a dip), from the slope of the nodes' directions ten either side
    crest: Vec<f32>,
    /// RIVALS (phase 5): the tightest curvature (1/m, unsigned) of the line over the `CREST_LAND` metres after each node
    bend_ahead: Vec<f32>,
    /// RIVALS (phase 5): the practised speed at each node (m/s on the Hard level at the full pace, `f32::MAX` = none);
    /// empty on a track without a practice table (`practice`, `set_caps`)
    cap: Vec<f32>,
    /// RIVALS (#592): the largest slip angle (degrees) the car had alone on its table's held laps over the
    /// `PACE_SLIP_AHEAD` metres of the main line from each node (`set_slip`): how near the grip's limit the table's speed
    /// is there. Empty: unknown (a table practised before #592, the practice bench), the pace goes unchecked by it.
    /// (Not swapped for a route's line: a route's nodes keep the main line's numbers, and their slip [APPROX].)
    slip_ahead: Vec<f32>,
    /// RIVALS (phase 8): the ground's height under each node (m, the collision mesh's) and the lowest speed at which
    /// a car leaves the ground there (m/s, `f32::MAX`: at none), `set_ground`; empty: no flight is foreseen
    ground: Vec<f32>,
    lift: Vec<f32>,
    /// RIVALS (#599): how far a wall stands beside each node of the main line, left and right (m from the line,
    /// `f32::MAX` = none within reach), `set_walls`; empty: none known, the edge guard is off
    walls: Vec<[f32; 2]>,
    a8: f32,
    /// AI[9], the corner target-speed base of the steering feed-forward (kept for `set_line`)
    a9: f32,
    /// ai.dat corner 29 has radius 150..151 (track 2): the loader's hard-coded hack, 0x407d3b
    hack29: bool,
    // per-car state (struct at car+0x1b49)
    slot: usize,
    width: f32,
    length: f32,
    node: usize,
    /// the car's ground position (x, z) at the start of its last tick (A+8 / A+0xc), for the
    /// race-order sort of the next one
    pos: (f32, f32),
    look: usize,
    brake_window: i32,
    lane: f32,
    side_lock: f32,
    lat_prev: f32,
    ramp: f32,
    reverse: bool,
    reverse_t: f32,
    recover: bool,
    /// RIVALS (#594): the recovery's attempt: which of `RECOVER_LEADS` it takes, and the line node it aims at
    recover_try: u8,
    recover_aim: usize,
    mood: [f32; 3],
    temper: Temper,
    rng: u32,
    decel: f32,
    /// last computed signed offset from the line (m) — read by other cars for traffic
    pub offset: f32,
    pub speed: f32,
    /// heading · node direction of the last tick (A+0x54)
    align: f32,
    /// lateral velocity of the last tick (A+0x3c), read by the traffic code of the next one
    lat_vel: f32,
    /// REMASTER: an upper bound on the target speed (m/s); NO_LIMIT = the game's own
    pub speed_cap: f32,
    /// RIVALS (#577): how this car drives. `Classic` runs the original's code and nothing else (`set_style`)
    style: AiStyle,
    /// RIVALS: the driver's traits, fixed for the race
    character: Character,
    /// RIVALS: the racecraft layer's state; rewind saves it in `AiState`
    racecraft: Racecraft,
    /// RIVALS: how much faster the track's Hard level corners than this race's level (1 = this is Hard), `set_headroom`
    headroom: f32,
    /// RIVALS (#617): how far this race's level lets the driver's pace drop off form, `set_form`
    form: f32,
    /// Rain (#640): the race is wet, or (greatscott) the cars hover (`set_weather`); then the corner speeds are planned
    /// at `wet_corner` of the dry ones and the braking at `wet_brake` of the dry deceleration. Fixed for the race (but
    /// for the cheats' switches): not in `AiState`
    wet: bool,
    wet_corner: f32,
    wet_brake: f32,
    /// Rain (#736): the rain's own factors on the corner speed and the braking, and the hover's: what a node under cover
    /// is planned with is the rain's taken back by how covered it is (`corner_factor`, `brake_factor`)
    rain: [f32; 2],
    hover_k: [f32; 2],
    /// Rain (#736): the cover over the nodes of the line the car follows
    cover: Cover,
    /// Rain (#744 phase 4): the water standing on the nodes of the line the car follows, as the race last handed it
    /// (`set_water`, as the water rises; not in `AiState`: the race hands it again after a rewind)
    water: Water,
    /// the last tick's steering before the ±1 clamp (diagnosis: aicompare --dump)
    pub raw_steer: f32,
    /// the last tick's pedal and steering terms (diagnosis: aiaudit, #403)
    pub terms: AiTerms,
    /// diagnosis (aiaudit, #403): the corner boost forced on or off instead of the mood walk; `None` in the game
    pub boost_override: Option<bool>,
    /// diagnosis (motorrace --lane-step, #577): under Rivals, steer to this lane instead of the racecraft plan's; `None` in the game
    pub lane_override: Option<f32>,
    /// diagnosis (aiaudit, #403): the moods after this tick's walk, from a trace (A+0x844..0x84c), so the walk is
    /// skipped; `None` in the game
    pub mood_override: Option<[f32; 3]>,
    /// RIVALS: metres driven since the start, from the race's progress (`set_race_m`, once a frame)
    race_m: f32,
    /// RIVALS: the last tick was `drive` (true) or only `track` (false): `Traffic::steered`
    steered: bool,
    /// RIVALS (phase 6): the track's alternative routes (`set_routes`; none under Classic or on a track without)
    alts: Vec<Alt>,
    /// the main line's metres at each node and its length, kept while routes are known: a car on a route tells the
    /// others where it is along the main line (`s_at`)
    main_arc: Vec<f32>,
    main_ring: f32,
    /// the route whose line the car follows (0 = the main line, k = `alts[k - 1]`), and the routes (`Alt::parts` bits)
    /// it has made its mind up about on this approach (one decision each)
    route: u8,
    route_rolled: u32,
    /// how often the car took a route (`motorrace --stats`; kept over a respawn)
    routes_taken: u32,
    /// practice and diagnosis: `Some(k)` = always take route k - 1 and no other (`Some(0)`: none); `None` in the game
    pub route_force: Option<u8>,
    /// RIVALS (phase 8): the share of the lane correction that is on, and of its pull to the lane: 1 on the ground, 0
    /// from just before a take-off until the wheels are down again, back up over `LAND_EASE` (`steer_rivals`); rewind
    /// saves both in `AiState`
    hold_k: f32,
    pull_k: f32,
    /// RIVALS (phase 8): the track's surfaces by material index, as a driver's model of its car reads them
    /// (`set_surfaces`; empty: the surface the game's code defaults to)
    surfaces: Vec<Surface>,
    /// Rain (#736): the same surfaces without the rain, for a wheel under cover; empty in a dry race
    sheltered: Vec<Surface>,
}

motor_tune::tunable! {
    /// The width every car has in the AI's traffic tests (A+0x44): the table at 0x4a7db0 holds 2.1 x 4.4 for
    /// all 8 slots and nothing writes it [O, #379]. A car takes it when the race is built.
    /// range: 1..4
    /// unit: m
    /// applies: restart
    pub TRAFFIC_WIDTH: f32 = 2.1;
    /// The length every car has in the AI's traffic tests (A+0x48, 0x4a7db4), see `TRAFFIC_WIDTH` [O, #379].
    /// range: 2..8
    /// unit: m
    /// applies: restart
    pub TRAFFIC_LENGTH: f32 = 4.4;
}

/// RIVALS (phase 8): the flight of a car that rides `ground` (the height at each node; `step(j)` metres from node `j` to
/// the next) up to node `j` and is thrown on from there at `v` m/s under gravity and its downforce: the node at which
/// it is `LIFT_GAP` above the ground (the wheels are off), the node at which it is back on it, the metres from `j` to
/// the first and from the first to the second. `None` when it stays on the ground.
fn ballistic(ground: &[f32], step: &dyn Fn(usize) -> f32, j: usize, v: f32) -> Option<(usize, usize, f32, f32)> {
    let n = ground.len();
    if n < 8 || v < 1.0 {
        return None;
    }
    let (mut b, mut back) = (j, 0.0f32);
    while back < LIFT_BACK {
        b = (b + n - 1) % n;
        back += step(b);
    }
    let slope = (ground[j] - ground[b]) / back.max(0.01);
    let g = CREST_G.get() + DOWNFORCE_PER_SPEED * v;
    let (mut k, mut x) = (j, 0.0f32);
    let mut lift: Option<(usize, f32)> = None;
    for _ in 0..n / 2 {
        x += step(k);
        k = (k + 1) % n;
        let t = x / v;
        let y = ground[j] + slope * x - 0.5 * g * t * t;
        match lift {
            None if y - ground[k] > LIFT_GAP => lift = Some((k, x)),
            None if y < ground[k] - LIFT_DIP || x > LIFT_REACH => return None,
            Some((l, at)) if y <= ground[k] => return Some((l, k, at, x - at)),
            _ => {}
        }
    }
    None
}

/// RIVALS (phase 8): the lowest speed (m/s) at which a car leaves the ground at each node of `line` (`ballistic`;
/// `f32::MAX`: at none up to 468 km/h), from the ground's height under each node. Empty when the two do not match.
pub fn lift_speeds(line: &RacingLine, ground: &[f32]) -> Vec<f32> {
    let n = line.nodes.len();
    if ground.len() != n || n < 8 {
        return Vec::new();
    }
    let step = |j: usize| {
        let (a, b) = (&line.nodes[j], &line.nodes[(j + 1) % n]);
        (b.x - a.x).hypot(b.z - a.z).max(0.01)
    };
    (0..n)
        .map(|j| {
            if ballistic(ground, &step, j, LIFT_V.1).is_none() {
                return f32::MAX;
            }
            // (a faster car is higher everywhere along its path: one speed parts the two)
            let (mut lo, mut hi) = LIFT_V;
            for _ in 0..10 {
                let mid = 0.5 * (lo + hi);
                if ballistic(ground, &step, j, mid).is_some() {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            hi
        })
        .collect()
}

/// RIVALS (phase 8): a flight as the driver foresees it (`GameAi::flight_ahead`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    /// seconds until the wheels leave the ground (0: any moment, or in the air)
    pub off_in: f32,
    /// seconds in the air
    pub air: f32,
    /// how far the line turns between the take-off and the landing (rad, positive = to the right)
    pub turn: f32,
    /// where the line is at the landing, as an angle off the take-off's straight-on (rad, positive = to the right):
    /// the way a car has to leave the ground to come down on its lane
    pub aim: f32,
}

/// Watcom-style rand(): 15-bit LCG on `state` (shared with the results fix-up, session.rs).
pub(crate) fn watcom_rand(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
    (*state >> 16) & 0x7fff
}

impl GameAi {
    /// The per-car state (rewind).
    pub fn state(&self) -> AiState {
        AiState {
            node: self.node,
            pos: self.pos,
            look: self.look,
            brake_window: self.brake_window,
            lane: self.lane,
            side_lock: self.side_lock,
            lat_prev: self.lat_prev,
            ramp: self.ramp,
            reverse: self.reverse,
            reverse_t: self.reverse_t,
            recover: self.recover,
            recover_try: self.recover_try,
            recover_aim: self.recover_aim,
            mood: self.mood,
            temper: self.temper,
            rng: self.rng,
            decel: self.decel,
            offset: self.offset,
            speed: self.speed,
            align: self.align,
            lat_vel: self.lat_vel,
            speed_cap: self.speed_cap,
            racecraft: self.racecraft.clone(),
            route: self.route,
            route_rolled: self.route_rolled,
            routes_taken: self.routes_taken,
            hold_k: self.hold_k,
            pull_k: self.pull_k,
        }
    }

    pub fn set_state(&mut self, s: &AiState) {
        (self.node, self.pos, self.look, self.brake_window, self.lane, self.side_lock, self.lat_prev, self.ramp) = (s.node, s.pos, s.look, s.brake_window, s.lane, s.side_lock, s.lat_prev, s.ramp);
        (self.reverse, self.reverse_t, self.recover, self.mood, self.temper, self.rng, self.decel) = (s.reverse, s.reverse_t, s.recover, s.mood, s.temper, s.rng, s.decel);
        (self.offset, self.speed, self.align, self.lat_vel, self.speed_cap) = (s.offset, s.speed, s.align, s.lat_vel, s.speed_cap);
        (self.recover_try, self.recover_aim) = (s.recover_try, s.recover_aim);
        self.racecraft.clone_from(&s.racecraft);
        self.use_route(s.route);
        (self.route_rolled, self.routes_taken) = (s.route_rolled, s.routes_taken);
        (self.hold_k, self.pull_k) = (s.hold_k, s.pull_k);
    }

    /// Diagnosis (aiaudit, #403): start the next tick from a recorded one, the tracked node (A+0), the lane (A+0x4c),
    /// the offset of the last tick (A+0x50) and its lateral velocity (A+0x3c). The rest (look, window, ramp, moods,
    /// modes) stays this tracker's own.
    pub fn inject(&mut self, node: usize, lane: f32, offset: f32, lat_vel: f32) {
        // walk there node by node with the tracker's look drag (0x4079f0), so a one-node difference does not leave
        // the look target behind
        let n = self.n();
        let node = node % n;
        for _ in 0..256 {
            let fwd = (node + n - self.node) % n;
            if fwd == 0 {
                break;
            }
            let old = self.node;
            self.node = if fwd <= n / 2 { (old + 1) % n } else { (old + n - 1) % n };
            if self.look == old {
                self.look = self.node;
            }
        }
        self.node = node;
        (self.lane, self.lat_prev, self.offset, self.lat_vel) = (lane, offset, offset, lat_vel);
    }

    /// Diagnosis (aiaudit, #403): the history the next tick starts from, as a trace records it after the tick before:
    /// the look-ahead node (A+0x4), the braking window (A+0x60, nodes) and the throttle ramp (0x4db1c4[A+0x64]).
    pub fn inject_history(&mut self, look: usize, window: i32, ramp: f32) {
        let n = self.n();
        (self.look, self.brake_window, self.ramp) = (look % n, window, ramp);
    }

    /// The look-ahead node, the braking window (nodes), the throttle ramp and the moods after the last tick (diagnosis).
    pub fn history(&self) -> (usize, i32, f32, [f32; 3]) {
        (self.look, self.brake_window, self.ramp, self.mood)
    }

    pub fn temper(&self) -> Temper {
        self.temper
    }

    /// Diagnosis (aiaudit, #403): the profile values of a traced slot, read back from its moods on the grid (twice
    /// mood0 / mood1: the init halves them, 0x40903c).
    pub fn set_temper(&mut self, t: Temper) {
        self.temper = t;
    }

    /// CHEAT gulliver: the car's width and length for the traffic rules times `k`. The
    /// clearances in metres (0x4cf038..) stay [design choice].
    pub fn rescale(&mut self, k: f32) {
        self.width *= k;
        self.length *= k;
    }

    /// RIVALS (#577): drive in `style` with `character`. Classic (the default) never reads the racecraft layer, so the
    /// original's behaviour is untouched. Call it before the race starts (`Race::set_ai_style`).
    pub fn set_style(&mut self, style: AiStyle, character: Character) {
        self.style = style;
        self.character = character;
        self.racecraft = Racecraft::new(&character);
    }

    pub fn style(&self) -> AiStyle {
        self.style
    }

    /// RIVALS: the corner speed of the track's Hard level over this race's (`sqrt` of the two AI[8]): how far an attacker
    /// may push its corner speed and still be where every Hard race finishes. 1 (the default) = no room but `ATTACK_PUSH_HARD`.
    pub fn set_headroom(&mut self, k: f32) {
        self.headroom = if k.is_finite() { k.max(0.0) } else { 1.0 };
    }

    /// RIVALS (#617): how far the race's level lets this driver's pace drop below its share when it is off form
    /// (`levels::Level::form`; 0, the default = steady). The racecraft layer drifts the form and plans the pace with it.
    pub fn set_form(&mut self, drop: f32) {
        self.form = if drop.is_finite() { drop.clamp(0.0, 0.5) } else { 0.0 };
    }

    /// RIVALS (#577 phase 5): follow `line` from now on: the racing line of `raceline::optimise` (`file` false), or the
    /// file's own again. The racing line has the file's nodes under their numbers (and the ring's closing step filled
    /// after them), so the tracker's node stays where it is; everything read from the line (positions, widths,
    /// directions, radii, sections, the steering law's per-corner terms) is rebuilt as `new` builds it. The hack for the
    /// file's corner 29 belongs to the file's line.
    pub fn set_line(&mut self, line: &RacingLine, file: bool) {
        // (the routes belong to the line that goes)
        (self.route, self.route_rolled) = (0, 0);
        self.alts.clear();
        self.main_arc.clear();
        let mut a = [0.0; 11];
        (a[8], a[9]) = (self.a8, self.a9);
        let t = GameAi::new(line, &a, 1.0, self.temper, self.slot, self.width, self.length);
        (self.x, self.z, self.wl, self.wr, self.dir, self.radius, self.corner_of, self.corners) = (t.x, t.z, t.wl, t.wr, t.dir, t.radius, t.corner_of, t.corners);
        (self.arc, self.ring_m, self.curve, self.crest, self.bend_ahead, self.hack29) = (t.arc, t.ring_m, t.curve, t.crest, t.bend_ahead, file && t.hack29);
        (self.ground, self.lift, self.walls) = (Vec::new(), Vec::new(), Vec::new());
        (self.cover, self.water) = (Cover::default(), Water::default());
        let n = self.n().max(1);
        (self.node, self.look) = (self.node.min(n - 1), self.look.min(n - 1));
    }

    /// RIVALS (#577 phase 8): the ground under the nodes of the line the car follows and the speeds a car leaves it at
    /// (`lift_speeds`), for the flights the driver foresees (`flight_ahead`). Call it after `set_line`, with the car on
    /// the main line; arrays of another length are ignored.
    pub fn set_ground(&mut self, ground: &[f32], lift: &[f32]) {
        let n = self.n();
        (self.ground, self.lift) = if ground.len() == n && lift.len() == n { (ground.to_vec(), lift.to_vec()) } else { (Vec::new(), Vec::new()) };
    }

    /// RIVALS (#599): the walls beside the nodes of the main line (`Race::walls_beside`), for the edge guard
    /// (`edge_guard`). Call it after `set_line`; another length is ignored.
    pub fn set_walls(&mut self, walls: &[[f32; 2]]) {
        self.walls = if walls.len() == self.n() { walls.to_vec() } else { Vec::new() };
    }

    /// RIVALS (#577 phase 6): the track's alternative routes, each as its own racing line (`RouteLine`: the main line
    /// but from `from` to `to`). Call it after `set_line` and `set_caps`, with the car on the main line. A driver decides
    /// at each route's approach whether it takes it (`choose_route`); a route with no gain is known but never chosen.
    /// A route of another node count than the line is left out. `car` is the car model: a route's own table for it
    /// (`RouteLine::own`, #588) comes before the shared one.
    pub fn set_routes(&mut self, routes: &[RouteLine], car: u32) {
        self.use_route(0);
        self.route_rolled = 0;
        self.alts.clear();
        let mut a = [0.0; 11];
        (a[8], a[9]) = (self.a8, self.a9);
        let n = self.n();
        for r in routes.iter().take(250) {
            let t = GameAi::new(&r.line, &a, 1.0, self.temper, self.slot, self.width, self.length);
            // (a route left out keeps its place, with no nodes of its own: the others keep their numbers)
            let fits = t.n() == n && r.from <= r.to && r.to < n;
            // #588: the route's own table for this car model, else the shared one
            let own = r.own.iter().find(|o| o.car == car);
            let (rows, gain) = own.map_or((&r.rows, r.gain), |o| (&o.caps, o.gain));
            // #583: a car with its own table drives the route on it, with the route's rows over it
            let cap = match r.caps.as_ref().filter(|c| c.len() == n) {
                Some(_) if self.cap.len() == n => {
                    let mut c = self.cap.clone();
                    for &(k, v) in rows {
                        if let Some(slot) = c.get_mut(k) {
                            *slot = v;
                        }
                    }
                    c
                }
                c => c.cloned().unwrap_or_default(),
            };
            let (ground, lift) = if r.ground.len() == n && r.lift.len() == n { (r.ground.clone(), r.lift.clone()) } else { (Vec::new(), Vec::new()) };
            let line = LineData { x: t.x, z: t.z, wl: t.wl, wr: t.wr, dir: t.dir, radius: t.radius, corner_of: t.corner_of, corners: t.corners, arc: t.arc, ring_m: t.ring_m, curve: t.curve, crest: t.crest, bend_ahead: t.bend_ahead, cap, ground, lift, cover: Cover::default(), water: Water::default() };
            self.alts.push(Alt { from: r.from, to: r.to, line, gain: if fits { gain } else { f32::MIN }, parts: r.parts });
        }
        (self.main_arc, self.main_ring) = if self.alts.is_empty() { (Vec::new(), 0.0) } else { (self.arc.clone(), self.ring_m) };
    }

    /// RIVALS (phase 6): the practised speeds of route `k`'s line (the practice bench's; a race takes them with `set_routes`).
    pub fn set_route_caps(&mut self, k: usize, caps: &[f32]) {
        let n = self.n();
        if caps.len() != n || k >= self.alts.len() {
            return;
        }
        if usize::from(self.route) == k + 1 {
            self.cap = caps.to_vec();
        } else {
            self.alts[k].line.cap = caps.to_vec();
        }
    }

    /// RIVALS (phase 6): `model_speed` at every node of route `k`'s line (where its practice starts from).
    pub fn route_model_speeds(&mut self, k: usize, factor: f32) -> Vec<f32> {
        let was = self.route;
        self.use_route(k as u8 + 1);
        let v = (0..self.n()).map(|j| self.model_speed(j, factor)).collect();
        self.use_route(was);
        v
    }

    /// RIVALS (phase 6): follow route `route - 1`'s line (0: the main line) from now on. The two lines are the same
    /// line where a car changes over, so nothing else moves.
    fn use_route(&mut self, route: u8) {
        if route == self.route || usize::from(route) > self.alts.len() {
            return;
        }
        // back to the main line first: the fields hold one line, each route's slot the other
        for k in [self.route, route] {
            if k == 0 {
                continue;
            }
            let a = &mut self.alts[usize::from(k) - 1].line;
            std::mem::swap(&mut self.x, &mut a.x);
            std::mem::swap(&mut self.z, &mut a.z);
            std::mem::swap(&mut self.wl, &mut a.wl);
            std::mem::swap(&mut self.wr, &mut a.wr);
            std::mem::swap(&mut self.dir, &mut a.dir);
            std::mem::swap(&mut self.radius, &mut a.radius);
            std::mem::swap(&mut self.corner_of, &mut a.corner_of);
            std::mem::swap(&mut self.corners, &mut a.corners);
            std::mem::swap(&mut self.arc, &mut a.arc);
            std::mem::swap(&mut self.ring_m, &mut a.ring_m);
            std::mem::swap(&mut self.curve, &mut a.curve);
            std::mem::swap(&mut self.crest, &mut a.crest);
            std::mem::swap(&mut self.bend_ahead, &mut a.bend_ahead);
            std::mem::swap(&mut self.cap, &mut a.cap);
            std::mem::swap(&mut self.ground, &mut a.ground);
            std::mem::swap(&mut self.lift, &mut a.lift);
            std::mem::swap(&mut self.cover, &mut a.cover);
            std::mem::swap(&mut self.water, &mut a.water);
        }
        self.route = route;
    }

    /// RIVALS (phase 6): the route the car follows (0 = the main line, k = the track's route k - 1), and how often it
    /// has taken one.
    pub fn route(&self) -> u8 {
        self.route
    }

    pub fn routes_taken(&self) -> u32 {
        self.routes_taken
    }

    /// RIVALS (phase 6): node `i` lies on route `k`'s approach or on the route itself: from `ROUTE_SIGHT_MAX` nodes
    /// before its line leaves the main line to where the two are one again.
    fn route_zone(&self, k: usize, i: usize) -> bool {
        let n = self.n();
        let a = &self.alts[k];
        let start = (a.from + n - (ROUTE_SIGHT_MAX.min(n / 4))) % n;
        (i + n - start) % n <= (a.to + n - start) % n
    }

    /// RIVALS (phase 6): at a route's approach the driver makes its mind up, once: on the route's line from there, or
    /// on the main line past it. The approach begins where the route's first node comes within the car's braking
    /// distance, so the speed for the route's entry is planned like any corner's. Past the route the car is on the main
    /// line again. Where routes follow each other closely, the lines of the first alone and of the first with the next
    /// part ways at the first's approach: a driver that takes the first decides about the next one there and then.
    fn choose_route(&mut self, i: usize, v: f32) {
        let n = self.n();
        if self.route != 0 && !self.route_zone(usize::from(self.route) - 1, i) {
            self.use_route(0);
        }
        // a route's decision stands until the car is past it
        for k in 0..self.alts.len() {
            let bit = self.alts[k].parts;
            if bit.count_ones() == 1 && self.route_rolled & bit != 0 && !self.route_zone(k, i) {
                self.route_rolled &= !bit;
            }
        }
        if self.route != 0 {
            return;
        }
        let sight = ((v * v * 0.5 / self.brake_plan() + PEDAL_LEAD.get() * v.max(0.0)) as usize + ROUTE_SIGHT_MIN).min(ROUTE_SIGHT_MAX.min(n / 4));
        for k in 0..self.alts.len() {
            let bit = self.alts[k].parts;
            let ahead = (self.alts[k].from + n - i) % n;
            if bit.count_ones() != 1 || self.route_rolled & bit != 0 || ahead > sight || ahead < ROUTE_LEAD_MIN {
                continue;
            }
            self.route_rolled |= bit;
            if !self.decides_for(k) {
                break;
            }
            // this route; and with it the next ones in a row, as far as the driver takes them too
            let (mut pick, mut mask) = (k, bit);
            loop {
                let next = (mask.trailing_zeros() + mask.count_ones()).min(31);
                let Some(both) = self.alts.iter().position(|a| a.parts == mask | (1 << next)) else { break };
                let Some(single) = self.alts.iter().position(|a| a.parts == 1 << next) else { break };
                self.route_rolled |= 1 << next;
                if !(self.decides_for(single) && self.decides_for(both)) {
                    break;
                }
                (pick, mask) = (both, mask | (1 << next));
            }
            self.use_route(pick as u8 + 1);
            self.routes_taken += mask.count_ones();
            break;
        }
    }

    /// RIVALS (phase 6): the driver takes the line `k` at this approach: practice found it quicker, the car is in no
    /// trouble, and the driver's roll says so (`Racecraft::takes_route`); the gain has to be worth it (`ROUTE_MIN_GAIN`). A forced line (`route_force`) is taken with
    /// everything it is made of, and nothing else.
    fn decides_for(&mut self, k: usize) -> bool {
        match self.route_force {
            Some(f) => f != 0 && self.alts.get(usize::from(f) - 1).is_some_and(|a| a.parts & self.alts[k].parts == self.alts[k].parts),
            // (a line of several routes is taken by the rolls for its routes: no roll of its own)
            None => self.alts[k].gain > 0.0 && self.alts[k].gain >= ROUTE_MIN_GAIN.get() && !(self.recover || self.reverse) && (self.alts[k].parts.count_ones() != 1 || self.racecraft.takes_route(&self.character, &mut self.rng)),
        }
    }

    /// RIVALS (phase 6): another car as this one's racecraft is to see it. A car on the same line: as it is. A car on
    /// another line (it took a route, or this one did): its node, offset, lane and metres on *this* car's line, from
    /// where it is on the ground, so two cars coming together where a route ends see each other as they are; `None`
    /// while it is well off this car's road (the routes are roads of their own: nobody blocks anybody across the grass).
    fn in_my_frame(&self, o: &Traffic) -> Option<Traffic> {
        if o.route == self.route {
            return Some(*o);
        }
        let n = self.n();
        // the same node number is the same place along the lap on every line; the nearest node from there
        let mut j = o.node.min(n - 1);
        for _ in 0..32 {
            let here = self.dist2(j, o.pos);
            if self.dist2(j + 1, o.pos) < here {
                j = (j + 1) % n;
            } else if self.dist2(j + n - 1, o.pos) < here {
                j = (j + n - 1) % n;
            } else {
                break;
            }
        }
        // the offset as the tracker takes it (`track_node`)
        let (dx, dz) = self.dir[j];
        let (ox, oz) = (o.pos.0 - self.x[j], o.pos.1 - self.z[j]);
        let dist = (ox * ox + oz * oz).sqrt();
        let along = ox * dx + oz * dz;
        let mut off = if along.abs() <= dist { (dist * dist - along * along).max(0.0).sqrt() } else { 0.0 };
        if oz * dx - ox * dz > 0.0 {
            off = -off;
        }
        if off > self.wr[j] + ROUTE_APART || -off > self.wl[j] + ROUTE_APART {
            return None;
        }
        Some(Traffic { node: j, offset: off, lane: off + (o.lane - o.offset), s: self.s_at(j, o.pos), route: self.route, ..*o })
    }

    /// RIVALS (phase 5): the track's practice table for the line the car follows (one speed per node, `practice`), or
    /// none: the corner speed law and the crest rule then (`limit`).
    pub fn set_caps(&mut self, caps: Option<&[f32]>) {
        // (the main line's: a car is on it whenever a table is handed out)
        self.use_route(0);
        self.cap = caps.filter(|c| c.len() == self.n()).map(<[f32]>::to_vec).unwrap_or_default();
        // (a new table: what was known of the old one's margin goes with it)
        self.slip_ahead.clear();
    }

    /// RIVALS (#592): the slip angles (degrees, one per node of the main line) the car had alone on its practice table
    /// (`practice::parse_slip`), after `set_caps`: at each node the largest over the `PACE_SLIP_AHEAD` metres ahead is
    /// kept, so a driver whose pace is above the table's (`pace_room`) is held to it already on the way into a bend
    /// where the table is at the grip's limit. `None` (or a slip of another node count) = unknown: the pace goes
    /// unchecked.
    pub fn set_slip(&mut self, slip: Option<&[f32]>) {
        self.use_route(0);
        let n = self.n();
        self.slip_ahead = match slip.filter(|s| s.len() == n && n > 0) {
            Some(slip) => {
                let reach = PACE_SLIP_AHEAD.get().max(0.0);
                (0..n)
                    .map(|i| {
                        let mut most = 0.0f32;
                        for d in 0..n {
                            let j = (i + d) % n;
                            if d > 0 && (self.arc[j] - self.arc[i]).rem_euclid(self.ring_m) > reach {
                                break;
                            }
                            most = most.max(slip[j]);
                        }
                        most
                    })
                    .collect()
            }
            None => Vec::new(),
        };
    }

    /// RIVALS (#577): the metres the car has driven since the start (`race::Progress::distance`), for the cars around
    /// to tell a lapping car from one on the same lap. Set once a frame; nothing in the original's code reads it.
    pub fn set_race_m(&mut self, m: f32) {
        self.race_m = m;
    }

    pub fn character(&self) -> &Character {
        &self.character
    }

    /// RIVALS: the racecraft layer's state (the mode, what the car saw, the plan it made); only live under Rivals.
    pub fn racecraft(&self) -> &Racecraft {
        &self.racecraft
    }

    /// `ai` is the 11-float difficulty vector (AI1..3 / AID0..3); `mass` sets the planning
    /// deceleration −28000/mass (0x408d74).
    pub fn new(line: &RacingLine, ai: &[f32; 11], mass: f32, temper: Temper, slot: usize, width: f32, length: f32) -> GameAi {
        let corners = line
            .corners
            .iter()
            .map(|c| {
                let k = 1.0 - c.min_radius.abs() * 0.0015;
                CornerParams { gain: 0.5 * k, damp: 3.9 / k, ff: k * ai[9], learn: 1.0, min_radius: c.min_radius }
            })
            .collect();
        // RIVALS: metres along the line at each node, and the ring's length (the last node back to node 0 included)
        let seg = |a: usize, b: usize| {
            let (p, q) = (&line.nodes[a], &line.nodes[b]);
            ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt()
        };
        let mut arc = Vec::with_capacity(line.nodes.len());
        for i in 0..line.nodes.len() {
            arc.push(if i == 0 { 0.0 } else { arc[i - 1] + seg(i - 1, i) });
        }
        let ring_m = arc.last().map_or(0.0, |&a| a + seg(line.nodes.len() - 1, 0)).max(1.0);
        // RIVALS (phase 5): the curvature of the path through the nodes
        let nn = line.nodes.len();
        let curve = (0..nn)
            .map(|i| {
                let at = |j: usize| (f64::from(line.nodes[j].x), f64::from(line.nodes[j].z));
                let (a, b, c) = (at((i + nn - CURVE_SPAN % nn.max(1)) % nn.max(1)), at(i), at((i + CURVE_SPAN) % nn.max(1)));
                let (ab, bc, ac) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1), (c.0 - a.0, c.1 - a.1));
                let den = ab.0.hypot(ab.1) * bc.0.hypot(bc.1) * ac.0.hypot(ac.1);
                // x right, z forward: a right turn has a negative cross product
                if den < 1e-9 { 0.0 } else { (-2.0 * (ab.0 * bc.1 - ab.1 * bc.0) / den) as f32 }
            })
            .collect();
        // RIVALS (phase 5): crests, from the nodes' slope (the direction's vertical part over its ground part)
        let curve: Vec<f32> = curve;
        let slope: Vec<f32> = line.nodes.iter().map(|q| q.dir[1] / q.dir[0].hypot(q.dir[2]).max(1e-6)).collect();
        let crest: Vec<f32> = (0..nn)
            .map(|i| {
                let (a, b) = ((i + nn - CREST_SPAN % nn.max(1)) % nn.max(1), (i + CREST_SPAN) % nn.max(1));
                // not across the ring's closing segment (its length is not in the node spacing)
                if b < a { 0.0 } else { (-(slope[b] - slope[a]) / (arc[b] - arc[a]).max(1.0)).max(0.0) }
            })
            .collect();
        let land = CREST_LAND.get().max(1.0);
        let bend_ahead: Vec<f32> = (0..nn)
            .map(|i| {
                let mut k = 0.0f32;
                let mut j = i;
                let mut d = 0.0;
                while d < land && j < i + nn / 2 {
                    // (the line's own radius counts as well as the path through its nodes)
                    let r = line.nodes[j % nn].radius;
                    k = k.max(curve[j % nn].abs()).max(if r != 0.0 { 1.0 / r.abs() } else { 0.0 });
                    d += if (j + 1) % nn == 0 { 1.0 } else { (arc[(j + 1) % nn] - arc[j % nn]).max(0.1) };
                    j += 1;
                }
                k
            })
            .collect();
        let mut s = GameAi {
            arc,
            ring_m,
            curve,
            crest,
            bend_ahead,
            cap: Vec::new(),
            slip_ahead: Vec::new(),
            ground: Vec::new(),
            walls: Vec::new(),
            lift: Vec::new(),
            x: line.nodes.iter().map(|n| n.x).collect(),
            z: line.nodes.iter().map(|n| n.z).collect(),
            wl: line.nodes.iter().map(|n| n.w_left).collect(),
            wr: line.nodes.iter().map(|n| n.w_right).collect(),
            dir: line.nodes.iter().map(|n| (n.dir[0], n.dir[2])).collect(),
            radius: line.nodes.iter().map(|n| n.radius).collect(),
            corner_of: line.nodes.iter().map(|n| n.corner.max(0) as usize).collect(),
            corners,
            a8: ai[8],
            a9: ai[9],
            hack29: line.corners.get(29).is_some_and(|c| c.min_radius > 150.0 && c.min_radius < 151.0),
            slot,
            width,
            length,
            node: 0,
            pos: (0.0, 0.0),
            look: 0,
            brake_window: 0,
            lane: 0.0,
            side_lock: 0.0,
            lat_prev: 0.0,
            ramp: 1.0, // 0x4090f6
            reverse: false,
            reverse_t: 0.0,
            recover: false,
            recover_try: 0,
            recover_aim: 0,
            mood: [temper.aggression * 0.5, temper.eagerness * 0.5, 0.25],
            temper,
            rng: (slot as u32 + 1).wrapping_mul(2_654_435_761).wrapping_add(1),
            decel: -28000.0 / mass,
            offset: 0.0,
            speed: 0.0,
            align: 1.0,
            lat_vel: 0.0,
            speed_cap: NO_LIMIT.get(),
            style: AiStyle::Classic,
            character: Character::default(),
            racecraft: Racecraft::new(&Character::default()),
            headroom: 1.0,
            form: 0.0,
            wet: false,
            wet_corner: 1.0,
            wet_brake: 1.0,
            rain: [1.0; 2],
            hover_k: [1.0; 2],
            cover: Cover::default(),
            water: Water::default(),
            raw_steer: 0.0,
            terms: AiTerms::default(),
            boost_override: None,
            lane_override: None,
            mood_override: None,
            race_m: 0.0,
            steered: false,
            alts: Vec::new(),
            main_arc: Vec::new(),
            main_ring: 0.0,
            route: 0,
            route_rolled: 0,
            routes_taken: 0,
            route_force: None,
            hold_k: 1.0,
            pull_k: 1.0,
            surfaces: Vec::new(),
            sheltered: Vec::new(),
        };
        s.node = 0;
        s.look = 0;
        s
    }

    fn n(&self) -> usize {
        self.x.len()
    }

    /// Watcom-style rand(): 15-bit LCG.
    fn rand(&mut self) -> u32 {
        watcom_rand(&mut self.rng)
    }

    fn corner(&self, node: usize) -> &CornerParams {
        &self.corners[self.corner_of[node % self.n()].min(self.corners.len() - 1)]
    }

    /// The corner boost is on: `mood1 > 1 − Eagerness` (unless a diagnosis forces it).
    fn boosted(&self) -> bool {
        self.boost_override.unwrap_or(1.0 - self.temper.eagerness < self.mood[1])
    }

    /// Target speed at a node (m/s); straights return NO_LIMIT.
    fn target(&self, node: usize) -> f32 {
        let r = self.radius[node % self.n()];
        if r == 0.0 {
            return self.speed_cap;
        }
        // RIVALS (phase 5): the original's law with the driver's steady corner factor in place of the boost its mood
        // switches, times the pace its racecraft plans
        if self.style == AiStyle::Rivals {
            return self.limit(node % self.n()).min(self.speed_cap);
        }
        let boost = if self.boosted() { CORNER_BOOST.get() } else { 1.0 };
        let l = self.corner(node).learn;
        // CLASSIC 0x4086b1..0x4086c3: a corner's target is not capped; the look-ahead ranks the nodes of a fast corner
        // (R > ~380 m on Hard) by their real targets and lands on its tightest node, not its first [O, #403 Phase 4]
        let v = (r.abs() * boost * G_AI.get() * self.a8 * l * l).sqrt();
        // Rain (#640, our design): the corner at the wet grip's speed; #736: less of it under cover; #744: less in water
        if self.wet {
            self.water_corner(node % self.n(), v * self.corner_factor(node % self.n()))
        } else {
            v
        }
    }

    /// RIVALS (phase 5): the driver's factor on the corner speed law at `node`: the corner's practised factor (or
    /// `CORNER_BASE`), less what a driver short of eagerness gives away. Steady: no mood switches it.
    fn corner_k(&self, node: usize) -> f32 {
        let learn = self.corner(node).learn;
        let base = if learn == 1.0 { CORNER_BASE.get() } else { learn };
        base * (1.0 - EAGER_SPREAD.get() * (1.0 - self.temper.eagerness.clamp(0.0, 1.0)))
    }

    /// RIVALS (phase 5): the speed the line allows at node `j` (m/s; `f32::MAX` = any).
    /// - On a practised track: the table's speed at the share this driver and this level drive it at (`pace_k`).
    /// - Else: in a bend the original's law with the driver's steady factor (`corner_k`) and the pace its racecraft
    ///   plans, less over a crest (the wheels carry `1 - v^2 x crest / g` of the weight, and the grip goes with it);
    ///   and a crest with a bend in its landing zone is taken on the ground: at `CREST_KEEP` of the take-off speed,
    ///   which is where the weight (gravity and the downforce `0.05 v`) is all the crest takes,
    ///   `v^2 x crest = g + 0.05 v`.
    fn limit(&self, j: usize) -> f32 {
        let law = || self.model_speed(j, self.corner_k(j) * self.racecraft.plan.pace);
        let (v, capped) = if let Some(&cap) = self.cap.get(j) {
            if cap < f32::MAX {
                (cap * self.pace_room(j, self.pace_k()), true)
            } else {
                return f32::MAX;
            }
        } else {
            (law(), false)
        };
        // Rain (#640, our design): the practised (dry) speeds and the law's at the wet grip's share
        if self.wet && v < f32::MAX {
            let k = self.corner_factor(j);
            let v = v * k;
            // #744: less in water, from the grip's limit: a practised speed below the law's has that room to spare
            if self.water.float.get(j).is_some_and(|&f| f > 0.0) {
                let grip = if capped { v.max(law() * k) } else { v };
                return v.min(self.water_corner(j, grip));
            }
            v
        } else {
            v
        }
    }

    /// RIVALS (phase 5): the speed the corner speed law with the factor `k` and the crest rule allow at node `j`
    /// (`limit`'s second case; also where a track's practice starts from, `practice::start_caps`).
    pub fn model_speed(&self, j: usize, k: f32) -> f32 {
        let (r, crest) = (self.radius[j], self.crest[j]);
        let mut vc = f32::MAX;
        if r != 0.0 {
            let mut v2 = r.abs() * G_AI.get() * self.a8 * k * k;
            if crest > 0.0 {
                v2 /= 1.0 + v2 * crest / CREST_G.get().max(1.0);
            }
            vc = v2.sqrt();
        }
        if crest > 0.0 && self.bend_ahead[j] > 1.0 / CREST_FREE.get().max(1.0) {
            let h = DOWNFORCE_PER_SPEED * 0.5 / crest;
            vc = vc.min((h + (h * h + CREST_G.get().max(1.0) / crest).sqrt()) * CREST_KEEP.get());
        }
        vc
    }

    /// RIVALS (phase 5): the share of a practised speed this car drives: what a driver short of eagerness gives away
    /// (`EAGER_SPREAD`), the pace its racecraft plans, and the level (the table is the Hard level's; a lower level's
    /// corner speed law is lower by `headroom`).
    fn pace_k(&self) -> f32 {
        (1.0 - EAGER_SPREAD.get() * (1.0 - self.temper.eagerness.clamp(0.0, 1.0))) * self.racecraft.plan.pace / self.headroom.max(0.5)
    }

    /// RIVALS (#592): the share `k` of the table's speed (`pace_k`) a driver may plan at node `j`: all of it where the
    /// car had margin alone on its table (the slip ahead `PACE_SLIP_FREE` or less), no more than the table's own speed
    /// where it was at the grip's limit (`PACE_SLIP_FULL` or more), in between in proportion. Only the part above 1
    /// (a quick driver's pace, an attacker's push) is held back: a driver below the table keeps its share everywhere.
    /// The table is a lone car's at the full pace; a quicker car slid off where the lone one was at 6 degrees [O,
    /// #592: OkkunSpeedway's S, Olympos' left-hander at 2784-2810].
    fn pace_room(&self, j: usize, k: f32) -> f32 {
        let Some(&slip) = self.slip_ahead.get(j).filter(|_| k > 1.0) else { return k };
        let (free, full) = (PACE_SLIP_FREE.get(), PACE_SLIP_FULL.get());
        let room = if full > free { ((full - slip) / (full - free)).clamp(0.0, 1.0) } else if slip < full { 1.0 } else { 0.0 };
        1.0 + (k - 1.0) * room
    }

    /// RIVALS (phase 5): the deceleration the driver plans its braking with (m/s^2, positive).
    fn brake_plan(&self) -> f32 {
        (-self.decel_plan() * BRAKE_PLAN.get()).max(1.0)
    }

    /// RIVALS (phase 5): the speed the car may have at node `i` so that every corner ahead is reached at its own speed
    /// when braked for at `brake_plan`: the least of `sqrt(v_corner^2 + 2 b d)` over the corner nodes within a braking
    /// distance, `d` the metres to the node (round the ring, the closing segment counted) less the pedal's lead. An
    /// attacker's `brake_bias` (nodes) moves a corner further off, by at most half its braking distance; a negative one
    /// (an early brake) brings it nearer. `f32::MAX` with no corner in reach. "Corner" is any node with a `limit`: a
    /// bend, a crest before one, a practised cap on a straight.
    fn allowed(&self, i: usize, v: f32) -> f32 {
        let n = self.n();
        let b = self.brake_plan();
        let lead = PEDAL_LEAD.get() * v.max(0.0);
        let bias = self.racecraft.plan.brake_bias;
        // (#744: through water the braking can be weaker: the corners from as far as the weakest takes)
        let reach = if self.water.float.is_empty() { b } else { b * self.water_reach() };
        let span = ((v * v * 0.5 / reach + lead + bias.abs()) as usize + 10).min(n / 2);
        let mut allow = f32::MAX;
        // (#736: `span` counts with the wet braking, the longest)
        for k in 0..span {
            let j = (i + k) % n;
            let vc = self.limit(j);
            if vc >= allow {
                continue;
            }
            // #736: part of the way under cover, the braking is the mean over the metres from here to there
            // #744: and part of it through water, less the float's share of the brake
            let b = self.brake_to(i, j, v).unwrap_or(b);
            let mut d = (self.arc[j] - self.arc[i]).rem_euclid(self.ring_m) - lead;
            if bias != 0.0 {
                let w = ((v * v - vc * vc) * 0.5 / b).max(0.0);
                d += bias.clamp(-w, w * 0.5);
            }
            allow = allow.min((vc * vc + 2.0 * b * d.max(0.0)).sqrt());
        }
        allow
    }

    /// The braking window the pedal uses (nodes): the planned one (A+0x60). RIVALS: an attacker brakes later, the window
    /// opens `brake_bias` nodes further on, never by more than half of it, so the corner is still braked for; a driver's
    /// early brake (a negative bias) opens it sooner, by at most the window again.
    fn window(&self) -> i32 {
        let mut window = self.brake_window;
        if self.style == AiStyle::Rivals {
            let w = window.max(0);
            window -= (self.racecraft.plan.brake_bias as i32).clamp(-w, w / 2);
        }
        window
    }

    /// Nodes needed to change speed from `v` to `vt` at the planning deceleration.
    fn nodes_to(&self, vt: f32, v: f32) -> i32 {
        if self.style == AiStyle::Rivals {
            // RIVALS (phase 5): the racecraft layer's braking points are the pedal's (`allowed`)
            return window_nodes(vt * vt, v, -self.brake_plan());
        }
        window_nodes(vt * vt, v, self.decel_plan())
    }

    /// Rain (#736): the braking `brake_plan` as the mean over the metres from node `i` to node `j`, where cover lies on
    /// the line; `None` without any (or at no distance): the plan is the same everywhere then. #744: where water stands
    /// on the line, less the float's share of the brake at the car's speed `v` (`water_g`: an upper bound, the car slows).
    fn brake_to(&self, i: usize, j: usize, v: f32) -> Option<f32> {
        if !self.planned_by_node() || i == j {
            return None;
        }
        let metres = (self.arc[j] - self.arc[i]).rem_euclid(self.ring_m).max(0.01);
        let mut k = if self.cover.open.is_empty() { self.wet_brake } else { Cover::span(&self.cover.metres, i, j) as f32 / metres };
        if !self.water.float.is_empty() {
            k -= self.water_g(v) * (Cover::span(&self.water.metres, i, j) as f32 / metres);
        }
        Some((-self.decel * k * BRAKE_PLAN.get()).max(1.0))
    }

    /// Rain (#736, #744): the braking differs node by node along the line (cover or water on it).
    fn planned_by_node(&self) -> bool {
        !self.cover.open.is_empty() || !self.water.float.is_empty()
    }

    /// Nodes needed to change speed from `v` to `vt` at node `j`: `nodes_to`, and where cover lies on the line (#736) the
    /// nodes before `j` that it takes, each at its own braking.
    fn nodes_before(&self, j: usize, vt: f32, v: f32) -> i32 {
        if !self.planned_by_node() || vt >= v {
            return self.nodes_to(vt, v);
        }
        let unit = if self.style == AiStyle::Rivals { -self.decel * BRAKE_PLAN.get() } else { -self.decel };
        let need = f64::from((v * v - vt * vt) * 0.5 / unit.max(0.01));
        // the most nodes before `j` whose braking does not add up to more than is needed (#744: less the float's share
        // of the brake where water stands)
        let n = self.n();
        let g = if self.water.float.is_empty() { 0.0 } else { f64::from(self.water_g(v)) };
        let span = |from: usize| {
            let k = if self.cover.open.is_empty() { (j + n - from) as f64 % n as f64 * f64::from(self.wet_brake) } else { Cover::span(&self.cover.nodes, from, j) };
            if g > 0.0 { k - g * Cover::span(&self.water.nodes, from, j) } else { k }
        };
        let (mut lo, mut hi) = (0, n - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if span((j + n - mid) % n) <= need {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo as i32
    }

    fn dist2(&self, i: usize, p: (f32, f32)) -> f32 {
        let i = i % self.n();
        (self.x[i] - p.0).powi(2) + (self.z[i] - p.1).powi(2)
    }

    /// Place the tracker on the nearest node (call after (re)spawning). The throttle ramp goes back to 1.0, which is
    /// all a reset does to it: nothing on the reset path (0x45c332, 0x40da34, 0x425910) writes `0x4db1c4[A+0x64]`, and
    /// the wheelspin cut that drops it to 0.5 (0x407d80) never fires for AI cars in Single/League (03-physics 3.2) [O, #487];
    /// it is ported in `drive` for a non-AI-flagged car the AI drives (autopilot, #555).
    pub fn reset(&mut self, car: &Car) {
        // RIVALS (phase 6): a car put back on the track is on the main line
        self.use_route(0);
        self.route_rolled = 0;
        let p = (car.pos.x, car.pos.z);
        self.pos = p;
        self.node = (0..self.n()).min_by(|&a, &b| self.dist2(a, p).total_cmp(&self.dist2(b, p))).unwrap_or(0);
        self.look = self.node;
        self.brake_window = 0;
        self.ramp = 1.0;
        self.lat_vel = 0.0;
        self.reverse = false;
        self.reverse_t = 0.0;
        self.recover = false;
        (self.recover_try, self.recover_aim) = (0, 0);
        self.side_lock = 0.0;
        self.lane = 0.0;
        (self.hold_k, self.pull_k) = (1.0, 1.0);
        // RIVALS: a fresh racecraft state; what the car's attacks came to so far is kept (motorrace --stats), and a car
        // put back on the track after its start does not launch again (`rearm_launch` is the restart's)
        self.racecraft = self.racecraft.respawned(&self.character);
    }

    /// RIVALS: the race starts again from the grid (`Race::restart`, after `reset`): the car launches again.
    pub fn rearm_launch(&mut self) {
        self.racecraft = Racecraft::new(&self.character);
    }

    /// RIVALS: metres along the line of a car at ground position `p` tracked at `node` (`Traffic::s`), in 0..ring.
    fn s_at(&self, node: usize, p: (f32, f32)) -> f32 {
        let (dx, dz) = self.dir[node];
        if self.route == 0 {
            // (summed in this order: the gaps of a race without routes are phase 5's to the bit)
            return (self.arc[node] + (p.0 - self.x[node]) * dx + (p.1 - self.z[node]) * dz).rem_euclid(self.ring_m);
        }
        let along = (p.0 - self.x[node]) * dx + (p.1 - self.z[node]) * dz;
        // RIVALS (phase 6): on a route, the main line's metres: the route's own length is spread over the main line's
        // between the two ends, so gaps to cars on the main line (and the order of the two) read the same on both
        let a = &self.alts[usize::from(self.route) - 1];
        let m = &self.main_arc;
        let at = if (a.from..=a.to).contains(&node) && a.to > a.from {
            m[a.from] + (self.arc[node] - self.arc[a.from]) * (m[a.to] - m[a.from]) / (self.arc[a.to] - self.arc[a.from]).max(1e-3)
        } else {
            m[node]
        };
        (at + along).rem_euclid(self.main_ring)
    }

    /// RIVALS: the length of the ring the gaps are taken round (`Traffic::s`): the main line's, on a route too.
    fn s_ring(&self) -> f32 {
        if self.route == 0 { self.ring_m } else { self.main_ring }
    }

    /// RIVALS: what the racecraft layer is told about the road ahead of node `i` at speed `v` and about the car's state.
    fn road(&self, i: usize, v: f32) -> Road {
        let n = self.n();
        // the least road width over the next `ROAD_AHEAD` seconds of driving
        let (mut wl, mut wr) = (self.wl[i], self.wr[i]);
        for k in 1..((v.max(0.0) * ROAD_AHEAD) as usize).min(n / 2) {
            let j = (i + k) % n;
            (wl, wr) = (wl.min(self.wl[j]), wr.min(self.wr[j]));
        }
        // the same in slices of `ROOM_STEP` seconds out to `ROOM_STEPS` of them (#579): how long a side stays open. A
        // slice past half the ring keeps the one before it
        let per = (v.max(1.0) * ROOM_STEP).max(1.0);
        let mut room = [(self.wl[i], self.wr[i]); ROOM_STEPS];
        for k in 0..ROOM_STEPS {
            let (from, to) = ((k as f32 * per) as usize, ((k + 1) as f32 * per) as usize);
            let mut w = if k > 0 { room[k - 1] } else { room[0] };
            if from < n / 2 {
                w = (f32::MAX, f32::MAX);
                for d in from..to.max(from + 1).min(n / 2) {
                    let j = (i + d) % n;
                    w = (w.0.min(self.wl[j]), w.1.min(self.wr[j]));
                }
            }
            room[k] = w;
        }
        // the corner whose braking point comes first (as the look-ahead ranks them, 0x407d97, but over `CORNER_SIGHT`:
        // the controller's own look only reaches a braking distance, too late to set a pass up)
        let mut corner: Option<(i32, usize, f32)> = None;
        // #598: and where the line next bends (the start leaves the grid column before it)
        let mut bend_in: Option<f32> = None;
        for k in 0..(CORNER_SIGHT.get() as usize).min(n / 2) {
            let j = (i + k) % n;
            if self.radius[j] == 0.0 {
                continue;
            }
            bend_in.get_or_insert(k as f32);
            let vt = self.target(j);
            if vt >= v {
                continue;
            }
            let brake_at = k as i32 - self.nodes_before(j, vt, v);
            if corner.is_none_or(|c| brake_at < c.0) {
                corner = Some((brake_at, j, vt));
            }
        }
        let side = |r: f32| if r > 0.0 { Side::Right } else { Side::Left };
        Road {
            ring: self.s_ring(),
            wl,
            wr,
            room,
            section: self.corner_of[i],
            bend: (self.radius[i] != 0.0).then(|| side(self.radius[i])),
            corner: corner.map(|(brake_at, j, vt)| Approach { id: self.corner_of[j], brake_in: brake_at as f32, speed: vt, inside: side(self.radius[j]) }),
            bend_in,
            push_room: (self.headroom * (1.0 + ATTACK_PUSH_HARD.get()) - 1.0).max(0.0),
            form: self.form,
            upset: self.recover || self.reverse || self.align < 0.5,
            first: None,
        }
    }

    /// RIVALS (#613): turn 1 seen from node `i` on the grid: the first bend within `LAUNCH_SIGHT` that turns the line
    /// `LAUNCH_TURN` or more, from where it turns in to where it ends (straight gaps of up to `BEND_GAP` nodes inside
    /// it, the same way round, are part of it), its apex the node where the line is nearest its inside edge. `None` on a
    /// route or with no such bend. A fast bend counts as much as a slow one: in either the line crosses the road.
    fn first_corner(&self, i: usize) -> Option<FirstCorner> {
        const BEND_GAP: usize = 10;
        let n = self.n();
        if self.route != 0 || n < 4 {
            return None;
        }
        let reach = (LAUNCH_SIGHT.get() as usize).min(n / 2);
        let need = LAUNCH_TURN.get().to_radians();
        let (mut k, mut found) = (0usize, None);
        while k < reach {
            let from = (i + k) % n;
            if self.radius[from] == 0.0 {
                k += 1;
                continue;
            }
            // the bend from here: on while it turns the same way, through short straight gaps
            let sign = self.radius[from].signum();
            let (mut to, mut gap, mut turn, mut d) = (from, 0usize, 0.0f32, 0usize);
            loop {
                let j = (from + d) % n;
                let r = self.radius[j];
                if r * sign > 0.0 {
                    let step = (self.arc[(j + 1) % n] - self.arc[j]).rem_euclid(self.ring_m);
                    (to, gap, turn) = (j, 0, turn + step / r.abs());
                } else {
                    gap += 1;
                    if r != 0.0 || gap > BEND_GAP {
                        break;
                    }
                }
                d += 1;
                if d >= n / 2 {
                    break;
                }
            }
            if turn >= need {
                found = Some((from, to, sign));
                break;
            }
            k += d.max(1);
        }
        let (from, to, sign) = found?;
        let inside = if sign > 0.0 { Side::Right } else { Side::Left };
        let width = |j: usize| if sign > 0.0 { self.wr[j] } else { self.wl[j] };
        let (mut apex, mut radius) = (from, f32::MAX);
        let mut j = from;
        loop {
            if width(j) < width(apex) {
                apex = j;
            }
            if self.radius[j] != 0.0 {
                radius = radius.min(self.radius[j].abs());
            }
            if j == to {
                break;
            }
            j = (j + 1) % n;
        }
        // the inside column's path to the apex, `COVER_ROOM` from the inside edge: its tightest circle through three
        // points `ARC` nodes apart
        const ARC: usize = 8;
        let half = self.width * 0.5 + EDGE_MARGIN.get() + COVER_ROOM.get();
        // the outside column's path: `LAUNCH_ABREAST` further out, kept off the outside edge as `Racecraft` keeps it
        let out_width = |j: usize| if sign > 0.0 { self.wl[j] } else { self.wr[j] };
        let out_most = self.width * 0.5 + EDGE_MARGIN.get();
        let at = |j: usize, outside: bool| {
            let j = j % n;
            // how far inside the line (negative: outside it)
            let mut inward = (width(j) - half).max(0.0);
            if outside {
                inward = (inward - LAUNCH_ABREAST.get()).max(-(out_width(j) - out_most).max(0.0));
            }
            let lane = sign * inward;
            let (dx, dz) = self.dir[j];
            (self.x[j] + lane * dz, self.z[j] - lane * dx)
        };
        let path_radius = |outside: bool| {
            let (mut r, mut j) = (f32::MAX, from);
            loop {
                let (a, b, c) = (at(j + n - ARC, outside), at(j, outside), at(j + ARC, outside));
                let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                if cross.abs() > 1e-3 {
                    let len = |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
                    r = r.min(len(a, b) * len(b, c) * len(a, c) / (2.0 * cross.abs()));
                }
                if j == apex {
                    break;
                }
                j = (j + 1) % n;
            }
            r.min(radius)
        };
        Some(FirstCorner {
            turn_in: self.arc[from],
            apex: self.arc[apex],
            exit: self.arc[to],
            inside,
            radius,
            inside_radius: path_radius(false),
            outside_radius: path_radius(true),
        })
    }

    /// RIVALS (phase 8): the track's surfaces by material index (`World::materials`), for the drivers' model of their
    /// cars (`handling`). `Race` hands them over when it sets the drivers' style.
    pub fn set_surfaces(&mut self, materials: &[Material]) {
        self.surfaces = materials.iter().map(Material::surface).collect();
    }

    /// Rain (#640, our design; the original has no weather): plan the race on the grip of `wet` (`World::wet`) on the
    /// track's surfaces `materials`: the corner speeds of both styles at `sqrt(WET_SLIDE x WET_LATERAL) x AI_WET_CORNER`
    /// of the dry ones, the braking at `WET_BRAKE x AI_WET_BRAKE` of the dry deceleration, and the Rivals model of the car
    /// on the wet surfaces (`Material::wet_surface`). APPROX: every node of the line, paved or not (the wet tracks race
    /// on paved road). A dry race is `set_surfaces` and nothing else: its float operations stay those of before.
    /// The rain is on every node until `set_cover` says where the road is under cover (#736); call that after this.
    ///
    /// CHEAT greatscott (ours, 08 §8.14): `hover` plans on the hovering grip on top, on every surface: the corners at
    /// `sqrt(HOVER_SLIDE x HOVER_LATERAL)` more, the braking at `HOVER_BRAKE` more, the model on `Surface::hovering`.
    pub fn set_weather(&mut self, wet: bool, hover: bool, materials: &[Material]) {
        self.wet = wet || hover;
        self.set_cover(&[], &[]);
        (self.rain, self.hover_k, self.sheltered) = ([1.0; 2], [1.0; 2], Vec::new());
        if wet || hover {
            use crate::car::{HOVER_BRAKE, HOVER_LATERAL, HOVER_SLIDE, WET_BRAKE, WET_LATERAL, WET_SLIDE};
            (self.wet_corner, self.wet_brake) = if wet {
                ((WET_SLIDE.get() * WET_LATERAL.get()).max(0.0).sqrt() * AI_WET_CORNER.get().max(0.0), WET_BRAKE.get().max(0.0) * AI_WET_BRAKE.get().max(0.0))
            } else {
                (1.0, 1.0)
            };
            let surface = if wet { Material::wet_surface } else { Material::surface };
            self.surfaces = materials.iter().map(surface).collect();
            self.rain = [self.wet_corner, self.wet_brake];
            if wet {
                self.sheltered = materials.iter().map(Material::surface).collect();
            }
            if hover {
                self.hover_k = [(HOVER_SLIDE.get() * HOVER_LATERAL.get()).max(0.0).sqrt(), HOVER_BRAKE.get().max(0.0)];
                self.wet_corner *= self.hover_k[0];
                self.wet_brake *= self.hover_k[1];
                self.surfaces.iter_mut().chain(&mut self.sheltered).for_each(|s| *s = s.hovering());
            }
        } else {
            (self.wet_corner, self.wet_brake) = (1.0, 1.0);
            self.set_surfaces(materials);
        }
    }

    /// Rain (#736, our design): how open to the sky the road is at every node of the line (`main`, 0 under cover .. 1
    /// open, `Shelter::open_at`) and of each route's line in `set_routes`' order (`routes`). A node under cover is planned
    /// with the dry corner speed and braking, one in between in proportion: `1 + (rain - 1) x open`. A line all in the open,
    /// an array of another length and a race without rain keep the plan of `set_weather`, float for float. Call it after
    /// `set_weather` and `set_routes`.
    /// The water planned on each line goes with it (its braking sums carry the cover's): the race hands it again
    /// (`set_water`).
    pub fn set_cover(&mut self, main: &[f32], routes: &[Vec<f32>]) {
        let was = self.route;
        self.use_route(0);
        let rain = !self.sheltered.is_empty();
        (self.cover, self.water) = (self.cover_of(main.to_vec(), rain), Water::default());
        for k in 0..self.alts.len() {
            self.use_route(k as u8 + 1);
            (self.cover, self.water) = (self.cover_of(routes.get(k).cloned().unwrap_or_default(), rain), Water::default());
            self.use_route(0);
        }
        self.use_route(was);
    }

    /// Rain (#744 phase 4, our design): how far a tyre would float at full speed (0..1, the car's law on the depth of the
    /// water, `WATER_FLOAT_DEPTH_*`) at every node of the line (`main`) and of each route's line in `set_routes`' order
    /// (`routes`), as the race's water is now (`Race::ai_water`). A corner in water is planned slower
    /// and the braking through it longer, both by the float the car's tyres would have there (`water_corner`,
    /// `brake_to`). A line with no water, an array of another length and a race that is not wet keep the plan of
    /// before, float for float. Call it after `set_cover`, again as the water rises.
    pub fn set_water(&mut self, main: &[f32], routes: &[Vec<f32>]) {
        let was = self.route;
        self.use_route(0);
        self.water = self.water_of(main);
        for k in 0..self.alts.len() {
            self.use_route(k as u8 + 1);
            self.water = self.water_of(routes.get(k).map_or(&[][..], Vec::as_slice));
            self.use_route(0);
        }
        self.use_route(was);
    }

    /// The water of the line the car is on from the float at its nodes (`set_water`).
    fn water_of(&self, float: &[f32]) -> Water {
        if !self.wet || float.len() != self.n() || AI_WATER_FLOAT.get() <= 0.0 {
            return Water::default();
        }
        let float: Vec<f32> = float.iter().map(|&f| f.clamp(0.0, 1.0)).collect();
        if float.iter().all(|&f| f <= 0.0) {
            return Water::default();
        }
        let n = float.len();
        let (mut nodes, mut metres) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (j, &f) in float.iter().enumerate() {
            nodes.push(a);
            metres.push(b);
            let k = f64::from(self.cover.open.get(j).map_or(self.wet_brake, |&o| self.factor(1, o)) * f);
            a += k;
            b += k * f64::from(self.step_m(j));
        }
        nodes.push(a);
        metres.push(b);
        Water { float, nodes, metres }
    }

    /// The nodes of the line the car follows that stand in water deep enough to float a tyre (tests).
    #[cfg(test)]
    pub(crate) fn water_nodes(&self) -> usize {
        self.water.float.iter().filter(|&&f| f > 0.0).count()
    }

    /// Rain (#744): the share of the grip a tyre at full float loses at the speed `v`, as the plan counts it: the car's
    /// float law on the speed (`WATER_FLOAT_SPEED_*`) times `WATER_FLOAT_GRIP` and the margin `AI_WATER_FLOAT`. Times a
    /// node's `Water::float` it is that node's.
    fn water_g(&self, v: f32) -> f32 {
        use crate::car::{WATER_FLOAT_GRIP, WATER_FLOAT_SPEED_HI, WATER_FLOAT_SPEED_LO};
        (WATER_FLOAT_GRIP.get() * AI_WATER_FLOAT.get()).clamp(0.0, 0.95) * crate::car::smoothstep(WATER_FLOAT_SPEED_LO.get(), WATER_FLOAT_SPEED_HI.get(), v)
    }

    /// Rain (#744): the share of the planned braking the deepest water leaves at worst (the look-ahead's reach).
    fn water_reach(&self) -> f32 {
        use crate::car::WATER_FLOAT_GRIP;
        1.0 - (WATER_FLOAT_GRIP.get() * AI_WATER_FLOAT.get()).clamp(0.0, 0.95)
    }

    /// Rain (#744 phase 4, our design): the corner speed `v` (m/s, planned on the wet road) at node `j` with the water
    /// standing there: the speed `u` at which the float's grip loss is what the corner leaves, `u = v (1 - g(u))`
    /// (the float scales the slide limit and the sideways retention alike, and the corner speed goes with both:
    /// `sqrt((1 - g)^2)`). `u` rises with `v` and is found by halving; `v` itself where no water stands.
    /// Only in a bend (`radius` not 0): on a straight the grip does not set the speed, and a float costs none of it.
    fn water_corner(&self, j: usize, v: f32) -> f32 {
        let f = self.water.float.get(j).copied().unwrap_or(0.0);
        if f <= 0.0 || v >= f32::MAX || self.radius[j] == 0.0 {
            return v;
        }
        let (mut lo, mut hi) = (0.0f32, v);
        for _ in 0..14 {
            let u = 0.5 * (lo + hi);
            if u <= v * (1.0 - f * self.water_g(u)) {
                lo = u;
            } else {
                hi = u;
            }
        }
        lo
    }

    /// The nodes of the line the car follows that are planned as covered in part or in full (tests).
    #[cfg(test)]
    pub(crate) fn covered_nodes(&self) -> usize {
        self.cover.open.iter().filter(|&&o| o < 1.0).count()
    }

    /// The cover of the line the car is on from the open share at its nodes (`set_cover`).
    fn cover_of(&self, open: Vec<f32>, rain: bool) -> Cover {
        if !rain || open.len() != self.n() {
            return Cover::default();
        }
        // the wettest within `AI_COVER_REACH` along the line, either way
        let (n, reach) = (open.len(), AI_COVER_REACH.get().max(0.0));
        let open: Vec<f32> = (0..n)
            .map(|j| {
                let mut most = open[j];
                for forward in [true, false] {
                    let (mut k, mut d) = (j, 0.0);
                    for _ in 0..n / 2 {
                        let next = if forward { (k + 1) % n } else { (k + n - 1) % n };
                        d += self.step_m(if forward { k } else { next });
                        if d > reach {
                            break;
                        }
                        (k, most) = (next, most.max(open[next]));
                    }
                }
                most
            })
            .collect();
        if open.iter().all(|&o| o >= 1.0) {
            return Cover::default();
        }
        let (mut nodes, mut metres) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (j, &o) in open.iter().enumerate() {
            nodes.push(a);
            metres.push(b);
            let k = f64::from(self.factor(1, o));
            a += k;
            b += k * f64::from(self.step_m(j));
        }
        nodes.push(a);
        metres.push(b);
        Cover { open, nodes, metres }
    }

    /// The factor on the corner speed (`which` 0) or the braking (1) of a wet or hovering race where the road is `open`.
    fn factor(&self, which: usize, open: f32) -> f32 {
        if open < 1.0 {
            (1.0 + (self.rain[which] - 1.0) * open.max(0.0)) * self.hover_k[which]
        } else {
            [self.wet_corner, self.wet_brake][which]
        }
    }

    /// The factor on the corner speed at node `j` of a wet or hovering race.
    fn corner_factor(&self, j: usize) -> f32 {
        self.cover.open.get(j).map_or(self.wet_corner, |&o| self.factor(0, o))
    }

    /// Rain (#640): the AI's braking deceleration as it plans with it (the car's `decel`, negative; `wet_brake` of it
    /// in a wet race).
    fn decel_plan(&self) -> f32 {
        if self.wet {
            self.decel * self.wet_brake
        } else {
            self.decel
        }
    }

    /// RIVALS (phase 8): how the car answers the wheel on the ground under its wheels (`CarParams::handling`; with no
    /// wheel down or no surfaces known: on the surface the game's code defaults to). #736: a wheel under cover in a wet
    /// race is on the surface without the rain, one in between in proportion (`Car::wheel_open`).
    fn handling(&self, car: &Car, h: f32) -> Handling {
        let on = car.wheel_mat.iter().zip(car.wheel_open).filter_map(|(m, open)| {
            let m = (*m)?;
            let s = *self.surfaces.get(m)?;
            Some(match self.sheltered.get(m) {
                Some(dry) if open < 1.0 => dry.mix(s, open),
                _ => s,
            })
        });
        let s = Surface::mean(on).unwrap_or_else(|| Material::default().surface());
        car.p.handling(h, &s)
    }

    /// The metres from node `j` to the next one (the ring's closing step after the last).
    fn step_m(&self, j: usize) -> f32 {
        let k = (j + 1) % self.n();
        (if k == 0 { self.ring_m - self.arc[j] } else { self.arc[k] - self.arc[j] }).max(0.01)
    }

    /// RIVALS (phase 8): the line's curvature `d` metres ahead of node `i` (1/m, positive = a right turn).
    fn curve_ahead(&self, i: usize, d: f32) -> f32 {
        let n = self.n();
        let (mut j, mut left) = (i % n, d.max(0.0));
        for _ in 0..n {
            let (k, step) = ((j + 1) % n, self.step_m(j));
            if left <= step {
                return self.curve[j] + (self.curve[k] - self.curve[j]) * (left / step);
            }
            (j, left) = (k, left - step);
        }
        self.curve[j]
    }

    /// RIVALS (phase 8): the flight a car at node `i` and speed `v` is about to make, if its wheels leave the ground
    /// within `sight` seconds (`ballistic` from the first node, from `FLIGHT_BEHIND` behind the car on, that throws a car
    /// of this speed off and whose landing is still ahead). `None` without the ground's heights (`set_ground`).
    pub fn flight_ahead(&self, i: usize, v: f32, sight: f32) -> Option<Flight> {
        let n = self.n();
        if self.lift.len() != n || self.ground.len() != n || v < LIFT_V.0 || sight <= 0.0 {
            return None;
        }
        let step = |q: usize| self.step_m(q);
        let (mut j, mut d) = (i % n, 0.0f32);
        while d > -FLIGHT_BEHIND {
            j = (j + n - 1) % n;
            d -= self.step_m(j);
        }
        for _ in 0..n {
            if self.lift[j] <= v {
                if let Some((l, k, to_lift, flown)) = ballistic(&self.ground, &step, j, v) {
                    let off = d + to_lift;
                    if off > sight * v {
                        return None;
                    }
                    if off + flown > 0.0 {
                        let ((ax, az), (bx, bz)) = (self.dir[l], self.dir[k]);
                        // (x right, z forward: `b` to the right of `a` is a right turn)
                        let turn = (bx * az - bz * ax).atan2(ax * bx + az * bz);
                        let (cx, cz) = (self.x[k] - self.x[l], self.z[k] - self.z[l]);
                        let aim = (cx * az - cz * ax).atan2(cx * ax + cz * az);
                        return Some(Flight { off_in: off.max(0.0) / v, air: flown / v, turn, aim });
                    }
                }
            }
            d += self.step_m(j);
            if d > sight * v {
                break;
            }
            j = (j + 1) % n;
        }
        None
    }

    /// RIVALS (phase 8; design, not RE): the steering of a Rivals driver. It decides how fast the car should be turning
    /// and turns the wheel by what its own car needs for that (`handling`: the turning rate at full lock, the two lags,
    /// the slide limit):
    /// - the bend: the line's curvature where the car will be once its path has answered the wheel, times its speed;
    /// - the correction: a pull to the lane and a turn against the heading error (the path's direction against the
    ///   lane's, which may be moving), set by a natural frequency and a damping ratio that hold at every speed, and
    ///   limited to `HOLD_ACC` of sideways acceleration;
    /// - a flight ahead (`flight_ahead`): in the air the tyres do nothing, the car flies straight and its body keeps
    ///   the turning rate it took off with; when it comes down its path swings to where the nose points. So from
    ///   `CREST_SETTLE` before the take-off the driver stops chasing its lane and turns the car's path, little by
    ///   little, the way that brings it down on its lane; from `CREST_STILL` before it the hands are still at the
    ///   turning rate that brings the nose round to the line's direction by the landing (never further than the tyres
    ///   take up without a slide); and once the wheels are down the correction comes back over `LAND_EASE`;
    /// - never more turning than `SLIDE_SHARE` of what would start a slide.
    #[allow(clippy::too_many_arguments)]
    fn steer_rivals(&mut self, car: &Car, h: f32, i: usize, v: f32, off: f32, lat_vel: f32, lane_vel: f32) -> f32 {
        let m = self.handling(car, h);
        let speed = v.abs().max(HOLD_SPEED.get().max(1.0));
        let lead = STEER_LEAD.get() * (m.yaw_lag + m.slip_lag) + 0.5 * h;
        let mut w_bend = STEER_FF.get() * self.curve_ahead(i, lead * v.max(0.0)) * v.max(0.0);
        let w_most = SLIDE_SHARE.get() * m.slide_rate(v);
        // the flight ahead, and the air. A short hop needs little of this: the windows are no longer than the flight
        // (half of it for the still hands)
        let flight = self.flight_ahead(i, v, CREST_SETTLE.get().max(CREST_STILL.get()));
        let air = car.wheel_contact.iter().filter(|&&c| c).count() < 3;
        let (settle_s, still_s) = flight.map_or((0.0, 0.0), |f| (CREST_SETTLE.get().min(2.0 * f.air), CREST_STILL.get().min(0.5 * f.air)));
        let still = air || flight.is_some_and(|f| f.off_in <= still_s);
        let settle = still || flight.is_some_and(|f| f.off_in <= settle_s);
        let ease = h / LAND_EASE.get().max(h);
        self.hold_k = if still { 0.0 } else { (self.hold_k + ease).min(1.0) };
        self.pull_k = if settle { 0.0 } else { (self.pull_k + ease).min(1.0) };
        // the path's direction against the line's at the car (rad, positive = heading right of it), and where it
        // should be heading: along the lane as it moves; before a take-off, more and more the way that brings the car
        // down on its lane, as far as the road has room on that side
        let rate = HOLD_RATE.get();
        let mut heading = (lat_vel - lane_vel * self.pull_k) / speed;
        if let Some(f) = flight.filter(|_| settle && !air) {
            let room = (if f.aim > 0.0 { self.wr[i] - off } else { self.wl[i] + off } - 0.5 * self.width - AIM_MARGIN).max(0.0);
            let most = 2.0 * room / (v.abs() * settle_s).max(1.0);
            let share = ((settle_s - f.off_in) / (settle_s - still_s).max(0.05)).clamp(0.0, 1.0);
            heading = lat_vel / speed - f.aim.clamp(-most, most) * share;
            if still {
                // the nose round to the line's direction by the landing, as far as the tyres take it up: the angle at
                // which the car would land sliding, less what the bend it is in already puts between nose and path
                let slip = w_bend.abs() * (v.abs() - m.push / m.turn).max(0.0) * m.slip_time;
                let room = (SLIDE_SHARE.get() * m.slide_speed - slip).max(0.0) / v.abs().max(1.0);
                // #600: from where the nose points now (against the line at the car), not from the line: the path's
                // angle less the slip. The path flies straight, so the nose lands within `room` of it. A car that
                // takes off already turned (the settle's aim, a bend's yaw) or lands into the next take-off (NeoCity
                // 2045 -> 2053, no ground between to correct on) otherwise lands crooked and its path swings away.
                // Not over a hop (`FLIGHT_NOSE_AIR`): the angle over a short time in the air is a sharp turn at the
                // take-off, which the tyres take up better after the landing [O: NeoCity's hop at 2976 before the bend]
                let k = if f.air < FLIGHT_NOSE_AIR.get() { 0.0 } else { FLIGHT_NOSE.get() };
                let path = k * lat_vel / speed;
                let nose = path - k * car.vel.x.atan2(car.vel.z.abs().max(0.1));
                w_bend = FLIGHT_TURN.get() * (f.turn.clamp(path - room, path + room) - nose) / f.air.max(0.05);
            }
        }
        let pull = rate * rate / speed * (self.lane - off) * self.pull_k;
        let turn_in = 2.0 * HOLD_DAMP.get() * rate * heading;
        let most = HOLD_ACC.get() / speed;
        let w_fix = (pull - turn_in).clamp(-most, most) * self.hold_k;
        // #599: the edge guard
        let w_guard = self.edge_guard(i, v, off, lat_vel) * self.hold_k;
        let w = (w_bend + w_fix + w_guard).clamp(-w_most, w_most);
        self.terms.lane_k = rate * rate / speed * self.pull_k * self.hold_k / m.turn;
        (self.terms.lane_term, self.terms.damp, self.terms.ff) = (pull * self.hold_k / m.turn, turn_in * self.hold_k / m.turn, w_bend / m.turn);
        (self.terms.turn, self.terms.w_bend, self.terms.w_fix, self.terms.w_most, self.terms.w_guard) = (m.turn, w_bend, w_fix, w_most, w_guard);
        (self.terms.hold, self.terms.pull, self.terms.flight) = (self.hold_k, self.pull_k, flight);
        w / m.turn
    }

    /// RIVALS (#599): the turning rate (rad/s, positive = right) that keeps the car's side off a wall: where the offset
    /// at its present sideways rate puts the side past the nearest wall of the next `EDGE_GUARD_T` seconds of road
    /// (`set_walls`, less `EDGE_GUARD_MARGIN`), the turn that takes the excess back within that time (`2 x / (v T^2)`).
    /// 0 short of it, on a route, with no walls known.
    fn edge_guard(&self, i: usize, v: f32, off: f32, lat_vel: f32) -> f32 {
        let t = EDGE_GUARD_T.get();
        let n = self.n();
        if t <= 0.0 || v < HOLD_SPEED.get() || self.route != 0 || self.walls.len() != n {
            return 0.0;
        }
        let [mut wl, mut wr] = self.walls[i % n];
        let (mut j, mut d) = (i % n, 0.0f32);
        while d < v * t {
            d += self.step_m(j);
            j = (j + 1) % n;
            (wl, wr) = (wl.min(self.walls[j][0]), wr.min(self.walls[j][1]));
        }
        let half = 0.5 * self.width + EDGE_GUARD_MARGIN.get();
        let (lo, hi) = (half - wl, wr - half);
        // no wall in reach, or the walls closer together than the car's room: the lane hold's alone
        if (wl == f32::MAX && wr == f32::MAX) || lo > hi {
            return 0.0;
        }
        let at = off + lat_vel * t;
        let over = if at < lo { at - lo } else if at > hi { at - hi } else { 0.0 };
        -2.0 * over / (v * t * t)
    }

    /// How far the car's side is past the road edge at its node (m, 0 on the road), the car taken as the traffic width:
    /// `motorrace --stats` (#579). Either style; reads only what the tracker keeps.
    pub fn off_road(&self) -> f32 {
        let i = self.node % self.n();
        let half = self.width * 0.5;
        (self.offset + half - self.wr[i]).max(half - self.offset - self.wl[i]).max(0.0)
    }

    /// What the other cars see of this one.
    pub fn traffic(&self) -> Traffic {
        Traffic { slot: self.slot, node: self.node, offset: self.offset, lane: self.lane, speed: self.speed, width: self.width, length: self.length, align: self.align, s: self.s_at(self.node, self.pos), race_m: self.race_m, steered: self.steered, pos: self.pos, route: self.route }
    }

    /// Lap-independent progress (node index) used by the race order sort.
    pub fn node(&self) -> usize {
        self.node
    }

    /// The sort key of the AI step's prepass (0x40781e..0x40788b): the tracked node, then the
    /// car's projection on that node's direction, both as of its last tick [O]. The cars are
    /// walked from the largest key down.
    pub fn order_key(&self) -> (usize, f32) {
        let (dx, dz) = self.dir[self.node];
        (self.node, (self.pos.0 - self.x[self.node]) * dx + (self.pos.1 - self.z[self.node]) * dz)
    }

    /// The tracking part of an AI tick: node, speed, alignment and offset (0x40789d..0x407ac0).
    /// Returns the car's heading on the ground `(hx, hz)` and the signed offset from the line.
    fn track_node(&mut self, car: &Car) -> (f32, f32, f32) {
        let n = self.n();
        let p = (car.pos.x, car.pos.z);
        self.pos = p;
        let fwd = car.rot * Vec3::Z;
        let hl = (fwd.x * fwd.x + fwd.z * fwd.z).sqrt().max(1e-6);
        let (hx, hz) = (fwd.x / hl, fwd.z / hl);
        self.speed = car.vel.z;

        // node tracking (0x4079xx): step towards whichever neighbour is closer
        for _ in 0..256 {
            let here = self.dist2(self.node, p);
            // leaving the look-ahead node moves it along, in either direction (0x4079f0); the
            // throttle ramp is not touched here
            if self.dist2(self.node + 1, p) < here {
                self.node = (self.node + 1) % n;
                if self.look == (self.node + n - 1) % n {
                    self.look = self.node;
                }
            } else if self.dist2(self.node + n - 1, p) < here {
                self.node = (self.node + n - 1) % n;
                if self.look == (self.node + 1) % n {
                    self.look = self.node;
                }
            } else {
                break;
            }
        }
        let i = self.node;
        let (dx, dz) = self.dir[i];
        self.align = hz * dz + hx * dx;
        let (ox, oz) = (p.0 - self.x[i], p.1 - self.z[i]);
        let dist = (ox * ox + oz * oz).sqrt();
        let along = ox * dx + oz * dz;
        let mut off = if along.abs() <= dist { (dist * dist - along * along).max(0.0).sqrt() } else { 0.0 };
        if oz * dx - ox * dz > 0.0 {
            off = -off;
        }
        (hx, hz, off)
    }

    /// A human car's AI tick: only the tracking part. CLASSIC 0x40789d..0x407ac0: the prepass writes node, speed,
    /// alignment and offset, then skips the rest (`car+0x1c != 2`, 0x407ab2), so the lane A+0x4c and the lateral
    /// velocity A+0x3c stay as initialised for the traffic the AI cars look at [O, #404].
    pub fn track(&mut self, car: &Car) {
        let (_, _, off) = self.track_node(car);
        self.offset = off;
        self.steered = false;
    }

    /// One AI tick (called per physics substep in the original). `others` are the other AI
    /// states, for traffic.
    pub fn drive(&mut self, car: &Car, h: f32, others: &[Traffic]) -> Input {
        let (hx, hz, off) = self.track_node(car);
        self.steered = true;
        let v = self.speed;
        let i = self.node;
        let (dx, dz) = self.dir[i];
        let align = self.align;
        let facing = align >= 0.0;
        let n = self.n();

        // mood random walks (0x407c1c..0x407cb4; a diagnosis may hand in the traced result instead)
        if let Some(m) = self.mood_override {
            self.mood = m;
        } else {
            for (m, step) in [(0usize, 0.01f32), (1, 0.05), (2, 0.01)] {
                let r = self.rand();
                if r < 0x3fff {
                    if self.mood[m] > 0.0 {
                        self.mood[m] -= step;
                    }
                } else if self.mood[m] < 1.0 {
                    self.mood[m] += step;
                }
            }
        }

        // RIVALS: look at the cars around and plan (the mood walk above and everything below stay the original's)
        if self.style == AiStyle::Rivals {
            // RIVALS: on its first racing tick a car's lane is where it stands on the grid (the original's starts at 0,
            // the line: every car would look to the others as if it were heading for the line). #613: and its sideways
            // rate starts from there: from the offset of 0 it has before its first tick, the jump to its grid place read
            // as a sideways speed of hundreds of m/s, a tick of full lock at GO [O: NolbyHills, Hard, slot 0: steer +2.03,
            // damping term +67.8 on the first tick]
            if self.racecraft.armed() {
                (self.lane, self.lat_prev) = (off, off);
            }
            // RIVALS (phase 6): the routes: which line from here (the lines are one line where a car changes over, so
            // `off` and everything tracked above hold on either)
            if !self.alts.is_empty() {
                self.choose_route(i, v);
            }
            let me = Traffic { slot: self.slot, node: i, offset: off, lane: self.lane, speed: v, width: self.width, length: self.length, align, s: self.s_at(i, self.pos), race_m: self.race_m, steered: true, pos: self.pos, route: self.route };
            // the cars on another line, as they stand on this one
            let local: Vec<Traffic>;
            let others = if others.iter().any(|o| o.route != self.route) {
                local = others.iter().filter_map(|o| self.in_my_frame(o)).collect();
                &local[..]
            } else {
                others
            };
            let seen = Perception::build(&me, others, &self.radius, self.s_ring());
            let mut road = self.road(i, v);
            if self.racecraft.armed() {
                road.first = self.first_corner(i);
            }
            self.racecraft.update(&self.character, &me, others, &road, seen, &mut self.rng, h);
        }

        // ---- pedal (0x407cxx)
        let v_cur = self.target(i);
        let mut pedal = 0.0f32;
        let rivals = self.style == AiStyle::Rivals;
        let mut allow = f32::MAX;
        if self.reverse {
            pedal = -0.5;
        } else if rivals {
            // RIVALS (phase 5): the pedal follows the speed the road ahead allows: full throttle below it, `PEDAL_HOLD`
            // at it, full brake above it. One braking curve per corner, read round the ring: no window to go stale, no
            // lift before the finish line, no coasting from 1.52 times the corner's speed down
            allow = self.allowed(i, v);
            let over = (v - allow) / PEDAL_BAND.get().max(0.1);
            pedal = if over <= 0.0 { (PEDAL_HOLD.get() - over * (1.0 - PEDAL_HOLD.get())).min(1.0) } else { (PEDAL_HOLD.get() * (1.0 - over)).max(-1.0) };
            // a pedal that is all but released is released: `pedal > 0` is what the stuck-car timer reads
            if pedal.abs() < 1e-3 {
                pedal = 0.0;
            }
        } else {
            let l = self.look;
            let corner_ahead = self.radius[l] != 0.0 && self.in_window(i, l, self.window());
            if !corner_ahead {
                if self.radius[i] == 0.0 || v < v_cur {
                    pedal = 1.0;
                }
            } else {
                let v_l = self.target(l);
                if v > v_l * BRAKE_ABOVE.get() {
                    pedal = -0.89;
                } else if (self.radius[i] != 0.0 && v >= v_cur) || v >= v_l * EASE_ABOVE.get() {
                    if v <= v_l && (self.radius[i] == 0.0 || v < v_cur) && v < v_l {
                        pedal = 0.5;
                    }
                } else {
                    pedal = 1.0;
                }
            }
        }
        // hard-coded in the original: brake in corner 29 when its radius is 150..151 (track 2), 0x407d3b
        if self.hack29 && self.corner_of[i] == 29 && v > 50.0 {
            pedal = -0.89;
        }
        self.terms = AiTerms {
            pedal,
            v_cur,
            v_look: if rivals { allow } else { self.target(self.look) },
            look: self.look,
            window: self.brake_window,
            in_window: self.radius[self.look] != 0.0 && self.in_window(i, self.look, self.brake_window),
            boost: self.boosted(),
            align_k: 1.0,
            ..AiTerms::default()
        };
        let (mut throttle, mut brake) = (0.0, 0.0);
        if pedal > 0.0 && car.wheelspin {
            // CLASSIC 0x407d51..0x407d80: wheelspin (P[0x25]) under the pedal: no throttle this tick, the ramp drops to
            // 0.5 and climbs back with THROTTLE_RAMP. Dead in Single/League (an AI-flagged car never spins, 03-physics
            // 3.2); live for a car without the AI flag that the AI drives (the test benches' autopilot, #555)
            self.ramp = 0.5;
        } else if pedal > 0.0 {
            if self.ramp < 1.0 {
                self.ramp += h * THROTTLE_RAMP.get();
            }
            throttle = pedal.min(self.ramp);
        } else if pedal < 0.0 {
            brake = -pedal;
        }

        // ---- look-ahead: the corner whose braking point comes soonest (0x407d97..0x407efc)
        // braking point = node − nodes needed to reach its speed (positive when braking is needed)
        // (#744: not longer through water: past the finish line the raw-index compare below locks onto the next lap's
        // first corner, and the corners before it go unseen)
        let horizon = (v * v * 0.5 / self.decel_plan()) as i32; // negative = ahead
        // RIVALS (phase 5): `allowed` reads the road itself; the look target and its window are the original's own
        let span = if rivals { 0 } else { horizon.unsigned_abs().min(n as u32 / 2) as usize };
        for k in 0..span {
            let j = (i + k) % n;
            if self.radius[j] == 0.0 {
                continue;
            }
            // CLASSIC 0x407ed2: the braking points are compared as raw node pointers, not as distances
            // ahead, so across the finish-line wrap a node of the next lap (small index) always wins
            // against a look target before the wrap [O, #378]
            let start_j = j as i32 - self.nodes_before(j, self.target(j), v);
            let start_l = self.look as i32 - self.nodes_before(self.look, self.target(self.look), v);
            if self.radius[self.look] == 0.0 || start_j <= start_l {
                self.look = j;
            }
        }
        // CLASSIC 0x407eea..0x40878d: the window is stored only for a corner look (0x407ef6 skips the block for a
        // straight one; the straight branch 0x40873c with v_c² = 100 is unreachable) and only while its target is
        // below the car's speed, so a straight keeps the last corner's window (stale, often 0) [O, #403 Phase 4;
        // #381 had read the dead branch as live: the trace's A+0x60 stays 0 on a straight]. A corner that enters the
        // horizon with a target above the car's speed keeps the stale window: the car counts as inside it and eases
        // to 0.5 between 0.95 and 1.0 of the corner's speed (pedal above)
        if !rivals && self.radius[self.look] != 0.0 {
            let vt2 = self.target(self.look).powi(2);
            if vt2 < v * v {
                // 0x40878d: positive node count (#736: under cover the nodes the dry braking takes)
                self.brake_window = if !self.planned_by_node() { window_nodes(vt2, v, self.decel_plan()) } else { self.nodes_before(self.look, self.target(self.look), v) };
            }
        }

        // ---- traffic (0x407f09..0x4081c9)
        // The array the original walks is sorted by raw node index, so a car "ahead" has the larger node. Pass 1
        // compares raw indices; pass 2 also sees a car just past the finish line (0x40882b, below).
        let mut shift = 0.0f32;
        // RIVALS (phase 8): how fast the lane itself moves this tick (m/s)
        let mut lane_vel = 0.0f32;
        if self.style == AiStyle::Rivals {
            // RIVALS: the racecraft layer has planned the lane and how much pedal the traffic allows (`Racecraft::update`
            // above); the original's two passes below do not run. The lane moves to the plan's at `LANE_RATE` and stays
            // on the road (the plan is clamped, unlike the original's lane)
            let plan = self.racecraft.plan;
            let step = LANE_RATE.get() * h;
            let moved = (self.lane_override.unwrap_or(plan.lane_target) - self.lane).clamp(-step, step);
            self.lane += moved;
            lane_vel = moved / h.max(1e-4);
            if plan.pedal_cap < 1.0 {
                throttle = throttle.min(plan.pedal_cap.max(0.0));
                brake = brake.max(-plan.pedal_cap);
            }
        } else {
            let w = self.width;
            let is_ahead = |o: &Traffic| o.node > i || (o.node == i && o.slot < self.slot);
            let (mut left_blocked, mut right_blocked) = (false, false);
            // pass 1: cars alongside, only when in the mood (mood0 < 1 − aggression). CLASSIC 0x407f3d..0x408026: the
            // walk starts after this car in the race-order array and runs 7 entries into the array's next copy, so it
            // sees every other car, the ones just ahead (|Δnode| < 5) too [O, #379]
            if self.mood[0] < 1.0 - self.temper.aggression {
                for o in others {
                    if (i as i32 - o.node as i32).abs() >= 5 {
                        continue;
                    }
                    let diff = off - o.offset;
                    let clear = (w + o.width) * 0.5 + 0.1 + 0.2; // 0x4cf038/04c/044
                    if diff > 0.0 && diff < clear {
                        left_blocked = true;
                    }
                    if diff < 0.0 && -diff < clear {
                        right_blocked = true;
                    }
                }
            }
            // pass 2. CLASSIC 0x40802c..0x4089fa: the walk runs backwards from this car's entry in the race-order array,
            // 7 entries around its copies: the cars ahead, nearest first, then from the last car (smallest node) up to the
            // one just behind; a level car after this one in the array comes last [O, #379]
            let mut walk: Vec<&Traffic> = others.iter().collect();
            walk.sort_by_key(|o| (!is_ahead(o), o.node, std::cmp::Reverse(o.slot)));
            let mut seen = false;
            for o in walk {
                let eff = (1.0 - o.align) * o.length + o.width * o.align;
                let room = 0.5 * eff + w + 0.2;
                let need = ((v - o.speed) * 5.0) as i32;
                if need < 0 {
                    continue;
                }
                let gap = o.node as i32 - i as i32;
                let (wl, wr) = (self.wl[i], self.wr[i]);
                // CLASSIC 0x40882b..0x40885b: a car behind by raw index counts as ahead when `gap < need − N` as unsigned,
                // i.e. it is `gap + N < need` nodes ahead across the finish line (N = node count, 0x4db17c) [O, #379]
                let wrapped = o.node < i && (gap as u32) < ((need - n as i32) as u32);
                if (gap > 0 && gap < need) || wrapped {
                    seen = true;
                    if o.speed * 1.01 >= v || (o.offset - off).abs() >= 0.5 * (w + eff) + 0.1 {
                        continue;
                    }
                    let can_right = wr - o.offset > room && wr - o.lane - shift > room && !right_blocked;
                    let can_left = wl + o.offset > room && wl + o.lane + shift > room && !left_blocked;
                    if o.offset < off {
                        // the other car is on the low-offset side: go to the right first
                        if can_right {
                            shift += 0.2;
                        } else if can_left {
                            shift -= 0.2;
                        } else {
                            throttle = 0.0;
                            brake = 1.0;
                        }
                    } else if o.offset > off {
                        if can_left {
                            shift -= 0.2;
                        } else if can_right {
                            shift += 0.2;
                        } else {
                            throttle = 0.0;
                            brake = 1.0;
                        }
                    }
                    break;
                } else if o.node == i && !seen {
                    // level with us: move away when already drifting towards it (A+0x3c, 0x408ad4)
                    if o.offset < off {
                        if self.lat_vel < 0.0 && wr - self.lane - shift > room {
                            shift += 0.2;
                        }
                    } else if o.offset > off && self.lat_vel > 0.0 && wl + self.lane + shift > room {
                        shift -= 0.2;
                    }
                }
            }
            if shift == 0.0 {
                self.lane -= self.lane * 0.2;
            } else {
                // CLASSIC 0x4081da..0x4081eb: `lane += shift`, no clamp: a pass can aim past the road edge [O, #403];
                // only the `room` checks above limit it
                self.lane += shift;
            }
        }

        // ---- reverse-out-of-trouble mode (0x2499)
        let backs_up = !self.reverse;
        if !self.reverse {
            if v.abs() < CRAWL.get() && pedal > 0.0 {
                self.reverse_t += h;
                if self.reverse_t > 2.0 {
                    self.reverse_t = 2.0;
                    self.reverse = true;
                }
            }
        } else {
            if self.reverse_t <= 0.0 {
                self.reverse = false;
            } else {
                self.reverse_t -= h;
            }
            if off.abs() < 2.0 && align > 0.8 {
                self.reverse = false;
                self.reverse_t = 0.0;
            }
        }

        // ---- steering (0x40827x..)
        let mut steer;
        if facing {
            self.side_lock = 0.0;
            let lat_vel = (off - self.lat_prev) / h.max(1e-4);
            self.lat_prev = off;
            self.lat_vel = lat_vel;
            if rivals {
                // RIVALS (phase 8): the Rivals driver's own law; the original's below is Classic's alone
                steer = self.steer_rivals(car, h, i, v, off, lat_vel, lane_vel);
            } else {
                let cp = *self.corner(i);
                let (mut gain, damp_k, ff_k) = if self.radius[i] == 0.0 { (0.5, 3.9, 0.0) } else { (cp.gain, cp.damp, cp.ff) };
                let mut ff = 0.0;
                if self.radius[i] != 0.0 {
                    let r = (cp.min_radius + self.radius[i]) * 0.5;
                    let boost = if self.boosted() { CORNER_BOOST.get() } else { 1.0 };
                    let vc2 = (r.abs() * boost * G_AI.get() * self.a8 * cp.learn * cp.learn).max(1e-3);
                    ff = (ff_k / vc2.sqrt()).atan() * (v * v) / vc2;
                    if cp.min_radius < 0.0 {
                        ff = -ff;
                    }
                }
                let damp = if v.abs() >= SLOW.get() || off < 5.0 { if v != 0.0 { damp_k * lat_vel / v } else { 0.0 } } else { 0.0 };
                if align.abs() < 0.9 {
                    gain *= 2.0 - align.abs();
                    self.terms.align_k = 2.0 - align.abs();
                }
                let lane_k = gain / (self.wl[i] + self.wr[i]).max(1.0);
                let lane_term = (self.lane - off) * lane_k;
                (self.terms.lane_k, self.terms.lane_term, self.terms.damp, self.terms.ff, self.terms.shifted) = (lane_k, lane_term, damp, ff, shift != 0.0);
                steer = lane_term - damp + ff;
                // CLASSIC 0x408b65: a frame that shifts the lane (A+0x955, set 0x4081e4, cleared 0x408a11)
                // steers twice as hard (0x4cf048 = 2.0) [O, #379]
                if shift != 0.0 {
                    steer *= 2.0;
                }
            }
            if align.abs() < 0.5 {
                steer = if dx * hz - dz * hx <= 0.0 { -1.0 } else { 1.0 };
                self.terms.mode = 1;
            }
        } else {
            self.terms.mode = 2;
            if self.side_lock == 0.0 {
                self.side_lock = if self.wl[i] + off <= self.wr[i] - off { -1.0 } else { 1.0 };
            }
            steer = self.side_lock;
        }
        // off-track recovery (0x249d)
        let backs_up = backs_up && self.reverse;
        if rivals && (self.recover || (v < SLOW.get() && (off < -self.wl[i] * 2.0 || off > self.wr[i] * 2.0))) {
            // RIVALS (#594): Classic's entry and back-up, its own way back (`recover_rivals`)
            (steer, throttle, brake) = self.recover_rivals(i, off, align, hx, hz, v, pedal, backs_up, (throttle, brake));
        } else if self.recover || (v < SLOW.get() && (off < -self.wl[i] * 2.0 || off > self.wr[i] * 2.0)) {
            self.recover = true;
            self.terms.mode = 3;
            if align.abs() > 0.5 {
                if pedal > 0.0 {
                    throttle = 1.0;
                }
                steer = if off >= 0.0 { -1.0 } else { 1.0 };
                if !facing {
                    steer = -steer;
                }
            } else if !self.reverse {
                steer = 0.0;
            }
            if (off < 0.0 && -off < self.wl[i]) || (off > 0.0 && off < self.wr[i]) {
                self.recover = false;
            }
        }
        if self.reverse {
            steer = -steer;
            self.terms.mode += 4;
        }
        self.offset = off;
        self.raw_steer = steer;
        Input { throttle, brake, steer: steer.clamp(-1.0, 1.0), ..Default::default() }
    }

    /// In the back-up-and-retry manoeuvre (ctrl+0x2499).
    pub fn reversing(&self) -> bool {
        self.reverse
    }

    /// In the off-track recovery (ctrl+0x249d).
    pub fn recovering(&self) -> bool {
        self.recover
    }

    /// RIVALS (#594): the off-track recovery of a Rivals car; returns the steering, throttle and brake. Classic's (0x249d)
    /// turns full lock towards the line and then drives straight at it once the heading is within 60 degrees of square:
    /// on Olympos' square at nodes 2780-2843 that ran a car 17 m out into the end wall beside the road's gate, backed it
    /// up 2 s and ran it into the wall again, and a car that did reach the road crossed it at 75-90 km/h into the far
    /// side's corner (#593, `recoverprobe`). Here each attempt aims at a line node: the first of `RECOVER_LEADS` whose
    /// straight way is clear of the walls beside the line (`set_walls`); an attempt that ends in a back-up takes the next.
    /// On the road it steers at the line `RECOVER_LEAD_MIN` ahead (pure pursuit) until it heads along it
    /// (`RECOVER_ALIGN`). It drives at `RECOVER_SPEED` at the most, slower while it points away from its aim [design choice].
    #[allow(clippy::too_many_arguments)]
    fn recover_rivals(&mut self, i: usize, off: f32, align: f32, hx: f32, hz: f32, v: f32, pedal: f32, backs_up: bool, pedals: (f32, f32)) -> (f32, f32, f32) {
        if !self.recover {
            self.recover = true;
            (self.recover_try, self.recover_aim) = self.rejoin_aim(i, off, 0);
        } else if backs_up {
            (self.recover_try, self.recover_aim) = self.rejoin_aim(i, off, self.recover_try + 1);
        }
        self.terms.mode = 3;
        let on_road = (off < 0.0 && -off < self.wl[i]) || (off >= 0.0 && off < self.wr[i]);
        let aim = if on_road { self.along(i, RECOVER_LEAD_MIN.get()) } else { self.recover_aim };
        let (bx, bz) = (self.x[aim] - self.pos.0, self.z[aim] - self.pos.1);
        // the angle from the heading to the aim point, in the sign of the steering (Classic's full lock: `dx hz - dz hx`)
        let ang = (bx * hz - bz * hx).atan2(bx * hx + bz * hz);
        let steer = (ang * RECOVER_GAIN).clamp(-1.0, 1.0);
        // slower the further the aim point is off the nose: a tight turn first
        let cap = RECOVER_SPEED.get() * (0.5 * (1.0 + ang.cos())).max(RECOVER_TURN_SHARE);
        let (throttle, brake) = match pedal > 0.0 {
            true if v < cap => (1.0, 0.0),
            true if v > cap + RECOVER_BRAKE_OVER => (0.0, 1.0),
            true => (0.0, 0.0),
            false => pedals,
        };
        if on_road && align >= RECOVER_ALIGN.get() {
            self.recover = false;
        }
        (steer, throttle, brake)
    }

    /// RIVALS (#594): the attempt's aim: the first of `RECOVER_LEADS` from `from` on (round the list) whose straight way
    /// from the car to the line is clear (`way_clear`); with no walls known (`set_walls`, the main line) simply the one at
    /// `from`. Returns its index and the line node.
    fn rejoin_aim(&self, i: usize, off: f32, from: u8) -> (u8, usize) {
        let k = RECOVER_LEADS.len();
        // ahead: at least `RECOVER_LEAD_MIN`; 0: the car's own node; behind: that far back
        let aim = |c: usize| match RECOVER_LEADS[c] * off.abs() {
            m if m > 0.0 => self.along(i, m.max(RECOVER_LEAD_MIN.get())),
            m => self.back(i, -m),
        };
        let known = self.route == 0 && self.walls.len() == self.n();
        let first = from as usize % k;
        (0..k)
            .map(|t| (first + t) % k)
            .find(|&c| !known || self.way_clear(i, aim(c)))
            .map_or((first as u8, aim(first)), |c| (c as u8, aim(c)))
    }

    /// The first line node `m` metres or more ahead of node `i`.
    fn along(&self, i: usize, m: f32) -> usize {
        let n = self.n();
        let (mut j, mut d) = (i % n, 0.0f32);
        while d < m {
            d += self.step_m(j);
            j = (j + 1) % n;
        }
        j
    }

    /// The first line node `m` metres or more behind node `i`.
    fn back(&self, i: usize, m: f32) -> usize {
        let n = self.n();
        let (mut j, mut d) = (i % n, 0.0f32);
        while d < m {
            j = (j + n - 1) % n;
            d += self.step_m(j);
        }
        j
    }

    /// RIVALS (#594): the straight way from the car to line node `aim` keeps the car's side off
    /// the walls beside the line: at every `RECOVER_STEP` (from `RECOVER_SKIP` out) the point's offset at its nearest
    /// node stays within the nearest wall of the nodes around it (`set_walls`, `f32::MAX` = none) less half the car and
    /// `RECOVER_MARGIN`.
    fn way_clear(&self, i: usize, aim: usize) -> bool {
        let n = self.n();
        let (ax, az) = (self.x[aim], self.z[aim]);
        let (px, pz) = self.pos;
        let len = (ax - px).hypot(az - pz);
        let half = 0.5 * self.width + RECOVER_MARGIN;
        let mut k = i % n;
        let mut s = RECOVER_SKIP;
        while s < len {
            let t = s / len;
            let q = (px + (ax - px) * t, pz + (az - pz) * t);
            for _ in 0..64 {
                let here = self.dist2(k, q);
                if self.dist2(k + 1, q) < here {
                    k = (k + 1) % n;
                } else if self.dist2(k + n - 1, q) < here {
                    k = (k + n - 1) % n;
                } else {
                    break;
                }
            }
            let (dx, dz) = self.dir[k];
            let o = (q.0 - self.x[k]) * dz - (q.1 - self.z[k]) * dx;
            let side = usize::from(o > 0.0);
            let wall = (0..=2 * RECOVER_WINDOW).map(|d| self.walls[(k + n + d - RECOVER_WINDOW) % n][side]).fold(f32::MAX, f32::min);
            if wall != f32::MAX && o.abs() > wall - half {
                return false;
            }
            s += RECOVER_STEP;
        }
        true
    }

    /// Compact internal state for traces.
    pub fn debug(&self) -> String {
        format!(
            "node {} look {} win {} lane {:.2} off {:.2} rev {} rec {} ramp {:.2} r={:.0} pedal {:+.2} allow {:.1} corner {:.1} steer {:+.2} (lane {:+.2} damp {:+.2} ff {:+.2}) align {:.3}",
            self.node, self.look, self.brake_window, self.lane, self.offset, self.reverse, self.recover, self.ramp, self.radius[self.node], self.terms.pedal, self.terms.v_look * 3.6, self.terms.v_cur * 3.6,
            self.raw_steer, self.terms.lane_term, -self.terms.damp, self.terms.ff, self.align
        )
    }

    /// Is node `i` inside the braking zone of the look target `l`? CLASSIC 0x4084a0: `look - window * 0x24 <= node`
    /// on raw node pointers, not a distance around the ring. A look target that wrapped past the finish line has
    /// the smaller index, so a car on the last straight is "inside" the zone of the first corner of the next lap
    /// and lifts off there (Okkun: 270 -> 233 km/h before the line) [O, #378].
    fn in_window(&self, i: usize, l: usize, window: i32) -> bool {
        in_zone(i, l, window)
    }
}

/// Nodes needed to go from `v` to the squared speed `vt2` at the planning deceleration `decel` (< 0), truncated
/// (`__CHP` 0x4914be): `(vt2 - v²) / decel · 0.5` [O].
fn window_nodes(vt2: f32, v: f32, decel: f32) -> i32 {
    ((vt2 - v * v) / decel * 0.5) as i32
}

/// `look - window <= node` on raw node indices (CLASSIC 0x4084a0), see `GameAi::in_window`.
fn in_zone(i: usize, l: usize, window: i32) -> bool {
    l as i32 - window <= i as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::car::tests::test_car;
    use motor_data::aidat::{Corner, Node, RacingLine};

    /// A straight line along +z, nodes 1 m apart, 6 m of road each side.
    fn straight_line() -> RacingLine {
        let nodes = (0..200).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: 0.0, corner: 0 }).collect();
        RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 200, min_radius: 0.0 }] }
    }

    fn ai(slot: usize) -> GameAi {
        GameAi::new(&straight_line(), &[1.0; 11], 1000.0, Temper::default(), slot, 2.1, 4.4)
    }

    /// A constant-radius corner all the way round: every node is a 50 m right turn.
    fn corner_line() -> RacingLine {
        let nodes = (0..200).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: 50.0, corner: 0 }).collect();
        RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 200, min_radius: 50.0 }] }
    }

    /// #577: under Rivals the driver's pace scales the planned corner speed; under Classic (the default, and after switching
    /// back) it is the original's value to the bit.
    #[test]
    fn rivals_pace_scales_the_corner_target_and_classic_does_not() {
        let mut a = GameAi::new(&corner_line(), &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
        let classic = a.target(10);
        assert!(classic > 1.0 && classic < NO_LIMIT.get());
        let slow = Character { pace: 0.97, ..Character::default() };
        a.set_style(AiStyle::Rivals, slow);
        let at_97 = a.target(10);
        assert_eq!(a.style(), AiStyle::Rivals);
        a.set_style(AiStyle::Rivals, Character::default());
        let at_100 = a.target(10);
        assert!((at_97 / at_100 - 0.97).abs() < 1e-6, "{at_97} vs {at_100}");
        // phase 5: a steady share of the corner boost in place of the mood's: the law x `CORNER_BASE`, less what an
        // eagerness of 0.5 gives away (the mood of this driver has the boost off: `classic` is the bare law)
        assert!((at_100 / classic - CORNER_BASE.get() * (1.0 - EAGER_SPREAD.get() * 0.5)).abs() < 1e-4, "{at_100} vs {classic}");
        a.set_style(AiStyle::Classic, slow);
        assert_eq!(a.target(10).to_bits(), classic.to_bits());
        // a straight is the speed cap in both
        let mut s = ai(0);
        s.set_style(AiStyle::Rivals, slow);
        assert_eq!(s.target(10), s.speed_cap);
    }

    #[test]
    fn a_wet_race_plans_slower_corners_and_longer_braking_and_a_dry_one_is_untouched() {
        use crate::car::{WET_BRAKE, WET_LATERAL, WET_SLIDE};
        let mats = [Material { paved: true, ..Material::default() }, Material::default()];
        let k = (WET_SLIDE.get() * WET_LATERAL.get()).sqrt() * AI_WET_CORNER.get();
        for style in [AiStyle::Classic, AiStyle::Rivals] {
            let mut a = GameAi::new(&hairpin_line(), &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
            a.set_style(style, Character::default());
            let (dry_t, dry_d, dry_b, dry_n) = (a.target(160), a.decel_plan(), a.brake_plan(), a.nodes_to(10.0, 40.0));
            a.set_weather(true, false, &mats);
            assert!((a.target(160) / dry_t - k).abs() < 1e-5, "{style:?}: {} vs {dry_t}", a.target(160));
            assert_eq!(a.target(10), a.speed_cap, "{style:?}: a straight keeps the cap");
            assert!((a.decel_plan() / dry_d - WET_BRAKE.get()).abs() < 1e-6);
            assert!(a.brake_plan() < dry_b && a.nodes_to(10.0, 40.0) > dry_n, "{style:?}: the braking starts sooner");
            // the paved surface slides sooner and loses its sideways speed slower; the rest is dry
            assert_eq!(a.surfaces[0].slide_speed, mats[0].surface().slide_speed * WET_SLIDE.get());
            assert_eq!(a.surfaces[0].side_rate, WET_LATERAL.get());
            assert_eq!(a.surfaces[1], mats[1].surface());
            // back to dry: the exact values of before
            a.set_weather(false, false, &mats);
            assert_eq!((a.target(160).to_bits(), a.decel_plan().to_bits(), a.nodes_to(10.0, 40.0)), (dry_t.to_bits(), dry_d.to_bits(), dry_n));
            assert_eq!(a.surfaces[0], mats[0].surface());
        }
    }

    /// CHEAT greatscott: hovering cars plan slower corners and longer braking on every surface, on top of the rain;
    /// switched off, the exact plan of before.
    #[test]
    fn a_hover_race_plans_on_the_hovering_grip() {
        use crate::car::{HOVER_BRAKE, HOVER_LATERAL, HOVER_SLIDE};
        let mats = [Material { paved: true, ..Material::default() }, Material::default()];
        let k = (HOVER_SLIDE.get() * HOVER_LATERAL.get()).sqrt();
        let mut a = GameAi::new(&hairpin_line(), &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
        a.set_style(AiStyle::Rivals, Character::default());
        let (dry_t, dry_d) = (a.target(160), a.decel_plan());
        a.set_weather(false, true, &mats);
        assert!((a.target(160) / dry_t - k).abs() < 1e-5);
        assert!((a.decel_plan() / dry_d - HOVER_BRAKE.get()).abs() < 1e-6);
        assert_eq!(a.surfaces[1], mats[1].surface().hovering(), "every surface, not only the paved ones");
        a.set_weather(true, false, &mats);
        let wet_t = a.target(160);
        a.set_weather(true, true, &mats);
        assert!((a.target(160) / wet_t - k).abs() < 1e-5, "the rain and the hover multiply");
        a.set_weather(false, false, &mats);
        assert_eq!((a.target(160).to_bits(), a.decel_plan().to_bits()), (dry_t.to_bits(), dry_d.to_bits()));
        assert_eq!(a.surfaces[0], mats[0].surface());
    }

    /// #736: a node under cover is planned as dry, one half open in between, one in the open and every node of a line
    /// without cover exactly as the wet race; a dry band shorter than the reach counts for nothing, a dry race takes none.
    #[test]
    fn a_covered_stretch_is_planned_dry_and_a_short_band_is_not() {
        let mats = [Material { paved: true, ..Material::default() }, Material::default()];
        let band = |from: usize, to: usize, open: f32| (0..400).map(|j| if (from..to).contains(&j) { open } else { 1.0 }).collect::<Vec<f32>>();
        for style in [AiStyle::Classic, AiStyle::Rivals] {
            let mut a = GameAi::new(&hairpin_line(), &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
            a.set_style(style, Character::default());
            let plan = |a: &GameAi| (a.target(160).to_bits(), a.nodes_before(160, a.target(160), 70.0), a.allowed(130, 60.0).to_bits());
            let dry = plan(&a);
            a.set_cover(&band(0, 400, 0.0), &[]);
            assert_eq!(plan(&a), dry, "{style:?}: a dry race takes no cover");
            a.set_weather(true, false, &mats);
            let wet = plan(&a);
            assert!(wet.1 > dry.1, "{style:?}: the wet braking is longer");
            // under cover all round: the dry corner, and braking as late as a dry race's (to the rounding of a node)
            a.set_cover(&band(0, 400, 0.0), &[]);
            assert_eq!(a.target(160).to_bits(), dry.0, "{style:?}");
            assert!((a.nodes_before(160, f32::from_bits(dry.0), 70.0) - dry.1).abs() <= 1, "{style:?}");
            assert!((f32::from_bits(plan(&a).2) - f32::from_bits(dry.2)).abs() < 1e-3, "{style:?}");
            // half open: half the rain's factor
            a.set_cover(&band(0, 400, 0.5), &[]);
            let (d, w) = (f32::from_bits(dry.0), f32::from_bits(wet.0));
            assert!((a.target(160) - 0.5 * (d + w)).abs() < 1e-3, "{style:?}");
            // covered up to the corner, open in it: the corner is wet, the way to it brakes dry in part
            a.set_cover(&band(0, 140, 0.0), &[]);
            let n = a.nodes_before(160, w, 70.0);
            let wet_n = (wet.1 as f32, a.nodes_to(w, 70.0));
            assert_eq!(a.target(160).to_bits(), wet.0, "{style:?}");
            assert!(n < wet_n.1 && n > a.nodes_before(130, w, 70.0) - 2, "{style:?}: {n} of {wet_n:?}");
            // a band under a beam changes nothing, nor does an open line or a wrong length
            for open in [band(158, 163, 0.0), band(0, 0, 0.0), vec![0.0; 399]] {
                a.set_cover(&open, &[]);
                assert_eq!(plan(&a), wet, "{style:?}");
            }
            // the weather set again forgets the cover
            a.set_cover(&band(0, 400, 0.0), &[]);
            a.set_weather(true, false, &mats);
            assert_eq!(plan(&a), wet, "{style:?}");
        }
    }

    /// #744 phase 4: a 250 m bend at nodes 150..170 of a 400-node straight (about 50 m/s dry: fast enough to float).
    fn fast_bend_line() -> RacingLine {
        let nodes = (0..400).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: if (150..170).contains(&i) { 250.0 } else { 0.0 }, corner: i32::from(i >= 150) + i32::from(i >= 170) }).collect();
        RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 150, min_radius: 0.0 }, Corner { id: 1, nodes: 20, min_radius: 250.0 }, Corner { id: 2, nodes: 230, min_radius: 0.0 }] }
    }

    /// #744 phase 4: deep water on a fast bend and its braking zone makes both styles plan the bend slower, at the speed
    /// whose float leaves it the wet grip, and brake for it sooner; water too shallow to float a tyre, a line without
    /// water, a wrong length and a dry race change nothing, float for float; the weather set again forgets the water.
    #[test]
    fn a_fast_corner_in_deep_water_is_planned_slower_and_braked_for_sooner() {
        let mats = [Material { paved: true, ..Material::default() }];
        // the float at full speed of 2 cm of water and of water too shallow to float a tyre
        let depth = |d: f32| (0..400).map(|j| if (100..170).contains(&j) { crate::car::smoothstep(crate::car::WATER_FLOAT_DEPTH_LO.get(), crate::car::WATER_FLOAT_DEPTH_HI.get(), d) } else { 0.0 }).collect::<Vec<f32>>();
        for style in [AiStyle::Classic, AiStyle::Rivals] {
            let mut a = GameAi::new(&fast_bend_line(), &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
            a.set_style(style, Character::default());
            let plan = |a: &GameAi| (a.target(160).to_bits(), a.nodes_before(160, 20.0, 50.0), a.allowed(100, 50.0).to_bits());
            a.set_water(&depth(0.03), &[]);
            assert_eq!(a.water_nodes(), 0, "{style:?}: a dry race takes no water");
            a.set_weather(true, false, &mats);
            let wet = plan(&a);
            for d in [depth(0.0), depth(0.004), vec![1.0; 399]] {
                a.set_water(&d, &[]);
                assert_eq!(plan(&a), wet, "{style:?}");
            }
            a.set_water(&depth(0.03), &[]);
            assert_eq!(a.water_nodes(), 70, "{style:?}");
            let deep = plan(&a);
            let (w, d) = (f32::from_bits(wet.0), f32::from_bits(deep.0));
            assert!(w > 35.0 && d < 0.9 * w && d > 0.4 * w, "{style:?}: {d} of {w}");
            assert!((d - w * (1.0 - a.water_g(d))).abs() < 0.01, "{style:?}: the float leaves the bend its wet grip");
            assert!(deep.1 > wet.1, "{style:?}: the braking starts sooner, {} vs {}", deep.1, wet.1);
            assert!(f32::from_bits(deep.2) < f32::from_bits(wet.2), "{style:?}: less speed allowed before it");
            // slower than the float's speed nothing floats: a slow car's braking is the wet one
            assert_eq!(a.nodes_before(160, 10.0, 20.0), { a.set_water(&[], &[]); a.nodes_before(160, 10.0, 20.0) }, "{style:?}");
            a.set_water(&depth(0.03), &[]);
            a.set_weather(true, false, &mats);
            assert_eq!(plan(&a), wet, "{style:?}");
        }
    }

    /// #736: the Rivals driver's model of its car takes each wheel's surface by how open the road under it is.
    #[test]
    fn a_wheel_under_cover_is_on_the_dry_surface() {
        let mats = [Material { paved: true, spin_speed_limit: 10.0, ..Material::default() }];
        let mut a = rivals(&hairpin_line());
        let mut car = test_car();
        car.wheel_mat = [Some(0); 4];
        a.set_weather(false, false, &mats);
        let dry = a.handling(&car, 0.02);
        a.set_weather(true, false, &mats);
        let wet = a.handling(&car, 0.02);
        assert!(wet.slide_speed < dry.slide_speed);
        car.wheel_open = [0.0; 4];
        assert_eq!(a.handling(&car, 0.02).slide_speed, dry.slide_speed);
        car.wheel_open = [0.0, 0.0, 1.0, 1.0];
        let half = a.handling(&car, 0.02).slide_speed;
        assert!(half > wet.slide_speed && half < dry.slide_speed, "{half}");
    }

    /// A straight with a 30 m right-hander over nodes 150..170 (one node a metre, as ai.dat's).
    fn hairpin_line() -> RacingLine {
        let nodes = (0..400).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: if (150..170).contains(&i) { 30.0 } else { 0.0 }, corner: i32::from(i >= 150) + i32::from(i >= 170) }).collect();
        RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 150, min_radius: 0.0 }, Corner { id: 1, nodes: 20, min_radius: 30.0 }, Corner { id: 2, nodes: 230, min_radius: 0.0 }] }
    }

    fn rivals(line: &RacingLine) -> GameAi {
        let mut a = GameAi::new(line, &[1.0; 11], 1000.0, Temper { aggression: 0.5, eagerness: 1.0 }, 0, 2.1, 4.4);
        a.set_style(AiStyle::Rivals, Character::default());
        a
    }

    /// Phase 5: the speed the road ahead allows is one braking curve per corner: none out of reach, lower the nearer
    /// the corner, the corner's own speed in it; and the pedal follows it.
    #[test]
    fn the_allowed_speed_is_a_braking_curve_and_the_pedal_follows_it() {
        let a = rivals(&hairpin_line());
        let vc = a.target(150);
        assert!((vc - (30.0 * G_AI.get()).sqrt() * CORNER_BASE.get()).abs() < 1e-3, "{vc}");
        let b = a.brake_plan();
        // 28 m/s^2 for a 1000 kg car: 60 m/s needs (3600 - vc^2) / 56 metres
        assert!((b - 28.0).abs() < 1e-3);
        assert_eq!(a.allowed(0, 60.0), f32::MAX, "150 m off, the corner is out of reach at 60 m/s");
        let (far, near, at) = (a.allowed(100, 60.0), a.allowed(140, 60.0), a.allowed(155, 60.0));
        assert!(far > near && near > at, "{far} {near} {at}");
        assert!((at - vc).abs() < 1e-3);
        let lead = PEDAL_LEAD.get() * 60.0;
        assert!((near - (vc * vc + 2.0 * b * (10.0 - lead)).sqrt()).abs() < 0.05, "{near}");
        // the pedal: flat out below the curve, the brake above it
        let mut car = test_car();
        let mut drive = |z: f32, v: f32| {
            let mut a = rivals(&hairpin_line());
            car.pos = Vec3::new(0.0, 0.0, z);
            car.vel = Vec3::new(0.0, 0.0, v);
            a.reset(&car);
            a.drive(&car, 0.02, &[])
        };
        let fast = drive(140.0, 60.0);
        assert!(fast.brake > 0.9 && fast.throttle == 0.0, "{fast:?}");
        let slow = drive(140.0, 20.0);
        assert!(slow.throttle > 0.99 && slow.brake == 0.0, "{slow:?}");
        // at the allowed speed the pedal is `PEDAL_HOLD`
        let hold = drive(155.0, vc);
        assert!((hold.throttle - PEDAL_HOLD.get()).abs() < 0.05 && hold.brake == 0.0, "{hold:?}");
    }

    /// Phase 5: a practised track's caps replace the law, at the share the driver and the level drive them at; a
    /// table that is not this line's is no table.
    #[test]
    fn a_practice_cap_replaces_the_law() {
        let mut a = GameAi::new(&hairpin_line(), &[1.0; 11], 1000.0, Temper { aggression: 0.5, eagerness: 0.5 }, 0, 2.1, 4.4);
        a.set_style(AiStyle::Rivals, Character::default());
        let law = a.target(150);
        let mut caps = vec![f32::MAX; 400];
        caps[150..170].fill(40.0);
        // a cap on the straight too (a crest before a bend)
        caps[60] = 55.0;
        a.set_caps(Some(&caps));
        let share = 1.0 - EAGER_SPREAD.get() * 0.5;
        assert!((a.target(150) - 40.0 * share).abs() < 1e-4, "{}", a.target(150));
        assert_eq!(a.limit(100), f32::MAX);
        assert!((a.limit(60) - 55.0 * share).abs() < 1e-4);
        assert!(a.allowed(40, 80.0) < 80.0, "the cap on the straight is braked for");
        // a lower level drives the Hard table at its own share
        a.set_headroom(1.25);
        assert!((a.target(150) - 40.0 * share / 1.25).abs() < 1e-4);
        // phase 7: Hard at a share of the table (`levels::driven`) plans that share, and its attacker gets the room up
        // to the table plus `ATTACK_PUSH_HARD`
        a.set_headroom(1.0 / 0.97);
        assert_eq!(a.road(150, 30.0).form, 0.0, "steady unless the level has a form drop");
        a.set_form(0.06);
        assert_eq!(a.road(150, 30.0).form, 0.06);
        a.set_form(0.0);
        assert!((a.target(150) - 40.0 * share * 0.97).abs() < 1e-4, "{}", a.target(150));
        assert!((a.road(150, 30.0).push_room - ((1.0 + ATTACK_PUSH_HARD.get()) / 0.97 - 1.0)).abs() < 1e-5);
        a.set_headroom(1.0);
        assert!((a.road(150, 30.0).push_room - ATTACK_PUSH_HARD.get()).abs() < 1e-5);
        // not this line's node count: no table
        a.set_caps(Some(&caps[..399]));
        assert_eq!(a.target(150).to_bits(), law.to_bits());
        a.set_caps(Some(&caps));
        a.set_caps(None);
        assert_eq!(a.target(150).to_bits(), law.to_bits());
    }

    /// #592: a driver quicker than the table keeps its pace only where the lone car had margin; where it slid at the
    /// table's speed (and the `PACE_SLIP_AHEAD` metres before it) it plans the table's speed; a driver below the table
    /// keeps its share everywhere; a new table forgets the old one's slip.
    #[test]
    fn a_quick_pace_is_held_to_the_table_where_the_lone_car_slid() {
        let quick = Character { pace: 1.02, ..Character::default() };
        let mut a = GameAi::new(&hairpin_line(), &[1.0; 11], 1000.0, Temper { aggression: 0.5, eagerness: 1.0 }, 0, 2.1, 4.4);
        a.set_style(AiStyle::Rivals, quick);
        let caps = vec![40.0; 400];
        a.set_caps(Some(&caps));
        let mut slip = vec![1.0; 400];
        slip[160] = PACE_SLIP_FULL.get() + 1.0;
        // (far enough from 160 that no window of the checks below reaches both)
        slip[380] = (PACE_SLIP_FREE.get() + PACE_SLIP_FULL.get()) * 0.5;
        let k = quick.pace_factor();
        assert!((a.limit(160) - 40.0 * k).abs() < 1e-4, "no slip known: the driver's pace");
        a.set_slip(Some(&slip));
        assert!((a.limit(160) - 40.0).abs() < 1e-4, "at the limit: the table's speed, {}", a.limit(160));
        let before = 160 - (PACE_SLIP_AHEAD.get() as usize).min(150);
        assert!((a.limit(before) - 40.0).abs() < 1e-4, "on the way in too");
        assert!((a.limit(100.min(before - 1)) - 40.0 * k).abs() < 1e-4, "further back the pace again");
        assert!((a.limit(170) - 40.0 * k).abs() < 1e-4, "past it the pace again");
        assert!((a.limit(380) - 40.0 * (1.0 + (k - 1.0) * 0.5)).abs() < 1e-3, "half way: half the pace above 1, {}", a.limit(380));
        // a driver below the table: its share everywhere
        let slow = Character { pace: 0.98, ..Character::default() };
        a.set_style(AiStyle::Rivals, slow);
        assert!((a.limit(160) - 40.0 * slow.pace_factor()).abs() < 1e-4);
        // the slip of another node count is none; a new table forgets it
        a.set_style(AiStyle::Rivals, quick);
        a.set_slip(Some(&slip[..399]));
        assert!((a.limit(160) - 40.0 * k).abs() < 1e-4);
        a.set_slip(Some(&slip));
        a.set_caps(Some(&caps));
        assert!((a.limit(160) - 40.0 * k).abs() < 1e-4);
    }

    /// Phase 5: without a table, a crest takes speed off a bend on it, and a crest before a bend is not flown over;
    /// a crest with a straight behind it is.
    #[test]
    fn a_crest_slows_a_bend_and_stops_a_take_off_before_one() {
        // the road rises at 10 % to node 100 and falls at 10 % from node 140 on: a crest of 200 m between them
        let crest = |bend: std::ops::Range<usize>| {
            let nodes = (0..400)
                .map(|i| {
                    let slope: f32 = if i < 100 { 0.1 } else if i < 140 { 0.1 - 0.2 * (i - 100) as f32 / 40.0 } else { -0.1 };
                    let g = 1.0 / (1.0 + slope * slope).sqrt();
                    Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, slope * g, g], radius: if bend.contains(&i) { 150.0 } else { 0.0 }, corner: 0 }
                })
                .collect();
            rivals(&RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 400, min_radius: 150.0 }] })
        };
        let flat = (150.0 * G_AI.get()).sqrt() * CORNER_BASE.get();
        // a bend over the crest: slower than the same bend on the flat
        let on = crest(100..140);
        assert!(on.crest[120] > 1.0 / 250.0 && on.crest[120] < 1.0 / 150.0, "{}", on.crest[120]);
        assert!(on.limit(120) < flat * 0.9, "{} for {flat}", on.limit(120));
        // a straight crest with a bend 40 m after it: no take-off; with nothing but straight after it: any speed
        let before = crest(180..260);
        let take_off = (CREST_G.get() * 200.0).sqrt();
        assert!(before.limit(120) < take_off * 1.2 && before.limit(120) > take_off * 0.6, "{} for a take-off at about {take_off}", before.limit(120));
        let free = crest(0..0);
        assert_eq!(free.limit(120), f32::MAX);
        // Classic knows no crests (this driver's mood has the corner boost on)
        let mut classic = crest(100..140);
        classic.set_style(AiStyle::Classic, Character::default());
        assert!((classic.target(120) - (150.0 * CORNER_BOOST.get() * G_AI.get()).sqrt()).abs() < 1e-3);
    }

    /// Phase 5: the cars' line can be swapped for the racing line and back; back on the file's line a Classic car
    /// plans to the bit what it planned before.
    #[test]
    fn the_line_swaps_and_swaps_back() {
        let file = hairpin_line();
        let mut a = GameAi::new(&file, &[1.0; 11], 1000.0, Temper::default(), 0, 2.1, 4.4);
        let before: Vec<u32> = (0..400).map(|i| a.target(i).to_bits()).collect();
        // a line with five nodes more and a wider corner
        let mut racing = file.clone();
        for q in &mut racing.nodes[150..170] {
            q.radius = 60.0;
        }
        racing.nodes.extend((400..405).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: 0.0, corner: 2 }));
        a.node = 399;
        a.set_line(&racing, false);
        assert_eq!(a.n(), 405);
        assert!(a.target(150) > f32::from_bits(before[150]) * 1.3);
        a.node = 404;
        a.set_line(&file, true);
        assert_eq!((a.n(), a.node), (400, 399), "the tracker's node stays on the line");
        assert_eq!((0..400).map(|i| a.target(i).to_bits()).collect::<Vec<_>>(), before);
    }

    /// #577: Rivals perceives the traffic each tick, Classic never touches the racecraft layer.
    #[test]
    fn only_rivals_looks_at_the_traffic() {
        let mut car = test_car();
        car.pos = Vec3::new(0.0, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        let slow = Traffic { slot: 1, node: 30, offset: 0.5, lane: 0.0, speed: 10.0, width: 2.1, length: 4.4, align: 1.0, s: 30.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let mut classic = ai(0);
        classic.reset(&car);
        classic.drive(&car, 0.02, &[slow]);
        assert_eq!(classic.racecraft().seen, Perception::default());
        assert_eq!(classic.racecraft().dwell, 0.0);

        let mut rivals = ai(0);
        rivals.set_style(AiStyle::Rivals, Character::default());
        rivals.reset(&car);
        rivals.drive(&car, 0.02, &[slow]);
        let seen = rivals.racecraft().seen.ahead.expect("the slow car is 20 m ahead");
        assert_eq!((seen.slot, seen.gap, seen.closing), (1, 20.0, 20.0));
        // and acts on it: the slow car ahead is its target from the first tick
        assert_eq!((rivals.racecraft().mode, rivals.racecraft().target), (crate::racecraft::Mode::Pressure, Some(1)));
    }

    /// #577: under Rivals the original's traffic passes do not run: the lane is the racecraft plan's, moved at `LANE_RATE`
    /// and never past the road edge (Classic: +0.2 m a tick with no clamp, `traffic_lane_can_leave_the_road`).
    #[test]
    fn rivals_lane_follows_the_plan_and_stays_on_the_road() {
        let mut car = test_car();
        car.pos = Vec3::new(1.0, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        // a slower car 10 nodes ahead on our low-offset side, 6 m of road each side
        let slow = Traffic { slot: 1, node: 20, offset: 0.5, lane: 0.0, speed: 10.0, width: 2.1, length: 4.4, align: 1.0, s: 20.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let mut a = ai(0);
        a.set_style(AiStyle::Rivals, Character { aggression: 1.0, ..Character::default() });
        a.reset(&car);
        a.racecraft.past_start();
        a.drive(&car, 0.02, &[slow]);
        a.drive(&car, 0.02, &[slow]);
        assert_eq!(a.racecraft().mode, crate::racecraft::Mode::Attack, "20 m/s faster: pass at once");
        // one tick of the ramp: LANE_RATE x 0.02 s
        assert!((a.traffic().lane.abs() - LANE_RATE.get() * 0.02).abs() < 1e-5, "lane {}", a.traffic().lane);
        for _ in 0..200 {
            a.drive(&car, 0.02, &[slow]);
        }
        let (lane, target) = (a.traffic().lane, a.racecraft().plan.lane_target);
        assert!((lane - target).abs() < 1e-4 && lane.abs() <= 6.0 - 1.05, "lane {lane} target {target}");
        // behind the slow car in its lane the keeper has the brake on
        let mut b = ai(0);
        b.set_style(AiStyle::Rivals, Character::default());
        car.pos = Vec3::new(0.5, 0.0, 10.0);
        b.reset(&car);
        b.racecraft.past_start();
        let i = b.drive(&car, 0.02, &[slow]);
        assert!(i.throttle == 0.0 && i.brake > 0.5, "throttle {} brake {}", i.throttle, i.brake);
        // at the start it only lifts: a car that starts slower is not braked for until the two are about to touch
        let mut b = ai(0);
        b.set_style(AiStyle::Rivals, Character::default());
        b.reset(&car);
        let i = b.drive(&car, 0.02, &[slow]);
        assert!(i.brake == 0.0, "throttle {} brake {}", i.throttle, i.brake);
    }

    /// A ring of radius `r` metres that turns right all the way round, a node a metre.
    fn ring_line(r: f32) -> RacingLine {
        let n = (std::f32::consts::TAU * r) as usize;
        let nodes = (0..n)
            .map(|i| {
                let a = i as f32 / r;
                Node { x: r * (1.0 - a.cos()), z: r * a.sin(), w_left: 6.0, w_right: 6.0, dir: [a.sin(), 0.0, a.cos()], radius: r, corner: 0 }
            })
            .collect();
        RacingLine { nodes, corners: vec![Corner { id: 0, nodes: n as i32, min_radius: r }] }
    }

    /// Phase 8: a Rivals driver on its lane in a bend turns the wheel by what its own car needs to turn with the bend:
    /// the bend's turning rate over the car's at full lock. Twice the turn force, half the lock.
    #[test]
    fn rivals_steers_a_bend_by_its_own_car() {
        let line = ring_line(100.0);
        let q = &line.nodes[100];
        let (h, v) = (0.02, 40.0);
        let lock = |turn_force: f32| {
            let mut car = Car::new(test_car().p, Vec3::new(q.x, 0.0, q.z), Vec3::from(q.dir));
            (car.p.turn_force, car.vel.z, car.wheel_contact) = (turn_force, v, [true; 4]);
            let mut a = rivals(&line);
            a.reset(&car);
            a.racecraft.past_start();
            a.drive(&car, h, &[]);
            a.drive(&car, h, &[]);
            assert_eq!((a.terms.hold, a.terms.pull, a.terms.flight), (1.0, 1.0, None));
            (a.raw_steer, car.p.handling(h, &Material::default().surface()).turn)
        };
        let (steer, turn) = lock(14000.0);
        assert!((steer * turn / (v / 100.0) - 1.0).abs() < 0.03, "lock {steer} at {turn} rad/s a lock: {} rad/s for the bend's {}", steer * turn, v / 100.0);
        let (strong, _) = lock(28000.0);
        assert!((strong / steer - 0.5).abs() < 0.01, "{strong} against {steer}");
    }

    /// #594: a recovering Rivals car takes the flattest way back that is clear of the walls, the next one after an
    /// attempt that failed (round the list), and with no walls known simply the next one.
    #[test]
    fn the_recovery_aims_along_a_way_clear_of_the_walls() {
        let mut a = rivals(&straight_line());
        // 17 m left of node 100 (the line runs along +z; left is -x), as on Olympos' square
        (a.pos, a.node) = ((-17.0, 100.0), 100);
        assert_eq!(a.rejoin_aim(100, -17.0, 0), (0, 126), "no walls known: the flattest, 1.5 x 17 m ahead");
        assert_eq!(a.rejoin_aim(100, -17.0, 2).0, 2, "no walls known: the attempt's own");
        // the square open to the left up to node 109, a 5 m wall from node 110 on (the gate)
        let walls: Vec<[f32; 2]> = (0..200).map(|i| [if i >= 110 { 5.0 } else { f32::MAX }, f32::MAX]).collect();
        a.set_walls(&walls);
        assert!(!a.way_clear(100, 126) && !a.way_clear(100, 114), "the flat ways cross the gate's wall");
        assert_eq!(a.rejoin_aim(100, -17.0, 0), (2, 107), "the steeper 0.4 x 17 m: the first clear way");
        assert_eq!(a.rejoin_aim(100, -17.0, 3), (3, 100), "after it failed: square to the line");
        assert_eq!(a.rejoin_aim(100, -17.0, 4), (4, 91), "after that: behind the car");
        assert_eq!(a.rejoin_aim(100, -17.0, 5), (2, 107), "round the list, the flat ones still closed");
        // a car right at the gate's end: no way is clear, the attempt's own (the next attempt, after a back-up, the next)
        a.pos = (-17.0, 107.0);
        assert_eq!(a.rejoin_aim(107, -17.0, 1).0, 1);
        // on another line (a route) the walls are not this line's: the attempt's own
        a.route = 1;
        assert_eq!(a.rejoin_aim(100, -17.0, 1).0, 1);
    }

    /// #594: the recovery steers at its aim (positive = right), full lock when the aim is behind, and is done only on
    /// the road heading along the line.
    #[test]
    fn the_recovery_steers_at_its_aim_and_ends_heading_along_the_line() {
        let mut a = rivals(&straight_line());
        (a.pos, a.node) = ((-17.0, 100.0), 100);
        let (steer, throttle, brake) = a.recover_rivals(100, -17.0, 1.0, 0.0, 1.0, 0.0, 1.0, false, (0.0, 0.0));
        assert!(a.recover && steer > 0.0, "left of the line heading along: a right turn, {steer}");
        assert_eq!((throttle, brake), (1.0, 0.0), "standing: drive");
        // facing backwards: the aim (ahead on the line, to the right) is behind; full lock to the left (towards +x)
        let (steer, ..) = a.recover_rivals(100, -17.0, -1.0, 0.0, -1.0, 0.0, 1.0, false, (0.0, 0.0));
        assert_eq!(steer, -1.0);
        // pointing away from the aim fast: brake for the turn
        let (_, throttle, brake) = a.recover_rivals(100, -17.0, -1.0, 0.0, -1.0, RECOVER_SPEED.get(), 1.0, false, (0.0, 0.0));
        assert_eq!((throttle, brake), (0.0, 1.0));
        // the mirror image: right of the line, a left turn
        let mut b = rivals(&straight_line());
        (b.pos, b.node) = ((17.0, 100.0), 100);
        let (steer, ..) = b.recover_rivals(100, 17.0, 1.0, 0.0, 1.0, 0.0, 1.0, false, (0.0, 0.0));
        assert!(steer < 0.0, "{steer}");
        // on the road square to the line: not done; heading along it: done
        b.pos = (1.0, 100.0);
        b.recover_rivals(100, 1.0, 0.0, -1.0, 0.0, 5.0, 1.0, false, (0.0, 0.0));
        assert!(b.recover);
        b.recover_rivals(100, 1.0, 1.0, 0.0, 1.0, 5.0, 1.0, false, (0.0, 0.0));
        assert!(!b.recover);
    }

    /// #599: the wall guard turns a car away from a wall its side would reach within `EDGE_GUARD_T` at its sideways rate,
    /// and leaves it alone short of it, with no walls known, or between walls closer than the car's room.
    #[test]
    fn the_wall_guard_turns_a_car_away_from_a_wall_it_would_reach() {
        let (line, _) = ledge();
        let mut a = rivals(&line);
        let v = 50.0;
        assert_eq!(a.edge_guard(100, v, -1.0, -2.0), 0.0, "no walls known");
        // a wall 2.5 m left of the line from node 150 on
        let walls: Vec<[f32; 2]> = (0..400).map(|i| [if i >= 150 { 2.5 } else { f32::MAX }, f32::MAX]).collect();
        a.set_walls(&walls);
        assert_eq!(a.edge_guard(100, v, -1.0, -2.0), 0.0, "the wall is further than the guard looks");
        assert_eq!(a.edge_guard(140, v, 0.0, 0.0), 0.0, "on the line, not drifting");
        let w = a.edge_guard(140, v, -1.0, -2.0);
        assert!(w > 0.0, "drifting left towards the wall: turn right, {w}");
        assert!(a.edge_guard(140, v, -1.0, -4.0) > w, "faster towards it: more");
        assert_eq!(a.edge_guard(140, v, -1.0, 2.0), 0.0, "drifting away from it");
        // the right side the same way round
        a.set_walls(&walls.iter().map(|&[l, r]| [r, l]).collect::<Vec<_>>());
        assert!(a.edge_guard(140, v, 1.0, 2.0) < 0.0);
        // walls on both sides closer than the car's room: left to the lane hold
        a.set_walls(&vec![[0.8, 0.8]; 400]);
        assert_eq!(a.edge_guard(140, v, -0.5, -2.0), 0.0);
        // another line's walls are not taken
        a.set_walls(&walls[..399]);
        assert_eq!(a.edge_guard(140, v, -1.0, -2.0), 0.0);
    }

    /// A straight of 400 nodes whose ground is level up to node 200 and falls 10 % from there.
    fn ledge() -> (RacingLine, Vec<f32>) {
        let nodes = (0..400).map(|i| Node { x: 0.0, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: 0.0, corner: 0 }).collect();
        (RacingLine { nodes, corners: vec![Corner { id: 0, nodes: 400, min_radius: 0.0 }] }, (0..400).map(|i| -0.1 * (i as f32 - 200.0).max(0.0)).collect())
    }

    /// Phase 8: a flight is foreseen where the ground falls away faster than a car of that speed falls: from which
    /// speed, how soon, for how long; not on the flat, not out of sight, not once the car is down again.
    #[test]
    fn a_flight_is_foreseen_where_the_ground_falls_away() {
        let (line, ground) = ledge();
        let lift = lift_speeds(&line, &ground);
        assert_eq!(lift.len(), 400);
        assert!(lift[100] == f32::MAX && lift[300] == f32::MAX, "level and even ground: {} {}", lift[100], lift[300]);
        assert!(lift[200] > 19.0 && lift[200] < 22.0, "the ledge throws a car off from {} m/s", lift[200]);
        let mut a = rivals(&line);
        assert!(a.flight_ahead(150, 60.0, 1.0).is_none(), "no ground known");
        a.set_ground(&ground, &lift);
        assert!(a.flight_ahead(150, 18.0, 5.0).is_none(), "too slow to fly");
        let f = a.flight_ahead(150, 60.0, 1.0).expect("a flight ahead");
        assert!(f.off_in > 0.8 && f.off_in < 0.95 && f.air > 0.45 && f.air < 0.7, "{f:?}");
        assert!(f.turn.abs() < 1e-4 && f.aim.abs() < 1e-4, "a straight line: {f:?}");
        assert!(a.flight_ahead(100, 60.0, 1.0).is_none(), "out of sight");
        assert!(a.flight_ahead(215, 60.0, 1.0).is_some_and(|f| f.off_in == 0.0), "in the air");
        assert!(a.flight_ahead(260, 60.0, 1.0).is_none(), "down again");
        // (arrays of another line are not taken)
        a.set_ground(&ground[..399], &lift[..399]);
        assert!(a.flight_ahead(150, 60.0, 1.0).is_none());
    }

    /// Phase 8: a Rivals driver a metre off its lane steers back to it; just before a take-off and in the air its hands
    /// are still (on a straight: the wheel straight), and after the landing the correction comes back over `LAND_EASE`.
    #[test]
    fn rivals_hands_are_still_before_a_take_off_and_in_the_air() {
        let (line, ground) = ledge();
        let mut a = rivals(&line);
        a.set_ground(&ground, &lift_speeds(&line, &ground));
        let mut car = test_car();
        (car.p.turn_force, car.vel.z) = (14000.0, 60.0);
        let h = 0.02;
        (car.pos.x, car.pos.z) = (1.0, 100.0);
        a.reset(&car);
        a.racecraft.past_start();
        let mut at = |a: &mut GameAi, node: f32, down: bool| {
            (car.pos, car.wheel_contact) = (Vec3::new(1.0, 0.0, node), [down; 4]);
            a.drive(&car, h, &[]);
            (a.raw_steer, a.terms.hold, a.terms.pull)
        };
        at(&mut a, 100.0, true);
        let (steer, hold, pull) = at(&mut a, 100.0, true);
        assert!(steer < -0.01 && hold == 1.0 && pull == 1.0, "back to the lane: {steer} {hold} {pull}");
        // 0.6 s before the take-off: no more pull to the lane, the heading is still held
        let (_, hold, pull) = at(&mut a, 166.0, true);
        assert_eq!((hold, pull), (1.0, 0.0));
        // 0.1 s before it, and in the air: nothing
        assert_eq!(at(&mut a, 196.0, true), (0.0, 0.0, 0.0));
        assert_eq!(at(&mut a, 220.0, false), (0.0, 0.0, 0.0));
        // down again: the hold comes back
        let (_, hold, _) = at(&mut a, 300.0, true);
        assert!((hold - h / LAND_EASE.get()).abs() < 1e-5, "{hold}");
        for _ in 0..10 {
            at(&mut a, 300.0, true);
        }
        let (steer, hold, pull) = at(&mut a, 300.0, true);
        assert!(steer < -0.01 && hold == 1.0 && pull == 1.0, "{steer} {hold} {pull}");
    }

    /// #600: still hands before a take-off on a straight turn the nose back to the line when it points off it (here
    /// left: the car slides to its right), and are straight when it points along it.
    #[test]
    fn rivals_still_hands_take_the_nose_back_to_the_line() {
        let (line, ground) = ledge();
        let still = |slide: f32| {
            let mut a = rivals(&line);
            a.set_ground(&ground, &lift_speeds(&line, &ground));
            let mut car = test_car();
            (car.p.turn_force, car.vel.z, car.vel.x) = (14000.0, 60.0, slide);
            (car.pos.x, car.pos.z) = (0.0, 100.0);
            a.reset(&car);
            a.racecraft.past_start();
            for z in [100.0, 100.0, 196.0] {
                (car.pos, car.wheel_contact) = (Vec3::new(0.0, 0.0, z), [true; 4]);
                a.drive(&car, 0.02, &[]);
            }
            assert_eq!((a.terms.hold, a.terms.pull), (0.0, 0.0), "still");
            a.raw_steer
        };
        assert_eq!(still(0.0), 0.0);
        let s = still(3.0);
        assert!(s > 0.01, "nose 2.9 degrees left: steer right {s}");
    }

    /// #577: an attacker's braking window opens `brake_bias` nodes later, by at most half of it; Classic's is the original's.
    #[test]
    fn rivals_brake_bias_opens_the_window_later() {
        let mut a = ai(0);
        a.inject_history(150, 40, 1.0);
        assert_eq!(a.window(), 40);
        // Classic never reads the plan
        a.racecraft.plan.brake_bias = 15.0;
        assert_eq!(a.window(), 40);
        a.set_style(AiStyle::Rivals, Character::default());
        assert_eq!(a.window(), 40, "no attack: no bias");
        a.racecraft.plan.brake_bias = 15.0;
        assert_eq!(a.window(), 25);
        // 10 nodes inside the planned window the car would brake; the attacker not yet
        assert!(in_zone(120, 150, 40) && !in_zone(120, 150, a.window()));
        a.racecraft.plan.brake_bias = 1000.0;
        assert_eq!(a.window(), 20, "never more than half the window");
        // an early brake opens it sooner, by at most the window again
        a.racecraft.plan.brake_bias = -3.0;
        assert_eq!(a.window(), 43);
        a.racecraft.plan.brake_bias = -1000.0;
        assert_eq!(a.window(), 80);
    }

    /// #404: a human's traffic record is only tracked (node, speed, alignment, offset); `drive` would move its lane.
    #[test]
    fn human_track_keeps_the_lane_as_initialised() {
        let mut car = test_car();
        car.pos = Vec3::new(0.3, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        // a slower car 10 nodes ahead, a little to the side: the full AI shifts its lane to pass it
        let slow = Traffic { slot: 1, node: 20, offset: 0.5, lane: 0.0, speed: 10.0, width: 2.1, length: 4.4, align: 1.0, s: 20.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let mut full = ai(0);
        full.reset(&car);
        full.drive(&car, 0.02, &[slow]);
        assert!(full.traffic().lane != 0.0, "the scenario must move an AI's lane");

        let mut human = ai(0);
        human.reset(&car);
        for _ in 0..10 {
            human.track(&car);
        }
        let t = human.traffic();
        assert_eq!(t.lane, 0.0);
        assert_eq!(t.node, 10);
        assert_eq!(t.speed, 30.0);
        assert!((t.align - 1.0).abs() < 1e-4);
        assert!((t.offset.abs() - 0.3).abs() < 1e-4, "offset {}", t.offset);
    }

    /// #403, CLASSIC 0x4081da: the lane is `lane += shift` with no clamp, so a car that keeps passing on the
    /// right aims past the road edge (the original's traced lane reaches −11 / +16.6 m on Olympos).
    #[test]
    fn traffic_lane_can_leave_the_road() {
        let mut car = test_car();
        car.pos = Vec3::new(1.0, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        // a slower car 10 nodes ahead on our low-offset side: pass it on the right, +0.2 m per tick
        let slow = Traffic { slot: 1, node: 20, offset: 0.5, lane: 0.0, speed: 10.0, width: 2.1, length: 4.4, align: 1.0, s: 20.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let mut a = ai(0);
        a.reset(&car);
        for _ in 0..40 {
            a.drive(&car, 0.02, &[slow]);
        }
        // 6 m of road on the right; the old clamp held the lane at 6 − 1.5 = 4.5 m
        assert!(a.traffic().lane > 6.0, "lane {}", a.traffic().lane);
    }

    /// #379, CLASSIC 0x40882b: pass 2 sees a slower car just past the finish line (small node index) as ahead when
    /// `gap + N < need`; further round the ring it stays behind.
    #[test]
    fn traffic_sees_across_the_finish_line() {
        // a slower car at node 3 of the 200-node ring, on our low-offset side; need = (30 − 10)·5 = 100 nodes
        let slow = Traffic { slot: 1, node: 3, offset: 0.5, lane: 0.0, speed: 10.0, width: 2.1, length: 4.4, align: 1.0, s: 3.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let lane_after = |z: f32| {
            let mut car = test_car();
            car.pos = Vec3::new(1.0, 0.0, z);
            car.vel = Vec3::new(0.0, 0.0, 30.0);
            let mut a = ai(0);
            a.reset(&car);
            a.drive(&car, 0.02, &[slow]);
            a.traffic().lane
        };
        // node 195: 8 nodes ahead across the line, pass it on the right (+0.2 m)
        assert!((lane_after(195.0) - 0.2).abs() < 1e-6, "lane {}", lane_after(195.0));
        // node 100: 103 nodes ahead across the line, beyond `need`: not seen
        assert_eq!(lane_after(100.0), 0.0);
    }

    /// #379, CLASSIC 0x408861: the walk reaches a level car that comes after this one in the race-order array too
    /// (last, 0x4089f3), so both of two level cars drifting together move apart.
    #[test]
    fn level_car_behind_in_the_array_is_seen() {
        let mut car = test_car();
        car.pos = Vec3::new(1.0, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        // the other car on the same node, a higher slot (after us in the array), on our low-offset side
        let level = Traffic { slot: 1, node: 10, offset: 0.5, lane: 0.0, speed: 30.0, width: 2.1, length: 4.4, align: 1.0, s: 10.0, race_m: 0.0, steered: true, pos: (0.0, 0.0), route: 0 };
        let mut a = ai(0);
        a.reset(&car);
        // drifting towards it (lateral velocity of the previous tick < 0): move away to the right
        a.inject(10, 0.0, 1.0, -1.0);
        a.drive(&car, 0.02, &[level]);
        assert!((a.traffic().lane - 0.2).abs() < 1e-6, "lane {}", a.traffic().lane);
    }

    #[test]
    fn injected_history_and_moods_replace_our_own() {
        // diagnosis hooks (aiaudit, #403 Phase 4): a traced look / window / ramp is what the next tick starts from, and a
        // traced mood vector replaces the walk for that tick (the rng is not advanced)
        let mut car = test_car();
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        let mut a = ai(0);
        a.reset(&car);
        a.inject_history(15, 7, 0.75);
        a.mood_override = Some([0.1, 0.9, 0.3]);
        let rng = a.rng;
        let inp = a.drive(&car, 0.02, &[]);
        let (_, _, ramp, mood) = a.history();
        assert_eq!(mood, [0.1, 0.9, 0.3]);
        assert_eq!(a.rng, rng, "the walk is skipped");
        assert!(a.terms.boost, "mood1 0.9 > 1 - eagerness");
        assert_eq!(a.terms.look, 15);
        assert_eq!(a.terms.window, 7);
        // the ramp rose from the injected 0.75 by 0.25/s and capped the throttle
        assert!((ramp - 0.755).abs() < 1e-4 && (inp.throttle - 0.755).abs() < 1e-4, "ramp {ramp} throttle {}", inp.throttle);
        a.mood_override = None;
        a.drive(&car, 0.02, &[]);
        assert_ne!(a.rng, rng, "the walk runs again");
    }

    #[test]
    fn window_is_the_truncated_node_count() {
        // 0x408774..0x40878d: a corner target of 10 m/s at 30 m/s with decel -20 m/s²: (100 - 900) / -20 · 0.5 = 20 nodes
        assert_eq!(window_nodes(100.0, 30.0, -20.0), 20);
        // truncated, not rounded (__CHP 0x4914be): 19.75 -> 19
        assert_eq!(window_nodes(100.0, 29.9, -20.0), 19);
    }

    #[test]
    fn straight_look_keeps_the_last_window() {
        // 0x407ef6 (#403 Phase 4): with a straight look the window is not planned; the previous value stays
        let mut car = test_car();
        car.vel = Vec3::new(0.0, 0.0, 30.0);
        let mut a = ai(0);
        a.reset(&car);
        assert_eq!(a.radius[a.look], 0.0, "the test line starts on a straight");
        a.inject_history(a.look, 7, 1.0);
        a.drive(&car, 0.02, &[]);
        assert_eq!(a.history().1, 7);
    }

    #[test]
    fn braking_zone_is_a_raw_index_compare() {
        // a corner 100 nodes ahead with a 60-node zone: outside, then inside
        assert!(!in_zone(1000, 1100, 60));
        assert!(in_zone(1050, 1100, 60));
        // the look target wrapped past the finish line (small index): the car on the last straight is "inside"
        assert!(in_zone(1990, 70, 30), "wrapped look counts as inside (#378)");
        assert!(in_zone(1990, 70, 0));
    }

    /// #555, CLASSIC 0x407d51..0x407d80: wheelspin under the pedal cuts the throttle and drops the ramp to 0.5; the ramp
    /// then climbs back at THROTTLE_RAMP.
    #[test]
    fn wheelspin_cuts_the_throttle_and_the_ramp_climbs_back() {
        let mut car = test_car();
        car.pos = Vec3::new(0.0, 0.0, 10.0);
        car.vel = Vec3::new(0.0, 0.0, 3.0);
        let mut a = ai(0);
        a.reset(&car);
        car.wheelspin = true;
        let i = a.drive(&car, 0.02, &[]);
        assert_eq!(i.throttle, 0.0);
        assert_eq!(a.ramp, 0.5);
        car.wheelspin = false;
        let i = a.drive(&car, 0.02, &[]);
        assert!((i.throttle - (0.5 + 0.02 * THROTTLE_RAMP.get())).abs() < 1e-4, "throttle {}", i.throttle);
    }

    /// Phase 6: a straight of 1000 nodes and a route: the same but nodes 400..=500 swing 8 m to the right.
    fn straight_and_route() -> (RacingLine, RouteLine) {
        let node = |i: usize, x: f32| Node { x, z: i as f32, w_left: 6.0, w_right: 6.0, dir: [0.0, 0.0, 1.0], radius: 0.0, corner: 0 };
        let main = RacingLine { nodes: (0..1000).map(|i| node(i, 0.0)).collect(), corners: vec![Corner { id: 0, nodes: 1000, min_radius: 0.0 }] };
        let bump = |i: usize| if (400..=500).contains(&i) { 8.0 * (std::f32::consts::PI * (i - 400) as f32 / 100.0).sin().powi(2) } else { 0.0 };
        let line = RacingLine { nodes: (0..1000).map(|i| node(i, bump(i))).collect(), corners: main.corners.clone() };
        (main, RouteLine { name: "lay-by".into(), line, from: 401, to: 499, caps: None, rows: Vec::new(), gain: 1.0, own: Vec::new(), soft: vec![false; 1000], parts: 1, ground: Vec::new(), lift: Vec::new() })
    }

    /// A car at node `i` of the line it follows, at 40 m/s.
    fn car_on(a: &GameAi, i: usize) -> Car {
        let mut car = test_car();
        (car.pos.x, car.pos.z, car.vel.z) = (a.x[i], i as f32, 40.0);
        car
    }

    /// Phase 6: a route is taken from its approach (a braking distance before its line leaves the main one), followed,
    /// and left past its end; the others are told which line the car is on, and where it is along the main one.
    #[test]
    fn a_route_is_taken_at_its_approach_followed_and_left_past_its_end() {
        let (main, route) = straight_and_route();
        let mut a = rivals(&main);
        a.set_routes(std::slice::from_ref(&route), 0);
        a.route_force = Some(1);
        a.reset(&car_on(&a, 100));
        let mut on_at = None;
        for i in 100..700 {
            let car = car_on(&a, i);
            a.drive(&car, 0.02, &[]);
            let t = a.traffic();
            if a.route() == 1 && on_at.is_none() {
                on_at = Some(i);
            }
            // the tracker follows whichever line the car is on: no offset on either
            assert!(t.offset.abs() < 0.05 && t.route == a.route(), "node {i}: offset {} on line {}", t.offset, t.route);
            // metres along the main line: node numbers, on the route too (its 8 m swing is longer than the straight)
            assert!((t.s - i as f32).abs() < 1.0, "node {i}: s {}", t.s);
            if (401..=499).contains(&i) {
                assert_eq!(a.route(), 1, "node {i}");
            }
        }
        // chosen well before the line leaves (the braking distance from 40 m/s and 40 nodes), not from the start
        let on_at = on_at.expect("the route was taken");
        assert!((250..=385).contains(&on_at), "taken at node {on_at}");
        assert_eq!((a.route(), a.routes_taken()), (0, 1));
        // told to stay on the main line: never
        let mut b = rivals(&main);
        b.set_routes(std::slice::from_ref(&route), 0);
        b.route_force = Some(0);
        for i in 100..700 {
            let mut car = test_car();
            (car.pos.z, car.vel.z) = (i as f32, 40.0);
            b.drive(&car, 0.02, &[]);
            assert_eq!(b.route(), 0);
        }
        // its own choice: a route practice found no quicker (or not quick enough) is never taken
        for gain in [0.0, ROUTE_MIN_GAIN.get() * 0.5] {
            let mut c = rivals(&main);
            c.set_routes(&[RouteLine { gain, ..route.clone() }], 0);
            for i in 100..700 {
                let mut car = test_car();
                (car.pos.z, car.vel.z) = (i as f32, 40.0);
                c.drive(&car, 0.02, &[]);
                assert_eq!(c.route(), 0, "gain {gain}");
            }
        }
    }

    /// Phase 6: the route a car is on is part of its state: a rewind puts it back on that line.
    /// #588: a car model with its own table of a route drives its rows and decides by its gain; another car model the
    /// shared ones.
    #[test]
    fn a_car_takes_its_own_table_of_a_route() {
        let (main, mut route) = straight_and_route();
        let n = main.nodes.len();
        route.caps = Some(vec![f32::MAX; n]);
        (route.rows, route.gain) = (vec![(450, 30.0)], 0.1);
        route.own = vec![crate::practice::OwnRoute { car: 5, gain: 0.9, caps: vec![(450, 40.0), (460, 41.0)] }];
        for (car, gain, at450, at460) in [(5, 0.9, 40.0, 41.0), (6, 0.1, 30.0, f32::MAX)] {
            let mut a = rivals(&main);
            a.set_caps(Some(&vec![f32::MAX; n]));
            a.set_routes(std::slice::from_ref(&route), car);
            let alt = &a.alts[0];
            assert_eq!((alt.gain, alt.line.cap[450], alt.line.cap[460]), (gain, at450, at460), "car {car}");
        }
    }

    #[test]
    fn the_route_is_in_the_saved_state() {
        let (main, route) = straight_and_route();
        let mut a = rivals(&main);
        a.set_routes(std::slice::from_ref(&route), 0);
        a.route_force = Some(1);
        a.reset(&car_on(&a, 300));
        for i in 300..450 {
            let car = car_on(&a, i);
            a.drive(&car, 0.02, &[]);
        }
        assert_eq!(a.route(), 1);
        let saved = a.state();
        for i in 450..600 {
            let car = car_on(&a, i);
            a.drive(&car, 0.02, &[]);
        }
        assert_eq!(a.route(), 0);
        a.set_state(&saved);
        assert_eq!(a.route(), 1);
        let car = car_on(&a, 450);
        assert!((car.pos.x - 8.0).abs() < 0.01);
        a.track(&car);
        assert!(a.traffic().offset.abs() < 0.05, "offset {}", a.traffic().offset);
        // a respawn puts the car on the main line
        a.reset(&car);
        assert_eq!(a.route(), 0);
    }

    /// Phase 6: a car on another line is seen where it stands on this car's line; one well off this road not at all.
    #[test]
    fn a_car_on_another_line_is_seen_where_it_stands() {
        let (main, route) = straight_and_route();
        let mut a = rivals(&main);
        a.set_routes(std::slice::from_ref(&route), 0);
        let other = |node: usize, x: f32| Traffic { slot: 1, node, offset: 0.0, lane: 0.5, speed: 40.0, width: 2.1, length: 4.4, align: 1.0, race_m: 0.0, s: node as f32, steered: true, pos: (x, node as f32), route: 1 };
        // on the route 3 m to the right of this car's line: its offset here is 3 m, its lane half a metre beyond
        let seen = a.in_my_frame(&other(420, 3.0)).expect("on this road");
        assert!((seen.offset - 3.0).abs() < 0.01 && (seen.lane - 3.5).abs() < 0.01 && seen.node == 420 && seen.route == 0, "{seen:?}");
        // 8 m to the right is still beside the road (6 m wide either side, and 6 m more); 14 m is another road
        assert!(a.in_my_frame(&other(450, 8.0)).is_some());
        assert!(a.in_my_frame(&other(450, 14.0)).is_none());
        // a car on the same line is taken as it is
        let same = Traffic { route: 0, ..other(450, 14.0) };
        assert_eq!(a.in_my_frame(&same).map(|t| (t.offset, t.lane)), Some((0.0, 0.5)));
    }
}
