//! RIVALS (#577): drivers with a character, a racecraft layer over the line follower. Design, not RE: the original's
//! AI (`ai.rs`, 0x407800) follows the ai.dat line and only ever shifts its lane 0.2 m per tick past a slower car. With
//! `AiStyle::Rivals` this layer looks at the cars around each AI car and hands the controller four numbers every tick
//! (`Plan`): a lane to aim for, a `pace` factor on the corner speed, a `brake_bias` in nodes (late braking) and a
//! `pedal_cap` (lift or brake behind a car). `AiStyle::Classic` never touches any of this.
//!
//! Phase 1 built the pieces and used only `pace`. Phase 2 (attack) adds the modes `Pressure`, `Attack` and `SideBySide`
//! and replaces the original's traffic block under Rivals: a car follows the one ahead at a time gap, commits to a side
//! (the inside before a corner, the roomier side on a straight), brakes later and pushes its corner speed, and keeps a
//! car's width from a car beside it.
//!
//! Phase 3 adds the start, `Defend` and `Yield`. At the start (to its first braking point) a car keeps its grid column,
//! chooses no attacks and does not brake for a slower starter: merging both columns onto the line at the gap of the
//! race sent a braking wave down the field. A car under threat covers the inside of the next corner: one move per
//! straight, never in the braking zone or against a car half alongside, so an attacker beats it by switching to the
//! other side (once per attack). A car about to be lapped keeps to the outside and eases off. The human's car is seen
//! like any other: by where it is, since nothing writes its lane. The mistakes are phase 4.
//!
//! What the numbers are built on [O: one Rivals car traced on track 2, Medium]: a braking zone is short (297 -> 252
//! km/h in about 55 nodes) and ends at the corner speed, so braking N nodes later gains only N x (1 - v_corner /
//! v_entry) metres: `brake_bias` is a time (`BRAKE_LATE`) times the corner speed, and the pass is made by the pace push
//! and the inside lane's shorter arc. The steering law is slow for a clamped lane (the original lets its lane run 12 m
//! off the line): Rivals has its own lane hold (`HOLD_RATE`; since phase 8 the whole steering law is its own, `GameAi::steer_rivals`).
//!
//! The sim is deterministic (replays and ghosts re-simulate the AI, rewind snapshots `AiState`): everything this layer
//! remembers lives in `Racecraft`, which sits inside `AiState`, and all randomness comes from the car's own `rng`.

use crate::ai::{watcom_rand, Traffic};
use crate::session::{AiStyle, Driver};

motor_tune::tunable! {
    /// Rivals: how far each driver's pace differs from the line's corner speed. 1.0 = the character table's pace
    /// (0.97 slowest .. 1.02 quickest of the shipped drivers), 0 = every Rivals driver plans with the Classic corner speed,
    /// 2 = twice the difference [design choice].
    /// range: 0..3
    /// area: AI/Rivals
    PACE_SPREAD: f32 = 1.0;
    /// Rivals (#592): where a car alone on its practice table slid this little or less (the largest slip angle over
    /// `PACE_SLIP_AHEAD`), a driver's pace above the table's and an attacker's push apply in full. The tables keep
    /// slip angles from 3 degrees on (`practice::SLIP_ROW`): under that this reads every node as free. Lone cars slide
    /// 1.1-1.8 degrees at the median node, 4-5 at the 97th percentile, 6.2-6.8 in OkkunSpeedway's S [design choice].
    /// range: 3..15
    /// unit: deg
    /// area: AI/Rivals
    pub PACE_SLIP_FREE: f32 = 4.5;
    /// Rivals (#592): where a car alone on its practice table slid this much or more, no driver plans above the table's
    /// speed: the table is at the grip's limit there (between the two, in proportion) [design choice].
    /// range: 3..20
    /// unit: deg
    /// area: AI/Rivals
    pub PACE_SLIP_FULL: f32 = 6.0;
    /// Rivals (#592): how far ahead (m) a node looks for the slip of the bend to come: the speed into a bend decides
    /// the slide in it, so 150 m (about the braking distance into OkkunSpeedway's S at 250 km/h) holds the pace through
    /// the braking zone. Hotspot spins at the S over 16 branches: 60 m 19.9, 150 m 19.0, 300 m 17.9 (HEAD 26.9; the
    /// three within noise of each other; 300 m costs the winner twice the time). Read when the race sets the table
    /// (`GameAi::set_slip`) [design choice].
    /// range: 0..300
    /// unit: m
    /// applies: reload
    /// area: AI/Rivals
    pub PACE_SLIP_AHEAD: f32 = 150.0;
    /// Rivals (phase 5): the factor on the original's corner speed law `sqrt(|R| x 9.82 x AI[8])` for a corner the
    /// practice tables do not cover. 1.25 is the original's corner boost (x 1.5625 on the speed squared), which its eager
    /// drivers have on most of the time [design choice].
    /// range: 0.8..1.8
    /// area: AI/Rivals
    pub CORNER_BASE: f32 = 1.25;
    /// Rivals (phase 5): how much corner speed a driver with no eagerness gives away (the original switches its corner
    /// boost on and off by a mood; a Rivals driver has a steady share of it): the factor is `1 - this x (1 - Eagerness)`,
    /// 0.965 at the shipped profiles' least (0.65) [design choice].
    /// range: 0..0.3
    /// area: AI/Rivals
    pub EAGER_SPREAD: f32 = 0.10;
    /// Rivals (phase 5): the deceleration a driver plans its braking with, as a share of the original's planning value
    /// (28000 / mass, m/s^2) [design choice].
    /// range: 0.5..1.5
    /// area: AI/Rivals
    pub BRAKE_PLAN: f32 = 1.0;
    /// Rivals (phase 5): the pedal goes from full throttle to none over this much speed around the speed the road
    /// ahead allows, and on to full brake over twice as much above it [design choice].
    /// range: 0.5..10
    /// unit: m/s
    /// area: AI/Rivals
    pub PEDAL_BAND: f32 = 2.0;
    /// Rivals (phase 5): the throttle at exactly the allowed speed (what holds a corner's speed against the drag)
    /// [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    pub PEDAL_HOLD: f32 = 0.5;
    /// Rivals (phase 5): the braking curve is read this far ahead of the car, in seconds of driving: the pedal's own
    /// lag [design choice].
    /// range: 0..0.5
    /// unit: s
    /// area: AI/Rivals
    pub PEDAL_LEAD: f32 = 0.10;
    /// Rivals (phase 8): trim on the turning a bend asks of the wheel. 1 = what the driver's model of its own car says
    /// (`CarParams::handling`: the lock for a turning rate, from the car's turn force, inertia and the surface). Phase 5
    /// had one fitted number here for every car (0.65 lock per rad/s, right for the AI cars' turn force of 14000 and 14 %
    /// short for the player's Titan: 1.5-2 m wide through a whole hairpin) [design choice].
    /// range: 0.5..1.5
    /// area: AI/Rivals
    pub STEER_FF: f32 = 1.0;
    /// Rivals (phase 8): how far ahead the bend's curvature is read, as a share of the time the car's path takes to
    /// follow the wheel: its turning lags the wheel by about 0.08 s and its path lags its nose by about 0.12 s more
    /// (`Handling::yaw_lag`, `slip_lag`). Phase 5 read 0.08 s ahead: the car was 5 degrees behind the line at a quick
    /// change of direction and ran 1.1 m wide [O: Atlantika node 2400, 215 km/h] [design choice].
    /// range: 0..2
    /// area: AI/Rivals
    pub STEER_LEAD: f32 = 0.8;
    /// Rivals (phase 8): how firmly a driver holds its lane: the natural frequency of the correction, the same at
    /// every speed (the pull per metre off the lane is `this^2 / speed`). The original pulls by a fixed lock per metre
    /// and damps hard: an error took about a second to go at any speed [design choice].
    /// range: 1..8
    /// unit: rad/s
    /// area: AI/Rivals
    pub HOLD_RATE: f32 = 3.0;
    /// Rivals (phase 8): the damping ratio of the lane hold (1 = no overshoot, less = quicker with a little overshoot)
    /// [design choice].
    /// range: 0.3..2
    /// area: AI/Rivals
    pub HOLD_DAMP: f32 = 0.9;
    /// Rivals (phase 8): the most sideways acceleration a lane correction may ask for, on top of what the bend needs:
    /// a correction turns the car gently enough that a hop over a bump does not carry it into a slide [design choice].
    /// range: 2..60
    /// unit: m/s²
    /// area: AI/Rivals
    pub HOLD_ACC: f32 = 40.0;
    /// Rivals: the wall guard. A driver whose side, at its present sideways rate, would be past a wall beside the road
    /// within this many seconds of driving turns it back on top of the lane hold (past `HOLD_ACC`); 0 = no guard. The
    /// lane hold alone, clamped, let a car touch the wall corner 1.8 m inside Olympos' left apex at node 2805 and then
    /// cross the 5 m road into the far wall [O: Olympos, Hard, 16 branches of 56 races: spins at nodes 2750-2899 55.8 ->
    /// 16.1 a branch at 0.5 s; 0.3 s and 0.5 s threw SuperBee into a swing between the walls of the gate at 2844-2850,
    /// #599] [design choice].
    /// range: 0..1
    /// unit: s
    /// area: AI/Rivals
    pub EDGE_GUARD_T: f32 = 0.7;
    /// Rivals: the room the wall guard (`EDGE_GUARD_T`) keeps between the car's side and a wall [design choice, #599].
    /// range: -0.5..1
    /// unit: m
    /// area: AI/Rivals
    pub EDGE_GUARD_MARGIN: f32 = 0.0;
    /// Rivals (#594): a car recovering from far off the road drives at no more than this. Classic's recovery (0x249d) is at
    /// full throttle: a car rejoining a 5 m road square to it at 75-90 km/h crossed it into the far side's walls
    /// [O: `recoverprobe`, Olympos square at nodes 2780-2843] [design choice].
    /// range: 5..30
    /// unit: m/s
    /// area: AI/Rivals
    pub RECOVER_SPEED: f32 = 12.0;
    /// Rivals (#594): a recovering car is back once it is on the road and its heading this close to the line's (the
    /// alignment, cos of the angle); Classic's ends at the road edge, whatever the heading [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    pub RECOVER_ALIGN: f32 = 0.85;
    /// Rivals (#594): a recovering car aims at the line at least this far ahead of its node (m): the shortest lead, the
    /// steepest way back [design choice].
    /// range: 1..20
    /// unit: m
    /// area: AI/Rivals
    pub RECOVER_LEAD_MIN: f32 = 6.0;
    /// Rivals (phase 8): below this speed the lane pull no longer grows as the car slows [design choice].
    /// range: 3..40
    /// unit: m/s
    /// area: AI/Rivals
    pub HOLD_SPEED: f32 = 12.0;
    /// Rivals (phase 8): the share of the turning rate at which its car would start to slide that a driver asks for at
    /// the most (`Handling::slide_rate`: sideways speed against the surface's slide speed) [design choice].
    /// range: 0.3..1.2
    /// area: AI/Rivals
    pub SLIDE_SHARE: f32 = 0.9;
    /// Rivals (phase 8): this long before a take-off (`GameAi::flight_ahead`) a driver stops chasing its lane and points
    /// the car at where its lane is at the landing. In the air the tyres do nothing and the body keeps the turning rate
    /// it left the ground with, while the car flies straight: phase 5's drivers took off still correcting, turned 6
    /// degrees in 1.2 s of flight over Atlantika's big crest and landed crooked, on the hull [O] [design choice].
    /// range: 0..3
    /// unit: s
    /// area: AI/Rivals
    pub CREST_SETTLE: f32 = 0.8;
    /// Rivals (phase 8): this long before a take-off the hands are still, at the turning rate that brings the nose
    /// round to the line's direction by the landing [design choice].
    /// range: 0..1.5
    /// unit: s
    /// area: AI/Rivals
    pub CREST_STILL: f32 = 0.15;
    /// Rivals (phase 8): the share of the line's turn over a flight that the body is turned by in the air (1 = it
    /// lands pointing along the line and its path swings round to it, 0 = it lands pointing where it flew and has to
    /// be steered round) [design choice].
    /// range: 0..1.5
    /// area: AI/Rivals
    pub FLIGHT_TURN: f32 = 1.0;
    /// Rivals (#600): how much of the nose's present angle against the line the still hands before a take-off take
    /// back by the landing (1 = all: it lands along the line wherever it pointed at the take-off; 0 = phase 8's law,
    /// which took the nose to be along the line and turned it by the line's turn only) [design choice].
    /// range: 0..1.5
    /// area: AI/Rivals
    pub FLIGHT_NOSE: f32 = 1.0;
    /// Rivals (#600): `FLIGHT_NOSE` only for flights at least this long; over a shorter hop the nose's angle is left
    /// to the tyres after the landing (NeoCity, Hard: spins at nodes 2000-2299 7.7 a branch with every flight, 5.2
    /// from 0.4 s, and fewer at the bend after the hop at 2976) [design choice].
    /// range: 0..2
    /// unit: s
    /// area: AI/Rivals
    pub FLIGHT_NOSE_AIR: f32 = 0.4;
    /// Rivals (phase 8): after a landing the lane hold comes back over this long: no kick at the wheel [design choice].
    /// range: 0.02..2
    /// unit: s
    /// area: AI/Rivals
    pub LAND_EASE: f32 = 0.12;
    /// Rivals (phase 5): the gravity that holds a car down over a crest (the world's; the downforce `0.05 x speed` comes
    /// on top). Where the road falls away with radius Rv a car is weightless at `speed^2 / Rv` of it [design choice].
    /// range: 5..30
    /// unit: m/s²
    /// area: AI/Rivals
    pub CREST_G: f32 = 15.81;
    /// Rivals (phase 5): a driver does not take off over a crest when the line bends within this distance after it
    /// (a car in the air cannot turn: it flew for a second over Atlantika's crest at node 812 and landed 12 m wide of a
    /// 300 m bend) [design choice].
    /// range: 20..300
    /// unit: m
    /// area: AI/Rivals
    pub CREST_LAND: f32 = 110.0;
    /// Rivals (phase 5): a bend wider than this after a crest does not count: the car may fly [design choice].
    /// range: 100..3000
    /// unit: m
    /// area: AI/Rivals
    pub CREST_FREE: f32 = 800.0;
    /// Rivals (phase 5): the share of the take-off speed a driver keeps to over such a crest [design choice].
    /// range: 0.5..1.2
    /// area: AI/Rivals
    pub CREST_KEEP: f32 = 0.85;
    /// Rivals: cars further than this ahead of or behind a car (along the line, nodes are about 1 m apart) are not
    /// perceived [design choice].
    /// range: 10..200
    /// unit: m
    /// area: AI/Rivals
    pub SIGHT: f32 = 60.0;
    /// Rivals: how far ahead of a car the next corner is looked for [design choice].
    /// range: 50..1000
    /// unit: m
    /// area: AI/Rivals
    pub CORNER_SIGHT: f32 = 300.0;
    /// Rivals: how fast the lane a car steers to moves towards the lane its racecraft wants [design choice].
    /// range: 0.5..20
    /// unit: m/s
    /// area: AI/Rivals
    pub LANE_RATE: f32 = 4.0;
    /// Rivals: the room a car keeps between its side and the road edge when it plans a lane [design choice].
    /// range: 0..2
    /// unit: m
    /// area: AI/Rivals
    pub EDGE_MARGIN: f32 = 0.3;
    /// Rivals: what a bend adds to `EDGE_MARGIN` for the lane a car steers to (not for the room an attack looks for): in a
    /// bend a car strays a metre or more from its lane, mostly outwards [O: #579, `motorrace` off-road seconds]
    /// [design choice].
    /// range: 0..2
    /// unit: m
    /// area: AI/Rivals
    EDGE_MARGIN_BEND: f32 = 0.5;
    /// Rivals: the room a calm driver keeps between its side and the car beside it; the most aggressive driver keeps
    /// half of it. Never less than a car's width between the two centres. Phase 7 (firmer): 1.5 m left so much room
    /// that a player drove round the outside of every car [design choice].
    /// range: 0..3
    /// unit: m
    /// area: AI/Rivals
    SIDE_MARGIN: f32 = 0.5;
    /// Rivals: squeezed between the road edge and a car beside, a driver lifts only when that car is more than this far
    /// ahead (centre to centre, about half a car); level cars both hold their ground. Before phase 7 any car even a
    /// little ahead made the other lift: the car beside got every place [design choice].
    /// range: 0..6
    /// unit: m
    /// area: AI/Rivals
    SQUEEZE_AHEAD: f32 = 2.2;
    /// Rivals: a driver just passed fights back once with an attack on the other side (a switchback), without the dice,
    /// into the first corner it can set an attack up for within this long of the pass [design choice].
    /// range: 0..15
    /// unit: s
    /// area: AI/Rivals
    SWITCHBACK_TIME: f32 = 4.0;
    /// Rivals: a car behind another in its lane lifts when the gap is shorter than the closing speed times this
    /// (plus its following gap) [design choice].
    /// range: 0.2..3
    /// unit: s
    /// area: AI/Rivals
    FOLLOW_TIME: f32 = 1.0;
    /// Rivals (#577 phase 7): the part of `FOLLOW_TIME` an attacker keeps for the car it attacks while it pulls out
    /// beside it (any other car in its lane gets the whole). 1 = as any car behind [design choice].
    /// range: 0.2..1
    /// area: AI/Rivals
    ATTACK_FOLLOW_SHARE: f32 = 1.0;
    /// Rivals (#577 phase 7): how much of the speed of a car pulling away (the gap opening) the gap keeper counts, as
    /// `FOLLOW_TIME` counts a closing speed, the way an adaptive cruise control does. 0 = an opening gap counts as a
    /// steady one, and a car inside its following gap lifts even behind a car that leaves it [O: NolbyHills, Hard, the
    /// stand-in 11 m behind a car 2.6 m/s faster on the straight at 0.8 throttle, the gap grew to 19 m] [design choice].
    /// range: 0..1.5
    /// area: AI/Rivals
    FOLLOW_OPENING: f32 = 0.0;
    /// Rivals (#577 phase 7): how far ahead (s of driving) an attacker reads the road for its lane beside the target
    /// and for whether that side is still open. `ROAD_AHEAD` (0.75 s, every other car's) or more = the same road; on a
    /// line that uses the whole road a side 0.75 s ahead is shut long before it is at the cars [design choice].
    /// range: 0.25..0.75
    /// unit: s
    /// area: AI/Rivals
    ATTACK_ROOM_AHEAD: f32 = 0.75;
    /// Rivals: the time gap (bumper to bumper) a car keeps behind another in its lane [design choice].
    /// range: 0.05..1
    /// unit: s
    /// area: AI/Rivals
    FOLLOW_GAP: f32 = 0.30;
    /// Rivals: the time gap the most aggressive driver closes to after pressing a car for a while [design choice].
    /// range: 0.02..1
    /// unit: s
    /// area: AI/Rivals
    FOLLOW_GAP_PRESS: f32 = 0.12;
    /// Rivals: a car ahead closer than this plus `PRESSURE_HEADWAY` seconds of driving is pressed [design choice].
    /// range: 0..60
    /// unit: m
    /// area: AI/Rivals
    PRESSURE_RANGE: f32 = 10.0;
    /// Rivals: the speed-dependent part of the pressing range [design choice].
    /// range: 0..2
    /// unit: s
    /// area: AI/Rivals
    PRESSURE_HEADWAY: f32 = 0.5;
    /// Rivals: a car that would reach the one ahead within this time passes it at once, on any side with room, without
    /// waiting for a chance [design choice].
    /// range: 0.5..10
    /// unit: s
    /// area: AI/Rivals
    PASS_TTC: f32 = 2.5;
    /// Rivals: the bumper gap an attack into a corner can make up; from further back (at the braking point) a driver
    /// does not try [design choice].
    /// range: 0..40
    /// unit: m
    /// area: AI/Rivals
    ATTACK_GAP: f32 = 8.0;
    /// Rivals: how long before a corner's braking point an attack into it may start (the lane change needs the time)
    /// [design choice].
    /// range: 0.5..6
    /// unit: s
    /// area: AI/Rivals
    ATTACK_SETUP: f32 = 2.5;
    /// Rivals: a chosen attack needs the lane beside the car ahead to stay open this long ahead (into a corner: to its
    /// braking point, if that comes sooner); with no such side the driver does not try. Phase 2 started 75-117 attacks a
    /// race and gave half of them up within a second or two, mostly because the line crossed the road and shut the side
    /// [O, #579] [design choice].
    /// range: 0..2.5
    /// unit: s
    /// area: AI/Rivals
    ROOM_LAST: f32 = 2.0;
    /// Rivals: the chance that a driver with no aggression commits to an attack when one is on (one roll per corner,
    /// or per `ROLL_EVERY` on a straight) [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    ATTACK_CHANCE: f32 = 0.2;
    /// Rivals: what the most aggressive driver adds to `ATTACK_CHANCE` [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    ATTACK_CHANCE_DRIVE: f32 = 0.4;
    /// Rivals: what every second spent pressing a car adds to the chance (impatience) [design choice].
    /// range: 0..0.5
    /// unit: /s
    /// area: AI/Rivals
    ATTACK_CHANCE_TIME: f32 = 0.05;
    /// Rivals: on a straight a pressing driver held back by the car ahead rolls for an attack this often [design choice].
    /// range: 0.2..10
    /// unit: s
    /// area: AI/Rivals
    ROLL_EVERY: f32 = 2.0;
    /// Rivals: below this speed a driver does not choose to attack (the start pack, a car getting going again); passing
    /// a much slower car is not held back by it [design choice].
    /// range: 0..60
    /// unit: m/s
    /// area: AI/Rivals
    ATTACK_MIN_SPEED: f32 = 25.0;
    /// Rivals: an attack that is not alongside after this long is given up [design choice].
    /// range: 1..30
    /// unit: s
    /// area: AI/Rivals
    ATTACK_MAX: f32 = 8.0;
    /// Rivals: after giving an attack up a driver waits this long before the next [design choice].
    /// range: 0..20
    /// unit: s
    /// area: AI/Rivals
    ATTACK_COOLDOWN: f32 = 3.0;
    /// Rivals: the part of its length an attacker must have alongside when it turns into the corner; with less it lifts
    /// and drops back (hard but fair) [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    ALONGSIDE_MIN: f32 = 0.25;
    /// Rivals: a pass is made, and the passer takes the line back, once it is a car length plus this ahead [design choice].
    /// range: 0..10
    /// unit: m
    /// area: AI/Rivals
    CLEAR_GAP: f32 = 2.0;
    /// Rivals: how much later the most aggressive attacker brakes for the corner it attacks into, as time at the
    /// corner's planned speed (a time keeps the entry overspeed alike in a fast bend and a hairpin) [design choice].
    /// range: 0..0.5
    /// unit: s
    /// area: AI/Rivals
    BRAKE_LATE: f32 = 0.10;
    /// Rivals: how much faster the most aggressive attacker plans its corners while the attack lasts (0.10 = 10 %): equal
    /// cars are as fast as each other on a straight, so a pass is made on corner speed [design choice].
    /// range: 0..0.2
    /// area: AI/Rivals
    ATTACK_PUSH: f32 = 0.10;
    /// Rivals: how far above the corner speed of the track's Hard level an attacker may plan. The push is safe as far as
    /// Hard's speed (every Hard race finishes); on Hard itself this is all the push there is (0.03 = 3 %; at 10 % the cars
    /// spun twice as often as the original's) [design choice].
    /// range: 0..0.15
    /// area: AI/Rivals
    pub ATTACK_PUSH_HARD: f32 = 0.03;
    /// Rivals (#577 phase 7, #617): a factor on the share of the practised speeds the Hard level drives on each track
    /// (`assets/ai/levels.txt`, `levels::driven`; 1 = as set per track). Medium follows it between Easy and Hard; a
    /// share below 1 also gives a Hard attacker room to push [design choice].
    /// range: 0.85..1
    /// applies: reload
    /// area: AI/Rivals
    pub HARD_SHARE: f32 = 1.0;
    /// Rivals (#617): a driver's form holds for about this long before it drifts to another (half to one and a half
    /// times this, drawn each time): about a lap of the short tracks, so laps differ from each other [design choice].
    /// range: 5..120
    /// unit: s
    /// area: AI/Rivals
    FORM_HOLD: f32 = 40.0;
    /// Rivals (#617): how fast a driver's form moves to the next one (the time constant): slow enough that no car is
    /// seen to lift [design choice].
    /// range: 0.5..20
    /// unit: s
    /// area: AI/Rivals
    FORM_EASE: f32 = 4.0;
    /// Rivals (#617): the part of the level's form drop (`assets/ai/levels.txt`) the steadiest driver still has; a
    /// driver of no consistency has all of it. Above 0 so that no driver repeats its lap like a machine: alone on the
    /// track a Hard driver lapped within 0.05 s of itself for a whole race [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    FORM_STEADY: f32 = 0.6;
    /// Rivals: the .adp aggression that counts as none: a driver's `drive` is its aggression from here to 1, as 0..1
    /// (the 26 shipped profiles have 0.63..1.00) [design choice].
    /// range: 0..0.95
    /// area: AI/Rivals
    AGGRESSION_FLOOR: f32 = 0.5;
    /// Rivals: the start lasts at most this long after GO; it also ends at the car's first braking point or in its first
    /// bend. Until then a car keeps its grid column, chooses no attacks and does not brake for a slower starter ahead
    /// [design choice].
    /// range: 0..30
    /// unit: s
    /// area: AI/Rivals
    LAUNCH_MAX: f32 = 8.0;
    /// Rivals: the time gap (bumper to bumper) a car keeps at the start; after it the gap of the mode comes back over a
    /// few seconds. The grid leaves 1-4 m between the cars: the normal gap (about 10 m at 120 km/h) made the whole field
    /// brake in a wave [O: track 2, 8 s after GO the Rivals field spanned 223 m, the Classic one 106 m] [design choice].
    /// range: 0..0.5
    /// unit: s
    /// area: AI/Rivals
    LAUNCH_FOLLOW: f32 = 0.08;
    /// Rivals: at the start the two grid columns run this far either side of the line (odd grid slots on the right,
    /// `Grid::slot`): two abreast round the line, close enough that no car fits between them. A grid can lie far off the
    /// line (Atlantika's 11 m): the columns kept where they stood and all crossed to the line at the first braking point,
    /// and a car from the back drove through the braking pack [design choice].
    /// range: 0..4
    /// unit: m
    /// area: AI/Rivals
    LAUNCH_HALF: f32 = 1.8;
    /// Rivals: the start also ends this many seconds of driving before the car's first bend or braking point, so a car
    /// leaves its grid column on the straight and turns in on the line. Ended in the bend, the right-hand column's
    /// move to the line was a move outwards at the limit: it ran wide [O: NeoCity, Hard, the right-hander at 100-205:
    /// odd slots 4 m off the outside edge, then across into the wall at node 282; 272 of 288 lap-1 spins at 250-320
    /// were odd slots, #598] [design choice].
    /// range: 0..4
    /// unit: s
    /// area: AI/Rivals
    LAUNCH_LEAD: f32 = 1.5;
    /// Rivals (#613): turn 1 is the first bend ahead of the grid that turns the line this much or more; the columns run
    /// two abreast to its apex. No such bend within `LAUNCH_SIGHT`: the start of `LAUNCH_HALF` /
    /// `LAUNCH_LEAD` [design choice].
    /// range: 5..90
    /// unit: deg
    /// area: AI/Rivals
    pub LAUNCH_TURN: f32 = 30.0;
    /// Rivals (#613): how far ahead of the grid turn 1 is looked for [design choice].
    /// range: 100..1500
    /// unit: m
    /// area: AI/Rivals
    pub LAUNCH_SIGHT: f32 = 600.0;
    /// Rivals (#613): how far the outside column runs outside the inside column on the way to turn 1's apex (lane to
    /// lane): a car's width and room to spare, the grid's own spacing [design choice].
    /// range: 2..6
    /// unit: m
    /// area: AI/Rivals
    pub LAUNCH_ABREAST: f32 = 3.6;
    /// Rivals (#613): factor on a column's corner speed in its run to turn 1, on top of its tighter arc's own (the inside
    /// column: `sqrt(r_inside / r)`; the outside one: the lower of `sqrt((r - off) / r)`, `off` = how far it runs off the
    /// line, and `sqrt(r_outside / r)`, its own path's radius) [design choice].
    /// range: 0.85..1
    /// area: AI/Rivals
    LAUNCH_PACE: f32 = 0.98;
    /// Rivals (#613): the run of the two columns to turn 1's apex lasts at most this long after GO [design choice].
    /// range: 5..40
    /// unit: s
    /// area: AI/Rivals
    LAUNCH_CORNER_MAX: f32 = 15.0;
    /// Rivals (#613): a car moves from its grid place to its start lane (its column's lane) over this share of the way
    /// to turn 1's turn-in, eased in and out. At once (at `LANE_RATE`), the columns 5-12 m apart on the grid swerved 2-10
    /// m across at walking pace with the wheel at full lock [O: Hard, GO + 1.5 s: RedRock's left column from 5.7 m left
    /// of the line onto it, Goldbridge's right column 1 m right of it to 5.6 m left] [design choice].
    /// range: 0.1..1
    /// area: AI/Rivals
    LAUNCH_MERGE: f32 = 0.6;
    /// Rivals (#613): the move from the grid place to the start lane is never steeper than this, sideways metres per
    /// metre driven on average (a longer move than `LAUNCH_MERGE` gives runs on) [design choice].
    /// range: 0.02..0.5
    /// area: AI/Rivals
    LAUNCH_SWERVE: f32 = 0.08;
    /// Rivals: a car behind closer than this plus `DEFEND_HEADWAY` seconds of driving (centre to centre) is a threat the
    /// car ahead may defend against [design choice].
    /// range: 0..40
    /// unit: m
    /// area: AI/Rivals
    DEFEND_RANGE: f32 = 8.0;
    /// Rivals: the speed-dependent part of the defending range [design choice].
    /// range: 0..2
    /// unit: s
    /// area: AI/Rivals
    DEFEND_HEADWAY: f32 = 0.4;
    /// Rivals: how long before a corner's braking point a defending move may start, at the most [design choice].
    /// range: 0.5..6
    /// unit: s
    /// area: AI/Rivals
    DEFEND_SETUP: f32 = 2.5;
    /// Rivals: how long before a corner's braking point a defending move may start, at the least: no move in the braking
    /// zone [design choice].
    /// range: 0..3
    /// unit: s
    /// area: AI/Rivals
    DEFEND_LATEST: f32 = 0.6;
    /// Rivals: the chance (times the driver's `defence`) that a threatened driver covers the inside of a corner (one roll
    /// per corner) [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    DEFEND_CHANCE: f32 = 1.0;
    /// Rivals: against a car closing fast (the speed at which a car passes at once) a driver defends with at least this
    /// chance, however seldom its character blocks [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    DEFEND_FLOOR: f32 = 0.8;
    /// Rivals: the room a defender leaves between its side and the inside edge: less than a car [design choice].
    /// range: 0..3
    /// unit: m
    /// area: AI/Rivals
    pub COVER_ROOM: f32 = 0.6;
    /// Rivals: factor on a defender's corner speed while it covers the inside (the tighter line costs exit speed, so a
    /// block can be beaten on the way out) [design choice].
    /// range: 0.9..1
    /// area: AI/Rivals
    DEFEND_PACE: f32 = 0.98;
    /// Rivals: a car a lap up that comes this close behind (centre to centre) is let through by the most aggressive
    /// driver [design choice].
    /// range: 0..100
    /// unit: m
    /// area: AI/Rivals
    YIELD_RANGE: f32 = 25.0;
    /// Rivals: what a calm driver adds to `YIELD_RANGE`: it lets a lapping car through sooner [design choice].
    /// range: 0..100
    /// unit: m
    /// area: AI/Rivals
    YIELD_CALM: f32 = 25.0;
    /// Rivals: how far from the line a lapped car moves over, to the outside of the next corner [design choice].
    /// range: 0..6
    /// unit: m
    /// area: AI/Rivals
    YIELD_LANE: f32 = 3.0;
    /// Rivals: factor on a lapped car's corner speed while it lets a car through [design choice].
    /// range: 0.85..1
    /// area: AI/Rivals
    YIELD_PACE: f32 = 0.97;
    /// Rivals: a lapped car gives up letting a car through after this long (it gets stuck behind) [design choice].
    /// range: 1..30
    /// unit: s
    /// area: AI/Rivals
    YIELD_MAX: f32 = 10.0;
    /// Rivals: a car on a driver's tail for this long (within the defending range, not dropping back) is full pressure;
    /// it ebbs at the same rate once the car is gone [design choice].
    /// range: 0.5..20
    /// unit: s
    /// area: AI/Rivals
    CHASE_BUILD: f32 = 3.0;
    /// Rivals: the chance of a small mistake at a corner for a driver of no consistency, unchased (times 1 − consistency)
    /// [design choice].
    /// range: 0..0.5
    /// area: AI/Rivals
    MISTAKE_BASE: f32 = 0.03;
    /// Rivals: what full pressure adds to the chance of a mistake at a corner for a driver of no composure (times
    /// pressure x (1 − composure)). Phase 7: halved from 0.25, a chased driver cracked too easily [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    MISTAKE_PRESSURE: f32 = 0.12;
    /// Rivals: an early brake: the braking window opens this long sooner, at the corner's planned speed [design choice].
    /// range: 0..1.5
    /// unit: s
    /// area: AI/Rivals
    MISTAKE_EARLY: f32 = 0.4;
    /// Rivals: how hard a driver brakes in the time its braking window opens too early (0..1 of the brake). The window
    /// alone only made the car coast: about 0.04 s lost a mistake [O: motorrace, Medium] [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    MISTAKE_DAB: f32 = 0.3;
    /// Rivals: running wide: how far the lane drifts to the outside after a corner's exit (still on the road, and clear
    /// of a car beside) [design choice].
    /// range: 0..6
    /// unit: m
    /// area: AI/Rivals
    MISTAKE_WIDE: f32 = 2.5;
    /// Rivals: how long a car runs wide after the corner's exit [design choice].
    /// range: 0.2..5
    /// unit: s
    /// area: AI/Rivals
    MISTAKE_WIDE_TIME: f32 = 1.5;
    /// Rivals (#590): running wide is over early, on the line again, when another bend starts or the next braking
    /// point is less than this many seconds more away than the lane needs to come back (`MISTAKE_WIDE / LANE_RATE`).
    /// A car still wide at the next bend crosses back inside it and slides [O: OkkunSpeedway nodes 1440-1541, Hard: 67
    /// of 125 spins in 56 races piled up at the barrier after it, 30 with no running wide] [design choice].
    /// range: 0..3
    /// unit: s
    /// area: AI/Rivals
    MISTAKE_WIDE_ROOM: f32 = 0.5;
    /// Rivals: a slow corner: factor on the corner speed from the mistake to the corner's exit [design choice].
    /// range: 0.8..1
    /// area: AI/Rivals
    MISTAKE_SLOW: f32 = 0.95;
    /// Rivals: how much a driver of no consistency varies its pace from corner to corner (± this part, times
    /// 1 − consistency; 0 on average) [design choice].
    /// range: 0..0.05
    /// area: AI/Rivals
    PACE_NOISE: f32 = 0.01;
    /// Rivals: how often the least bold driver takes an alternative route it comes up to (a shortcut practice found
    /// quicker); boldness is the mean of eagerness and drive [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    pub ROUTE_SHY: f32 = 0.35;
    /// Rivals: how often the boldest driver takes an alternative route it comes up to [design choice].
    /// range: 0..1
    /// area: AI/Rivals
    pub ROUTE_BOLD: f32 = 0.95;
    /// Rivals: a driver takes an alternative route only when practice found it this much quicker than the main line.
    /// A route that gains less puts the car back on the road slower than the cars it meets there, and in a field that
    /// costs more than it gains [O: Atlantika's grass cut gains 0.2 s alone; in 14 races of eight the field was no
    /// quicker with it and spun 3.7 times a race for 0.8] [design choice].
    /// range: 0..3
    /// unit: s
    /// area: AI/Rivals
    pub ROUTE_MIN_GAIN: f32 = 0.4;
}

/// A mode lasts at least this long before the layer leaves it by itself (s): no flip-flopping.
const MODE_DWELL: f32 = 0.5;
/// The closing speed on the car ahead is smoothed over about this long (s).
const CLOSING_TAU: f32 = 1.0;
/// A car ahead that pulls away slower than this (m/s) is still pressed.
const CLOSING_SLACK: f32 = 1.0;
/// Closing faster than this (m/s) and within `PASS_TTC`: pass at once. A car behind closing this fast is a threat every
/// driver defends against (`DEFEND_FLOOR`).
const PASS_CLOSING: f32 = 1.5;
/// A car that was beside this one at most this long ago (s) and turns up ahead has passed it (the switchback).
const BESIDE_MEMORY: f32 = 1.5;
/// A car ahead slower than this (m/s) that holds us up is in the way: go round it at any speed.
const BLOCKED_SPEED: f32 = 12.0;
/// An attack into a corner needs at least this long (s) before the braking point.
const SETUP_MIN: f32 = 0.4;
/// The shortest following gap (m).
const FOLLOW_MIN: f32 = 1.5;
/// A car ahead is in our lane while the two bodies are closer sideways than this (m).
const KEEP_SIDE: f32 = 0.2;
/// Pressing a car for this long (s) brings a driver as close as its character goes.
const PRESS_BUILD: f32 = 6.0;
/// An attacker follows at this part of `FOLLOW_GAP_PRESS` while it pulls out.
const ATTACK_FOLLOW: f32 = 0.5;
/// How far ahead (s of driving) the road's width is taken for a lane: about what a lane change back takes.
pub const ROAD_AHEAD: f32 = 0.75;
/// The road ahead is also told in this many slices of `ROOM_STEP` seconds of driving each (`Road::room`, #579): how long
/// a lane beside a car stays open. `ROOM_STEPS` x `ROOM_STEP` is as far as `ROOM_LAST` can look.
pub const ROOM_STEPS: usize = 10;
pub const ROOM_STEP: f32 = 0.25;
/// A car further than this from the lane it steers to (m) is taken where it is, not where it aims: a human's car (its
/// lane is never written), a car that has been pushed wide.
const INTENT_SLACK: f32 = 2.5;
/// A car ahead is judged by where it really is once it is within a car length plus this long (s) of closing; further
/// off, lanes are compared. In a corner two cars 15 m apart are at different phases of it, and each strays a metre or
/// more from its lane [O, phase 2: 1.1-1.3 m rms], so their offsets say little about their lanes.
const NEAR_TIME: f32 = 0.6;
/// Below this speed (m/s) a car is never held to less than `CREEP_PEDAL`: it nudges past a car that stands in its way
/// (finished cars park near the line, a crashed car lies across the road) as the original's driver does. Without it a
/// car on its last lap stood behind the parked field for good [O: Olympos, Hard, one car never finished].
const CREEP_SPEED: f32 = 6.0;
const CREEP_PEDAL: f32 = 0.5;
/// After the start the following gap of the mode comes back over this long (s): the field opens up without a wave.
const LAUNCH_BLEND: f32 = 6.0;
/// The target of an attack that moved this far (m) towards the attacker's side since the attack began covered it.
const COVERED_SHIFT: f32 = 1.0;
/// A defence lasts at most this long (s) when the corner exit is never seen (a respawn, a car pushed off its line).
const DEFEND_MAX: f32 = 12.0;
/// After a yield that took too long (`YIELD_MAX`) a car races again for this long (s) before it yields to anyone.
const YIELD_COOLDOWN: f32 = 4.0;
/// The mistake dice for a corner are rolled when its braking point comes within this long (s).
const MISTAKE_SETUP: f32 = 2.0;
/// A mistake whose corner never comes (a respawn, a car pushed off its line) is forgotten after this long (s).
const MISTAKE_MAX: f32 = 12.0;

/// The traits a driver is built from (`assets/ai/characters.txt` names four of them; aggression and eagerness come from
/// the driver's .adp file).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Character {
    /// factor on the line's corner speed, 0.97..1.02 (`pace_factor` applies `PACE_SPREAD`)
    pub pace: f32,
    /// attack willingness, late braking, how much room the driver gives (.adp `Aggressiveness`/`Aggressivness`, 0..1)
    pub aggression: f32,
    /// the original's eagerness (.adp `Eagerness`, 0..1): how often the corner boost is on
    pub eagerness: f32,
    /// willingness to block (0..1)
    pub defence: f32,
    /// pace noise and the mistake rate: high = steady (0..1)
    pub consistency: f32,
    /// how the mistake rate grows under pressure: high = unbothered (0..1)
    pub composure: f32,
}

impl Default for Character {
    /// An average driver: the line's own corner speed, everything else in the middle.
    fn default() -> Self {
        Character { pace: 1.0, aggression: 0.5, eagerness: 0.5, defence: 0.5, consistency: 0.5, composure: 0.5 }
    }
}

/// The table's trait names, in the order of `Character`'s table-driven fields.
const TRAITS: [&str; 4] = ["pace", "defence", "consistency", "composure"];
/// The shipped table (`Name trait value` lines).
const TABLE: &str = include_str!("../../../assets/ai/characters.txt");
/// The range a trait may have in the table and from the hash fallback: pace, then the three 0..1 traits.
const PACE_RANGE: (f32, f32) = (0.97, 1.02);
/// A name that is not in the table draws its pace from this narrower band (a mod's driver is never the field's slowest or fastest).
const FALLBACK_PACE: (f32, f32) = (0.975, 1.015);
const FALLBACK_UNIT: (f32, f32) = (0.25, 0.85);

/// The lookup key of a driver's name: letters and digits only, lower case (`Crazy Joe` = `crazy_joe` = `CRAZYJOE`).
fn name_key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// One line of the table: `(name, trait, value)`; `None` for a blank or comment line or a `Nick name Pool` line
/// (`name_rows`), `Err` for a malformed one.
fn table_line(line: &str) -> Result<Option<(&str, &str, f32)>, String> {
    let line = line.split('#').next().unwrap_or("").trim();
    if line.is_empty() {
        return Ok(None);
    }
    let f: Vec<&str> = line.split_whitespace().collect();
    if let [_, "name", _] = f[..] {
        return Ok(None);
    }
    let [name, tr, v] = f[..] else { return Err(format!("`{line}`: want `Name trait value`")) };
    let v: f32 = v.parse().map_err(|_| format!("`{line}`: the value is not a number"))?;
    if !TRAITS.contains(&tr) {
        return Err(format!("`{line}`: unknown trait (pace, defence, consistency, composure)"));
    }
    let (lo, hi) = if tr == "pace" { PACE_RANGE } else { (0.0, 1.0) };
    if !(lo..=hi).contains(&v) {
        return Err(format!("`{line}`: {tr} must be in {lo}..{hi}"));
    }
    Ok(Some((name, tr, v)))
}

/// Every row of the table, checked: no malformed line, no name with a trait twice.
fn table_rows(text: &str) -> Result<Vec<(String, &'static str, f32)>, String> {
    let mut rows: Vec<(String, &'static str, f32)> = Vec::new();
    for line in text.lines() {
        let Some((name, tr, v)) = table_line(line)? else { continue };
        let tr = *TRAITS.iter().find(|t| **t == tr).unwrap_or(&"pace");
        let key = name_key(name);
        if rows.iter().any(|r| r.0 == key && r.1 == tr) {
            return Err(format!("{name} {tr} twice"));
        }
        rows.push((key, tr, v));
    }
    Ok(rows)
}

/// Every `Nick name Pool` line of the table, checked: the name is one word of letters, no nick and no name twice.
/// `(nick key, name)`.
fn name_rows(text: &'static str) -> Result<Vec<(String, &'static str)>, String> {
    let mut rows: Vec<(String, &'static str)> = Vec::new();
    for line in text.lines() {
        let f: Vec<&'static str> = line.split('#').next().unwrap_or("").split_whitespace().collect();
        let [nick, "name", name] = f[..] else { continue };
        if !name.chars().all(char::is_alphabetic) {
            return Err(format!("{nick} name {name}: one word of letters"));
        }
        let key = name_key(nick);
        if rows.iter().any(|r| r.0 == key || r.1.eq_ignore_ascii_case(name)) {
            return Err(format!("{nick} name {name}: the nick or the name twice"));
        }
        rows.push((key, name));
    }
    Ok(rows)
}

/// The shipped table's trait rows and names, parsed once (a malformed table gives none: every driver then gets the
/// hash fallback and keeps its nick; the table test catches that).
fn shipped_rows() -> &'static [(String, &'static str, f32)] {
    static ROWS: std::sync::OnceLock<Vec<(String, &'static str, f32)>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| table_rows(TABLE).unwrap_or_default())
}

fn shipped_names() -> &'static [(String, &'static str)] {
    static NAMES: std::sync::OnceLock<Vec<(String, &'static str)>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| name_rows(TABLE).unwrap_or_default())
}

/// The first name a League driver goes by under Rivals (`Nick name Pool` in the table), by its nick (#577 phase 4).
/// Only for showing: saves, League files, replays and the table itself keep finding drivers by their nick.
pub fn rivals_name(nick: &str) -> Option<&'static str> {
    let key = name_key(nick);
    shipped_names().iter().find(|r| r.0 == key).map(|r| r.1)
}

/// The name to show for an AI driver's `nick` in `style`: its Rivals first name, or the nick (Classic, or a driver the
/// table does not name). Never call it for the human or a network player: their names are their own.
pub fn shown_nick(nick: &str, style: AiStyle) -> &str {
    match style {
        AiStyle::Rivals => rivals_name(nick).unwrap_or(nick),
        AiStyle::Classic => nick,
    }
}

/// FNV-1a over a key: the stable hash behind the fallback traits.
fn fnv(key: &str) -> u32 {
    key.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

impl Character {
    /// The character of a driver. Aggression and eagerness are the profile's: the aggression under either spelling of the
    /// .adp key (`Driver::aggression_raw`: every shipped file spells it `Aggressivness`, which the original ignores, so Classic
    /// sees 0.5 for all), 0.5 when the profile has neither. Pace, defence, consistency and composure come from the embedded
    /// table by the driver's nick; a driver the table does not know gets them from a hash of the nick, so it is the same
    /// every race.
    pub fn for_driver(d: &Driver) -> Character {
        let key = name_key(&d.nick);
        let rows = shipped_rows();
        let from_table = |tr: &str| rows.iter().find(|r| r.0 == key && r.1 == tr).map(|r| r.2);
        let hashed = |i: u32, (lo, hi): (f32, f32)| {
            let h = (fnv(&key) ^ i.wrapping_mul(0x9e37_79b9)).wrapping_mul(2_654_435_761);
            lo + (hi - lo) * ((h >> 8) as f32 / (1u32 << 24) as f32)
        };
        let get = |i: u32, tr: &str| from_table(tr).unwrap_or_else(|| hashed(i, if i == 0 { FALLBACK_PACE } else { FALLBACK_UNIT }));
        Character {
            pace: get(0, "pace"),
            aggression: d.aggression_raw.unwrap_or(d.temper.aggression),
            eagerness: d.temper.eagerness,
            defence: get(1, "defence"),
            consistency: get(2, "consistency"),
            composure: get(3, "composure"),
        }
    }

    /// The factor on the corner speed: the table's pace, its distance from 1.0 scaled by `PACE_SPREAD`.
    pub fn pace_factor(&self) -> f32 {
        spread_pace(self.pace, PACE_SPREAD.get())
    }

    /// #617: the part of the level's form drop this driver has: `FORM_STEADY` for the steadiest, all of it for a
    /// driver of no consistency.
    pub fn form_share(&self) -> f32 {
        let steady = FORM_STEADY.get().clamp(0.0, 1.0);
        steady + (1.0 - steady) * (1.0 - self.consistency).clamp(0.0, 1.0)
    }

    /// How hard the driver goes for it, 0..1: the aggression above `AGGRESSION_FLOOR`. It sets how close a driver follows,
    /// how readily it attacks, how late it brakes and how little room it leaves.
    pub fn drive(&self) -> f32 {
        let floor = AGGRESSION_FLOOR.get().min(0.99);
        ((self.aggression - floor) / (1.0 - floor)).clamp(0.0, 1.0)
    }
}

/// `pace`'s distance from 1.0 times `spread`.
fn spread_pace(pace: f32, spread: f32) -> f32 {
    1.0 + (pace - 1.0) * spread
}

/// Which side of the line: where a corner's inside is, where a car sits. Offsets are positive to the car's right (the
/// line follower's `offset`, `wr - offset` is the room on the right), a corner's radius is positive for a right turn
/// (checked against the heading change of all eight shipped lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// +1 for the right (towards positive offsets), -1 for the left.
    pub fn sign(self) -> f32 {
        match self {
            Side::Left => -1.0,
            Side::Right => 1.0,
        }
    }

    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

/// A car near this one, along the line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Neighbour {
    pub slot: usize,
    /// along the line, centre to centre, in metres (`Traffic::s`): always >= 0, the wrap at the finish line is taken
    pub gap: f32,
    /// the same with its sign: positive = the other car is ahead
    pub along: f32,
    /// how fast the gap closes, m/s: positive = the two are coming together (an ahead car: we are the faster, a behind
    /// car: it is the faster; alongside: we are pulling ahead)
    pub closing: f32,
    /// the other car's offset minus ours, m: positive = it is to our right
    pub lateral: f32,
    /// its speed along the line, m/s
    pub speed: f32,
}

/// The next corner on the line from a car's node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerAhead {
    /// nodes (about metres) to its first node; 0 = the car is in a corner now
    pub dist: f32,
    /// the side its inside is on
    pub inside: Side,
    /// the radius at its first node (m, signed: positive = right turn)
    pub radius: f32,
}

/// What a car sees around it this tick: the nearest car ahead, behind and alongside (within `SIGHT`) and the next corner.
/// The human's car is in `others` like any AI car and is seen the same way.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Perception {
    pub ahead: Option<Neighbour>,
    pub behind: Option<Neighbour>,
    /// closer along the line than a car length (`Traffic::length`): side by side
    pub alongside: Option<Neighbour>,
    /// of the cars side by side with this one, the nearest on its left and on its right (by lateral distance): the two
    /// the lane limiter keeps a car's width from
    pub left: Option<Neighbour>,
    pub right: Option<Neighbour>,
    pub corner: Option<CornerAhead>,
}

impl Perception {
    /// `me` is this car's traffic record of the tick, `others` every other car's, `radius` the line's signed turn radius per
    /// node (0 = straight), `ring` the line's length (m). Gaps are metres along the line (`Traffic::s`), taken round the
    /// ring, so a car just past the finish line is ahead of one just before it (unlike the original's traffic passes,
    /// which see it only inside a braking-distance window, 0x40882b).
    pub fn build(me: &Traffic, others: &[Traffic], radius: &[f32], ring: f32) -> Perception {
        let mut p = Perception::default();
        if radius.is_empty() {
            return p;
        }
        let sight = SIGHT.get();
        for o in others {
            // the signed gap round the ring, positive = the other is ahead
            let g = along(me, o, ring);
            let dist = g.abs();
            if dist > sight {
                continue;
            }
            let alongside = dist < (me.length + o.length) * 0.5;
            // a car behind closes when it is the faster, every other one when we are
            let closing = if g < 0.0 && !alongside { o.speed - me.speed } else { me.speed - o.speed };
            let nb = Neighbour { slot: o.slot, gap: dist, along: g, closing, lateral: o.offset - me.offset, speed: o.speed };
            let slot = if alongside {
                &mut p.alongside
            } else if g > 0.0 {
                &mut p.ahead
            } else {
                &mut p.behind
            };
            if slot.is_none_or(|s| nb.gap < s.gap) {
                *slot = Some(nb);
            }
            if alongside {
                // two cars on the same offset: the lower slot counts as the left one for both, so they move apart
                let on_left = nb.lateral < 0.0 || (nb.lateral == 0.0 && o.slot < me.slot);
                let side = if on_left { &mut p.left } else { &mut p.right };
                if side.is_none_or(|s| nb.lateral.abs() < s.lateral.abs()) {
                    *side = Some(nb);
                }
            }
        }
        p.corner = next_corner(me.node, radius, CORNER_SIGHT.get());
        p
    }
}

/// The first corner node from `node` on (the car's own included) within `horizon` nodes.
fn next_corner(node: usize, radius: &[f32], horizon: f32) -> Option<CornerAhead> {
    let n = radius.len();
    (0..(horizon as usize).min(n)).find_map(|k| {
        let r = radius[(node + k) % n];
        (r != 0.0).then_some(CornerAhead { dist: k as f32, inside: if r > 0.0 { Side::Right } else { Side::Left }, radius: r })
    })
}

/// The corner a car has to slow for next, as its controller plans it (`GameAi::road`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Approach {
    /// the ai.dat section (corner record) it belongs to: the same number for the whole approach
    pub id: usize,
    /// nodes (about metres) until the car starts to brake for it; <= 0 = it is braking now
    pub brake_in: f32,
    /// the speed the controller plans for it, m/s
    pub speed: f32,
    /// the side its inside is on
    pub inside: Side,
}

/// What the controller tells the layer each tick about the road and itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Road {
    /// the line's length (m, a ring): what gaps are taken round
    pub ring: f32,
    /// the least road width left and right of the line over the next `ROAD_AHEAD` seconds of driving, m
    pub wl: f32,
    pub wr: f32,
    /// the least road width left and right of the line in each slice of `ROOM_STEP` seconds of driving ahead, the first
    /// from the car on (#579)
    pub room: [(f32, f32); ROOM_STEPS],
    /// the ai.dat section the car is in
    pub section: usize,
    /// the car is in a bend now: the side its inside is on
    pub bend: Option<Side>,
    /// the next corner the car has to slow for, if one is in sight
    pub corner: Option<Approach>,
    /// nodes (about metres) to where the line next bends, if within `CORNER_SIGHT`; 0 = in a bend now (#598)
    pub bend_in: Option<f32>,
    /// the most an attacker may raise its corner speed here (0.1 = 10 %): up to the track's Hard level and
    /// `ATTACK_PUSH_HARD` beyond
    pub push_room: f32,
    /// #617: how far this race's level lets a driver's pace drop off form (0.06 = 6 %); 0 = steady, no form is drawn
    pub form: f32,
    /// the car is recovering, backing up or facing the wrong way: no racecraft
    pub upset: bool,
    /// #613: turn 1 as seen from the grid; filled only on a car's first racing tick (`Racecraft::armed`)
    pub first: Option<FirstCorner>,
}

impl Road {
    /// RIVALS (#577 phase 7): this road with `wl` / `wr` the least widths over only the next `secs` of driving (the
    /// slices of `room`, at least the first); `ROAD_AHEAD` or more: this road as it is.
    pub fn within(&self, secs: f32) -> Road {
        if secs >= ROAD_AHEAD - 1e-4 {
            return *self;
        }
        let k = ((secs / ROOM_STEP).ceil() as usize).clamp(1, ROOM_STEPS);
        let (wl, wr) = self.room[..k].iter().fold((f32::MAX, f32::MAX), |a, w| (a.0.min(w.0), a.1.min(w.1)));
        Road { wl, wr, ..*self }
    }
}

/// RIVALS (#613): the first corner of the race, in metres along the line (`Traffic::s`, round `Road::ring`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstCorner {
    /// where the bend starts, where the line is nearest its inside edge, where it ends
    pub turn_in: f32,
    pub apex: f32,
    pub exit: f32,
    pub inside: Side,
    /// the line's tightest radius in it, and the tightest of the inside column's path to the apex (`COVER_ROOM` from the
    /// inside edge), m
    pub radius: f32,
    pub inside_radius: f32,
    /// the tightest of the outside column's path to the apex (`LAUNCH_ABREAST` outside the inside one, off the outside
    /// edge), m
    pub outside_radius: f32,
}

/// RIVALS (#613): a car's run to turn 1, as `Racecraft::start_run` tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartRun {
    /// the car is in the column on turn 1's inside
    pub inside: bool,
}

/// What a car is doing about the cars around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// follow the line
    #[default]
    Cruise,
    /// on the tail of the car ahead, closing up
    Pressure,
    /// committed to a side of the car ahead
    Attack,
    /// a car is beside this one: hold the lane, a car's width apart
    SideBySide,
    /// a car behind threatens: cover the inside of the next corner (one move per straight)
    Defend,
    /// a car a lap up is coming through: keep to the outside, ease off
    Yield,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Cruise => "Cruise",
            Mode::Pressure => "Pressure",
            Mode::Attack => "Attack",
            Mode::SideBySide => "Side by side",
            Mode::Defend => "Defend",
            Mode::Yield => "Yield",
        }
    }
}

/// The numbers the layer hands the controller each tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// the lane (m, positive = right of the line) to steer to; the controller moves its lane there at `LANE_RATE`
    pub lane_target: f32,
    /// factor on the corner target speed
    pub pace: f32,
    /// nodes later the braking window opens: late braking
    pub brake_bias: f32,
    /// the most pedal the car may use: 1 = free, 0 = no throttle, below 0 = brake that hard (behind a car in its lane,
    /// squeezed, or backing out of an attack)
    pub pedal_cap: f32,
}

/// What a car's attacks came to, for `motorrace --stats`. Kept over a respawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    /// attacks started
    pub attacks: u32,
    /// attacks that ended a car length clear ahead of the target
    pub passes: u32,
    /// attacks given up: the side closed, not alongside at turn-in, too long, the target got away
    pub aborts: u32,
    /// the same by reason, in the order of `GaveUp::ALL`
    pub why: [u32; REASONS],
    /// defending moves made (one per straight at the most)
    pub defends: u32,
    /// of those, the threat was still behind at the corner's exit / had got ahead
    pub held: u32,
    pub beaten: u32,
    /// lapping cars let through (the lapper got a car length clear ahead)
    pub yields: u32,
    /// attacks that were switchbacks (also counted in `attacks`)
    pub switchbacks: u32,
    /// mistakes made, by kind in the order of `Slip::ALL`
    pub slips: [u32; SLIPS],
}

/// Why an attack was given up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GaveUp {
    /// no lane beside the target any more: the road narrowed, the target moved over (less than a cover)
    SideClosed,
    /// too little of the car alongside when the corner came
    NotAlongside,
    /// not alongside after `ATTACK_MAX`
    TooLong,
    /// the target pulled away, or is gone
    GotAway,
    /// beside the target, then behind it again
    LostOut,
    /// the car spun, left the road or is backing up
    Upset,
    /// the target moved over to the attacker's side (a defence) after the attacker had switched sides once
    Covered,
    /// a third car is in the lane beside the target (#579: told apart from the road closing)
    Crowded,
}

/// How many reasons an attack can be given up for (`Tally::why`).
pub const REASONS: usize = 8;

impl GaveUp {
    /// Every reason, in the order of `Tally::why`.
    pub const ALL: [GaveUp; REASONS] = [GaveUp::SideClosed, GaveUp::NotAlongside, GaveUp::TooLong, GaveUp::GotAway, GaveUp::LostOut, GaveUp::Upset, GaveUp::Covered, GaveUp::Crowded];

    pub fn name(self) -> &'static str {
        match self {
            GaveUp::SideClosed => "the side closed",
            GaveUp::NotAlongside => "not alongside at turn-in",
            GaveUp::TooLong => "took too long",
            GaveUp::GotAway => "the target got away",
            GaveUp::LostOut => "lost out side by side",
            GaveUp::Upset => "upset",
            GaveUp::Covered => "covered",
            GaveUp::Crowded => "a third car in the lane",
        }
    }
}

/// A driver's small mistake at a corner (#577 phase 4): never a forced crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slip {
    /// brakes too early for the corner: the braking window opens `MISTAKE_EARLY` sooner, with a light dab of the brake
    /// (`MISTAKE_DAB`) in the time it opens early
    EarlyBrake,
    /// runs wide out of the corner: the lane drifts to its outside for `MISTAKE_WIDE_TIME`
    Wide,
    /// takes the corner slowly: pace x `MISTAKE_SLOW` to its exit
    Slow,
}

/// How many kinds of mistake there are (`Tally::slips`).
pub const SLIPS: usize = 3;

impl Slip {
    /// Every kind, in the order of `Tally::slips`.
    pub const ALL: [Slip; SLIPS] = [Slip::EarlyBrake, Slip::Wide, Slip::Slow];

    pub fn name(self) -> &'static str {
        match self {
            Slip::EarlyBrake => "early brake",
            Slip::Wide => "ran wide",
            Slip::Slow => "slow corner",
        }
    }
}

/// A mistake on its way: its kind, its corner (`Approach::id`), that corner's outside, whether the car has been in the
/// corner, the seconds since the roll, and since the exit (running wide).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mistake {
    kind: Slip,
    corner: usize,
    outside: Side,
    in_corner: bool,
    t: f32,
    wide_t: Option<f32>,
}

/// RIVALS (phase 7): a switchback on its way: the car that passed, the side to attack it on (the other one) and the
/// seconds since the pass.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Switchback {
    slot: usize,
    side: Side,
    t: f32,
}

/// Where a car is in its start.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Launch {
    /// before its first racing tick
    Armed,
    /// launching: the lane of its grid column (m, `LAUNCH_HALF` either side of the line) and the seconds since GO
    On { lane: f32, t: f32 },
    /// #613: running to turn 1's apex in a column, then back to the line to its exit: `inside` = the column on its
    /// inside, `lane` = the column's lane now (0 past the apex), `t` = seconds since GO, `braked` = seconds since the car
    /// first braked for it or turned in
    Run { t1: FirstCorner, inside: bool, lane: f32, t: f32, braked: Option<f32> },
    /// over this long ago (s, up to `LAUNCH_BLEND`): the following gap comes back meanwhile
    Over { t: f32 },
}

/// RIVALS (#613): a car's move from its grid place to its start lane: where it stood at GO (`go` m along the line,
/// `grid` m off it) and over how many metres the move runs (0 until it is sized, on the first tick that knows the
/// start lane).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Merge {
    go: f32,
    grid: f32,
    len: f32,
}

impl Merge {
    /// How far through its move the car is at `s` along a ring of `ring` m: 0 at GO, 1 once done (eased in and out,
    /// so the lane starts and ends without a sideways rate). An unsized move has not begun.
    fn k(&self, s: f32, ring: f32) -> f32 {
        if self.len <= 0.0 {
            return 0.0;
        }
        let ring = ring.max(1.0);
        let driven = ((s - self.go + ring * 0.5).rem_euclid(ring) - ring * 0.5).max(0.0);
        let u = (driven / self.len).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    }

    /// The lane on the way from the grid place to `lane`.
    fn lane(&self, lane: f32, s: f32, ring: f32) -> f32 {
        self.grid + (lane - self.grid) * self.k(s, ring)
    }
}

/// One car's racecraft state: what it does and has been doing. Lives in `AiState`, so rewind restores it.
#[derive(Debug, Clone, PartialEq)]
pub struct Racecraft {
    pub mode: Mode,
    /// seconds in `mode`: the dwell timer that keeps a mode from flip-flopping
    pub dwell: f32,
    pub plan: Plan,
    /// what the car saw on the last tick
    pub seen: Perception,
    /// the slot of the car this one presses or attacks
    pub target: Option<usize>,
    /// the side of the target an attack goes for; the side a defence covers; the side a yielding car keeps to
    pub side: Side,
    /// the car a defence is against, or the lapping car a yield lets through
    pub threat: Option<usize>,
    pub tally: Tally,
    /// why the last attack was given up
    pub gave_up: Option<GaveUp>,
    /// the attack is this car's own (Attack, or SideBySide with its target): it counts as a pass or an abort at the end
    attacking: bool,
    /// the attack lost its right to the corner (not alongside at turn-in): lift until the target is clear ahead
    backing: bool,
    /// the corner an attack goes into (`Approach::id`) and its planned speed; `None` = a pass on a straight
    corner: Option<usize>,
    corner_speed: f32,
    /// the attacker has turned into that corner (the alongside check is made then)
    in_corner: bool,
    /// the lane an attacker holds once it is side by side
    hold: f32,
    /// the attacker has changed sides (once per attack at the most)
    switches: u8,
    /// where the target was heading (`intent`) when the attack began or changed sides: a target that moves over since
    /// covers the side
    target_lane: f32,
    /// the start
    launch: Launch,
    /// #613: the move from the grid place to the start lane (set on the first racing tick)
    merge: Option<Merge>,
    /// the corner a defending move was made for (one move per straight: no other until its exit), whether the car has
    /// been in it, and the lane the move went to
    defended: Option<usize>,
    defend_in: bool,
    cover: f32,
    /// the corner the defence dice were last rolled for
    defend_rolled: Option<usize>,
    /// the smoothed closing speed of the car behind and which car that is
    closing_b: f32,
    behind_on: Option<usize>,
    /// seconds until the car yields again after a yield that took too long
    yield_cool: f32,
    /// the smoothed closing speed on the car ahead (m/s) and which car that is
    closing: f32,
    closing_on: Option<usize>,
    /// seconds spent pressing the target (attacks given up in between do not reset it)
    pressed: f32,
    /// seconds until the next attack may start, and until the next roll on a straight
    cooldown: f32,
    roll_in: f32,
    /// the corner the dice were last rolled for: one roll per corner
    rolled: Option<usize>,
    /// seconds of pressure from a car on the tail, 0..`CHASE_BUILD`
    chased: f32,
    /// the corner the mistake dice were last rolled for, the mistake on its way, the pace factor drawn for this corner
    slip_rolled: Option<usize>,
    slip: Option<Mistake>,
    jitter: f32,
    /// #617: the driver's form now (0 = on form .. 1 = off form), the one it drifts to and the seconds until another
    /// is drawn
    form: f32,
    form_to: f32,
    form_t: f32,
    /// the car last beside this one, the side it was on and the seconds since; a switchback armed by its pass
    beside_by: Option<(usize, Side, f32)>,
    switchback: Option<Switchback>,
}

/// The signed gap (m) from `me` to `o` along the line, round a ring of `ring` metres: positive = `o` is ahead.
fn along(me: &Traffic, o: &Traffic, ring: f32) -> f32 {
    let ring = ring.max(1.0);
    let g = (o.s - me.s).rem_euclid(ring);
    if g > ring * 0.5 {
        g - ring
    } else {
        g
    }
}

/// The lane a car is on for the cars around it: the lane it steers to, or where it is when that is far from it or when
/// nothing steers it (the human's car: its lane is never written, #404).
fn intent(o: &Traffic) -> f32 {
    if !o.steered || (o.lane - o.offset).abs() > INTENT_SLACK {
        o.offset
    } else {
        o.lane
    }
}

/// `o` is a lap or more further in the race than `me` (by more than half a lap of `ring` metres): behind `me` it is
/// lapping it, ahead of it it is being lapped. Taken from the metres driven, so a car just over the finish line is not a
/// lap up.
fn lap_up(me: &Traffic, o: &Traffic, ring: f32) -> bool {
    o.race_m - me.race_m > ring * 0.5
}

/// The nearest car behind `me`, within the yielding range of a driver of `drive`, that is a lap up and not falling back.
fn lapper<'a>(me: &Traffic, others: &'a [Traffic], road: &Road, drive: f32) -> Option<&'a Traffic> {
    let reach = YIELD_RANGE.get() + YIELD_CALM.get() * (1.0 - drive);
    others
        .iter()
        .filter(|o| {
            let s = along(me, o, road.ring);
            s < 0.0 && -s <= reach && o.speed + CLOSING_SLACK > me.speed && lap_up(me, o, road.ring)
        })
        .max_by(|a, b| along(me, a, road.ring).total_cmp(&along(me, b, road.ring)))
}

/// The distance two car centres keep sideways: the two half widths and the driver's margin.
fn separation(width: f32, other_width: f32, drive: f32) -> f32 {
    (width + other_width) * 0.5 + SIDE_MARGIN.get() * (1.0 - 0.5 * drive)
}

/// One roll of the car's own dice: true with probability `chance`.
fn roll(rng: &mut u32, chance: f32) -> bool {
    (watcom_rand(rng) as f32) < chance.clamp(0.0, 1.0) * 32768.0
}

impl Racecraft {
    /// A fresh state for a driver: cruising, the plan at the character's pace.
    pub fn new(c: &Character) -> Racecraft {
        Racecraft {
            mode: Mode::Cruise,
            dwell: 0.0,
            plan: Plan { lane_target: 0.0, pace: c.pace_factor(), brake_bias: 0.0, pedal_cap: 1.0 },
            seen: Perception::default(),
            target: None,
            side: Side::Right,
            threat: None,
            tally: Tally::default(),
            gave_up: None,
            attacking: false,
            backing: false,
            corner: None,
            corner_speed: 0.0,
            in_corner: false,
            hold: 0.0,
            switches: 0,
            target_lane: 0.0,
            launch: Launch::Armed,
            merge: None,
            defended: None,
            defend_in: false,
            cover: 0.0,
            defend_rolled: None,
            closing_b: 0.0,
            behind_on: None,
            yield_cool: 0.0,
            closing: 0.0,
            closing_on: None,
            pressed: 0.0,
            cooldown: 0.0,
            roll_in: 0.0,
            rolled: None,
            chased: 0.0,
            slip_rolled: None,
            slip: None,
            jitter: 1.0,
            form: 0.0,
            form_to: 0.0,
            form_t: 0.0,
            beside_by: None,
            switchback: None,
        }
    }

    /// The state a car is put back on the track with (`GameAi::reset`): fresh, but what its attacks came to is kept, and a
    /// car that has started does not launch again. A restart from the grid takes `Racecraft::new`.
    pub fn respawned(&self, c: &Character) -> Racecraft {
        let mut r = Racecraft::new(c);
        r.tally = self.tally;
        if self.launch != Launch::Armed {
            r.launch = Launch::Over { t: LAUNCH_BLEND };
        }
        r
    }

    /// The attack in progress is this car's own (for the debug overlay: an attacker beside its target).
    pub fn attacking(&self) -> bool {
        self.attacking
    }

    /// The mistake the driver is making (for the debug overlay): an early brake on the corner's approach, a slow corner
    /// to its exit, running wide once past its exit.
    pub fn slip(&self) -> Option<Slip> {
        self.slip.filter(|m| m.kind != Slip::Wide || m.wide_t.is_some()).map(|m| m.kind)
    }

    /// RIVALS (phase 6): the driver takes the alternative route it is coming up to (`GameAi::choose_route`, one call per
    /// approach). Never beside another car (the two would part or meet on the route's entry) or while letting a lapping
    /// car through; otherwise one roll of its dice, bolder drivers more often (`ROUTE_SHY` .. `ROUTE_BOLD`).
    pub fn takes_route(&self, c: &Character, rng: &mut u32) -> bool {
        if matches!(self.mode, Mode::SideBySide | Mode::Yield) {
            return false;
        }
        let bold = 0.5 * (c.eagerness.clamp(0.0, 1.0) + c.drive());
        roll(rng, ROUTE_SHY.get() + (ROUTE_BOLD.get() - ROUTE_SHY.get()) * bold)
    }

    /// How much a car on the tail weighs on the driver now, 0..1.
    pub fn pressure(&self) -> f32 {
        (self.chased / CHASE_BUILD.get().max(1e-3)).clamp(0.0, 1.0)
    }

    /// Tests: a state past its start.
    #[cfg(test)]
    pub(crate) fn past_start(&mut self) {
        self.launch = Launch::Over { t: LAUNCH_BLEND };
    }

    /// The car has not had its first racing tick yet (`GameAi::drive` then puts its lane where it stands).
    pub fn armed(&self) -> bool {
        self.launch == Launch::Armed
    }

    /// The car is in its start: it keeps its grid column.
    pub fn launching(&self) -> bool {
        matches!(self.launch, Launch::Armed | Launch::On { .. } | Launch::Run { .. })
    }

    /// #613: the car's run to turn 1 in its column, while it lasts.
    pub fn start_run(&self) -> Option<StartRun> {
        match self.launch {
            Launch::Run { inside, .. } => Some(StartRun { inside }),
            _ => None,
        }
    }

    /// The start's keeper lifts behind a slower starter but does not brake for it: to the first braking point.
    fn lift_only(&self) -> bool {
        matches!(self.launch, Launch::Armed | Launch::On { .. } | Launch::Run { braked: None, .. })
    }

    /// How far the following gap is back from the start's to the mode's: 0 while launching (#613: in the run to turn 1
    /// until the car brakes for it), 1 `LAUNCH_BLEND` after.
    fn launch_k(&self) -> f32 {
        match self.launch {
            Launch::Armed | Launch::On { .. } | Launch::Run { braked: None, .. } => 0.0,
            Launch::Run { braked: Some(t), .. } | Launch::Over { t } => (t / LAUNCH_BLEND).min(1.0),
        }
    }

    fn go(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.dwell = 0.0;
        }
    }

    /// Give the attack up: back to pressing the target, with a wait before the next try.
    fn abort(&mut self, why: GaveUp) {
        self.gave_up = Some(why);
        self.tally.aborts += 1;
        self.tally.why[why as usize] += 1;
        self.cooldown = ATTACK_COOLDOWN.get();
        (self.attacking, self.backing, self.corner, self.in_corner) = (false, false, None, false);
        self.go(Mode::Pressure);
    }

    /// The pass is made: the target is a car length clear behind.
    fn passed(&mut self) {
        self.tally.passes += 1;
        (self.attacking, self.backing, self.corner, self.in_corner, self.target, self.pressed) = (false, false, None, false, None, 0.0);
        self.go(Mode::Cruise);
    }

    /// The lane beside `t` on `side`, as far over as the road lets it be, and how far that is from `t` sideways.
    fn beside(me: &Traffic, t: &Traffic, road: &Road, side: Side, drive: f32) -> (f32, f32) {
        let half = me.width * 0.5 + EDGE_MARGIN.get();
        let (lo, hi) = (-road.wl + half, road.wr - half);
        // #590: never towards the target: where the car's own lane already passes it on `side` with the room to spare,
        // the lane beside it is that lane [O: Olympos node 2586, an attack "on the left" of a car 7.7 m to the right,
        // off the road, took the attacker from the line to its road's right edge, the outside of the bend, and into
        // the wall]
        let dest = intent(t) + side.sign() * separation(me.width, t.width, drive);
        let dest = if (dest - me.lane) * side.sign() < 0.0 { me.lane } else { dest };
        let lane = if lo <= hi { dest.clamp(lo, hi) } else { (lo + hi) * 0.5 };
        (lane, (lane - intent(t)) * side.sign())
    }

    /// Is there a lane beside `t` on `side`: at least `need` metres from it on the road, and with no third car in it from
    /// just behind us to `t`'s nose? To start an attack the whole separation is needed, to keep one going a car's width.
    fn room(me: &Traffic, t: &Traffic, others: &[Traffic], road: &Road, side: Side, drive: f32, need: f32) -> bool {
        Self::shut(me, t, others, road, side, drive, need).is_none()
    }

    /// Why there is no lane beside `t` on `side` (`room`): the road (`SideClosed`) or a third car (`Crowded`); None = open.
    fn shut(me: &Traffic, t: &Traffic, others: &[Traffic], road: &Road, side: Side, drive: f32, need: f32) -> Option<GaveUp> {
        let (lane, clear) = Self::beside(me, t, road, side, drive);
        if clear < need - 1e-3 {
            return Some(GaveUp::SideClosed);
        }
        let reach = along(me, t, road.ring) + t.length;
        others
            .iter()
            .any(|o| {
                let s = along(me, o, road.ring);
                o.slot != t.slot && s > -(me.length + CLEAR_GAP.get()) && s < reach && (intent(o) - lane).abs() < (me.width + o.width) * 0.5 + KEEP_SIDE
            })
            .then_some(GaveUp::Crowded)
    }

    /// How long (s) the lane beside `t` on `side` stays open ahead (#579): the slices of `Road::room` up to the first that
    /// leaves less than `need` metres beside `t`'s lane, taken as it is now all the way (a car follows its lane relative
    /// to the line). Open all the way: `ROOM_STEPS` x `ROOM_STEP`.
    fn lasts(me: &Traffic, t: &Traffic, road: &Road, side: Side, need: f32) -> f32 {
        let half = me.width * 0.5 + EDGE_MARGIN.get();
        let lane = intent(t);
        let shut = road.room.iter().position(|&(wl, wr)| {
            let room = match side {
                Side::Left => lane + wl - half,
                Side::Right => wr - half - lane,
            };
            room < need - 1e-3
        });
        shut.unwrap_or(ROOM_STEPS) as f32 * ROOM_STEP
    }

    /// Pressing `t`: start an attack if one is on. A much faster car passes at once; a switchback (`t` has just passed
    /// us) goes into the next corner on its side without the dice; otherwise the driver rolls its dice once per corner
    /// (an attack down the inside) or every `ROLL_EVERY` on a straight where `t` holds it up.
    #[allow(clippy::too_many_arguments)]
    fn try_attack(&mut self, me: &Traffic, t: &Traffic, others: &[Traffic], road: &Road, drive: f32, held: bool, rng: &mut u32) {
        let switchback = self.switchback.filter(|sw| sw.slot == t.slot);
        if self.cooldown > 0.0 && switchback.is_none() {
            return;
        }
        let v = me.speed.max(1.0);
        let gap = along(me, t, road.ring);
        let bumper = (gap - (me.length + t.length) * 0.5).max(0.0);
        let closing = me.speed - t.speed;
        // the corner an attack can still be set up for, and whether any corner is near
        let near = road.corner.filter(|ap| ap.brake_in / v <= ATTACK_SETUP.get());
        let setup = near.filter(|ap| ap.brake_in / v > SETUP_MIN);
        // a car further to the side than the room the driver keeps is not in the way: the faster car drives by in its own
        // lane (at the start a car would else "pass" the car in the other grid column by moving over to it)
        let in_way = (intent(t) - me.lane).abs() < separation(me.width, t.width, drive);
        // a car in the way that we close on fast is passed at once. The closing speed must hold over `CLOSING_TAU` as well:
        // where the car ahead lifts for a corner first, the raw speed difference spikes for a moment, and three of four
        // attacks were such passes that died as both cars braked [O, #579]
        let must = in_way && ((closing > PASS_CLOSING && self.closing > PASS_CLOSING && bumper < closing.min(self.closing) * PASS_TTC.get()) || (held && t.speed < BLOCKED_SPEED));
        // #579: the side, before any dice. A side needs a lane beside the target now (and no third car in it); a car in
        // the way is passed on the side that stays open longest, if that is half of `ROOM_LAST`; an attack the driver chooses goes down the inside of a
        // corner that is near if that lane lasts to the braking point (at most `ROOM_LAST`), else on a straight down the
        // side that lasts longer, and only if it lasts `ROOM_LAST`. With no such side there is no roll
        let inside = road.bend.or(near.map(|ap| ap.inside));
        let roomier = if road.wr - intent(t) >= road.wl + intent(t) { Side::Right } else { Side::Left };
        let sep = separation(me.width, t.width, drive);
        let lasting = |s: Side| Self::room(me, t, others, road, s, drive, sep).then(|| Self::lasts(me, t, road, s, sep));
        let longest = |first: Side| {
            [first, first.other()].into_iter().filter_map(|s| lasting(s).map(|l| (s, l))).fold(None, |best: Option<(Side, f32)>, c| if best.is_none_or(|b| c.1 > b.1) { Some(c) } else { best })
        };
        // RIVALS (phase 7): the switchback, under the rules of an attack into a corner (set up in time, close enough by
        // its braking point, the side open to it, not at the start, not slow) but with no dice and no wait after an abort
        if let (Some(sw), Some(ap), false) = (switchback, setup, must) {
            let close = bumper - self.closing.max(0.0) * (ap.brake_in / v) <= ATTACK_GAP.get();
            let need = (ap.brake_in / v).min(ROOM_LAST.get());
            if close && me.speed >= ATTACK_MIN_SPEED.get() && !self.launching() && lasting(sw.side).is_some_and(|l| l >= need - 1e-3) {
                (self.switchback, self.rolled) = (None, Some(ap.id));
                self.tally.switchbacks += 1;
                self.begin_attack(sw.side, setup, t);
                return;
            }
        }
        if self.cooldown > 0.0 {
            return;
        }
        let side = if must {
            longest(inside.unwrap_or(roomier)).filter(|c| c.1 >= ROOM_LAST.get() * 0.5 - 1e-3).map(|c| c.0)
        } else if let Some(ins) = inside {
            let need = setup.map_or(ROOM_LAST.get(), |ap| (ap.brake_in / v).min(ROOM_LAST.get()));
            lasting(ins).filter(|&l| l >= need - 1e-3).map(|_| ins)
        } else {
            longest(roomier).filter(|c| c.1 >= ROOM_LAST.get() - 1e-3).map(|c| c.0)
        };
        let Some(side) = side else { return };
        let mut commit = must;
        // no attack by choice at the start: the field keeps its columns to the first braking point; and none on a car
        // that is not in the way (#590): the faster car drives by in its own lane
        if !commit && in_way && me.speed >= ATTACK_MIN_SPEED.get() && !self.launching() {
            let chance = ATTACK_CHANCE.get() + ATTACK_CHANCE_DRIVE.get() * drive + ATTACK_CHANCE_TIME.get() * self.pressed;
            if let Some(ap) = setup {
                // what the closing speed makes up by the braking point counts
                if self.rolled != Some(ap.id) && bumper - self.closing.max(0.0) * (ap.brake_in / v) <= ATTACK_GAP.get() {
                    self.rolled = Some(ap.id);
                    commit = roll(rng, chance);
                }
            } else if near.is_none() && road.bend.is_none() && held && self.roll_in <= 0.0 {
                self.roll_in = ROLL_EVERY.get();
                commit = roll(rng, chance);
            }
        }
        if !commit {
            return;
        }
        self.begin_attack(side, setup, t);
    }

    /// Commit to an attack on `t`'s `side`, into the corner `setup` if one is set up for.
    fn begin_attack(&mut self, side: Side, setup: Option<Approach>, t: &Traffic) {
        self.side = side;
        // late braking and the push only for an attack set up down the inside of a braking corner
        let into = setup.filter(|ap| ap.inside == side);
        (self.corner, self.corner_speed, self.in_corner) = (into.map(|ap| ap.id), into.map_or(0.0, |ap| ap.speed), false);
        (self.attacking, self.backing, self.switches, self.target_lane) = (true, false, 0, intent(t));
        self.tally.attacks += 1;
        self.go(Mode::Attack);
    }

    /// Threatened by the car behind before a corner: cover the inside if the rules allow a move (one per straight, none in
    /// the braking zone, none against a car half alongside, none at the start, none against a car a lap up or down) and
    /// the driver's dice say so (one roll per corner, chance `DEFEND_CHANCE` x defence). A car closing fast (phase 7) is
    /// a threat when it will be in range by the braking point, and is defended with at least `DEFEND_FLOOR`. True when
    /// the move is made.
    fn try_defend(&mut self, c: &Character, me: &Traffic, others: &[Traffic], road: &Road, seen: &Perception, rng: &mut u32) -> bool {
        let Some(ap) = road.corner else { return false };
        if self.defended.is_some() || self.defend_rolled == Some(ap.id) || self.launching() {
            return false;
        }
        let Some(b) = seen.behind else { return false };
        // before the braking zone, with the time to get across before it
        let to_brake = ap.brake_in / me.speed.max(1.0);
        let reach = DEFEND_RANGE.get() + DEFEND_HEADWAY.get() * me.speed.max(0.0);
        let closer = self.closing_b > PASS_CLOSING;
        let in_range = b.gap <= reach || (closer && b.gap - self.closing_b * to_brake <= reach);
        if !in_range || self.closing_b < -CLOSING_SLACK {
            return false;
        }
        let Some(bt) = others.iter().find(|o| o.slot == b.slot) else { return false };
        if lap_up(me, bt, road.ring) || lap_up(bt, me, road.ring) {
            return false;
        }
        if !(DEFEND_LATEST.get()..=DEFEND_SETUP.get()).contains(&to_brake) {
            return false;
        }
        // a car half alongside has that place
        if seen.alongside.is_some_and(|a| a.gap <= me.length * 0.5) {
            return false;
        }
        let half = me.width * 0.5 + EDGE_MARGIN.get();
        let edge = match ap.inside {
            Side::Left => road.wl,
            Side::Right => road.wr,
        };
        let cover = ap.inside.sign() * (edge - half - COVER_ROOM.get()).max(0.0);
        // already that far over, or too far to get there before the braking point: no move
        if (cover - me.lane) * ap.inside.sign() <= 0.0 || (cover - me.lane).abs() / LANE_RATE.get() > to_brake {
            return false;
        }
        self.defend_rolled = Some(ap.id);
        let will = if closer { c.defence.max(DEFEND_FLOOR.get()) } else { c.defence };
        if !roll(rng, DEFEND_CHANCE.get() * will) {
            return false;
        }
        (self.defended, self.defend_in, self.cover, self.threat, self.side) = (Some(ap.id), false, cover, Some(b.slot), ap.inside);
        self.tally.defends += 1;
        self.go(Mode::Defend);
        true
    }

    /// Let the lapping car `l` through: to the outside of the bend the car is in or the next corner (where the lapper
    /// passes, on the inside), on a straight to the side away from it.
    fn start_yield(&mut self, me: &Traffic, l: &Traffic, road: &Road) {
        self.side = match road.bend.or(road.corner.map(|ap| ap.inside)) {
            Some(inside) => inside.other(),
            None if intent(l) > me.offset => Side::Left,
            None => Side::Right,
        };
        self.threat = Some(l.slot);
        self.go(Mode::Yield);
    }

    /// A defence is over: back to pressing the car ahead if it is still in range, else cruising.
    fn leave_defence(&mut self, me: &Traffic, others: &[Traffic], road: &Road, range: f32) {
        self.threat = None;
        let press = self.target.and_then(|s| others.iter().find(|o| o.slot == s)).is_some_and(|t| {
            let s = along(me, t, road.ring);
            s > 0.0 && s <= range * 1.3
        });
        if !press {
            self.target = None;
        }
        self.go(if press { Mode::Pressure } else { Mode::Cruise });
    }

    /// RIVALS (phase 7): a car that was beside this one (within `BESIDE_MEMORY`) and is now a car length and `CLEAR_GAP`
    /// ahead (a pass, as an attacker's is made) has passed it: arm a switchback on the other side for `SWITCHBACK_TIME`.
    /// Not against a car a lap up or down, not at the start.
    fn watch_passes(&mut self, me: &Traffic, others: &[Traffic], road: &Road, seen: &Perception, h: f32) {
        if let Some(sw) = self.switchback.as_mut() {
            sw.t += h;
            if sw.t > SWITCHBACK_TIME.get() {
                self.switchback = None;
            }
        }
        let clear = me.length + CLEAR_GAP.get();
        let ahead = seen.ahead.filter(|a| self.beside_by.is_some_and(|b| b.0 == a.slot));
        if let Some(a) = seen.alongside {
            let side = if a.lateral < 0.0 || (a.lateral == 0.0 && a.slot < me.slot) { Side::Left } else { Side::Right };
            self.beside_by = Some((a.slot, side, 0.0));
            return;
        }
        match (ahead, self.beside_by.as_mut()) {
            // the car that was beside is ahead now, not clear yet: still beside as far as a pass goes
            (Some(a), Some(b)) if a.gap < clear => b.2 = 0.0,
            (Some(_), Some(&mut (slot, side, _))) => {
                self.beside_by = None;
                let lapping = others.iter().find(|o| o.slot == slot).is_none_or(|o| lap_up(me, o, road.ring) || lap_up(o, me, road.ring));
                if !lapping && !self.launching() {
                    self.switchback = Some(Switchback { slot, side: side.other(), t: 0.0 });
                }
            }
            (None, Some(b)) => {
                b.2 += h;
                if b.2 > BESIDE_MEMORY {
                    self.beside_by = None;
                }
            }
            (_, None) => {}
        }
    }

    /// The pressure from the car behind, and the driver's mistakes (#577 phase 4): one roll per corner when its braking
    /// point comes within `MISTAKE_SETUP`, never at the start; the chance grows from the driver's inconsistency and from
    /// pressure times its lack of composure. The same roll draws the pace variation for the corner. A mistake lasts to
    /// the corner's turn-in (early brake), to its exit (slow corner) or `MISTAKE_WIDE_TIME` past its exit (running wide).
    #[allow(clippy::too_many_arguments)]
    fn mistakes(&mut self, c: &Character, me: &Traffic, others: &[Traffic], road: &Road, seen: &Perception, rng: &mut u32, h: f32) {
        // a car on the tail, as the defending range takes it, on the same lap
        let tail = seen.behind.is_some_and(|b| {
            b.gap <= DEFEND_RANGE.get() + DEFEND_HEADWAY.get() * me.speed.max(0.0) && self.closing_b >= -CLOSING_SLACK && others.iter().find(|o| o.slot == b.slot).is_some_and(|o| !lap_up(me, o, road.ring) && !lap_up(o, me, road.ring))
        });
        self.chased = if tail { (self.chased + h).min(CHASE_BUILD.get()) } else { (self.chased - h).max(0.0) };
        // the mistake on its way: its corner's turn-in and exit
        if let Some(m) = self.slip.as_mut() {
            m.t += h;
            if road.section == m.corner && road.bend.is_some() {
                m.in_corner = true;
            } else if m.in_corner && road.section != m.corner && m.wide_t.is_none() {
                m.wide_t = Some(0.0);
            }
            if let Some(w) = m.wide_t.as_mut() {
                *w += h;
            }
            // #590: running wide only where the lane can come back before the next bend
            let back = MISTAKE_WIDE.get() / LANE_RATE.get().max(0.1) + MISTAKE_WIDE_ROOM.get();
            let no_room = (road.bend.is_some() && road.section != m.corner) || road.corner.is_some_and(|ap| ap.id != m.corner && ap.brake_in / me.speed.max(1.0) <= back);
            let over = match m.kind {
                Slip::EarlyBrake => m.in_corner,
                Slip::Slow => m.wide_t.is_some(),
                Slip::Wide => m.wide_t.is_some_and(|w| w >= MISTAKE_WIDE_TIME.get() || no_room),
            };
            if over || m.t > MISTAKE_MAX {
                self.slip = None;
            }
        }
        // the dice for the next corner
        let Some(ap) = road.corner else { return };
        if self.slip_rolled == Some(ap.id) || self.launching() || ap.brake_in / me.speed.max(1.0) > MISTAKE_SETUP {
            return;
        }
        self.slip_rolled = Some(ap.id);
        let unsteady = (1.0 - c.consistency).clamp(0.0, 1.0);
        let u = watcom_rand(rng) as f32 / 32767.0;
        self.jitter = 1.0 + PACE_NOISE.get() * unsteady * (2.0 * u - 1.0);
        let chance = MISTAKE_BASE.get() * unsteady + MISTAKE_PRESSURE.get() * self.pressure() * (1.0 - c.composure).clamp(0.0, 1.0);
        if self.slip.is_none() && roll(rng, chance) {
            let kind = Slip::ALL[watcom_rand(rng) as usize % SLIPS];
            self.slip = Some(Mistake { kind, corner: ap.id, outside: ap.inside.other(), in_corner: false, t: 0.0, wide_t: None });
            self.tally.slips[kind as usize] += 1;
        }
    }

    /// The driver's form, 0 (on form) .. 1 (off form), as it is now (#617).
    pub fn form(&self) -> f32 {
        self.form
    }

    /// #617: the form drifts: every `FORM_HOLD` or so another one is drawn (0..1, even) and the driver moves to it
    /// over `FORM_EASE`, from on form at the start. Only called on a level with a form drop (`Road::form`), so a
    /// steady level draws nothing from the car's dice.
    fn drift(&mut self, rng: &mut u32, h: f32) {
        let unit = |rng: &mut u32| watcom_rand(rng) as f32 / 32767.0;
        self.form_t -= h;
        if self.form_t <= 0.0 {
            self.form_to = unit(rng);
            self.form_t = FORM_HOLD.get() * (0.5 + unit(rng));
        }
        self.form += (self.form_to - self.form) * (h / FORM_EASE.get().max(1e-3)).min(1.0);
    }

    /// One tick (`h` seconds): take in what the car sees (`seen`, built from `me` and `others`), move between the modes
    /// and plan. `rng` is the car's own random state.
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, c: &Character, me: &Traffic, others: &[Traffic], road: &Road, seen: Perception, rng: &mut u32, h: f32) {
        // the keeper held the car back on the last tick
        let held = self.plan.pedal_cap < 0.9;
        self.seen = seen;
        self.dwell += h;
        self.cooldown = (self.cooldown - h).max(0.0);
        self.roll_in = (self.roll_in - h).max(0.0);
        self.yield_cool = (self.yield_cool - h).max(0.0);
        // #617: the driver's form: on a level that has one, the pace of everything it does drops by its part of it.
        // Every driver starts on form and stays there to the end of the start: the grid's columns run to turn 1 at one
        // pace (#613) [O: 48 races, Hard, with a form from GO: 3.7 contacts in the first 15 s for 2.3]
        if road.form > 0.0 && !self.launching() {
            self.drift(rng, h);
        }
        let (drive, base_pace) = (c.drive(), c.pace_factor() * (1.0 - road.form * c.form_share() * self.form));
        match seen.ahead {
            Some(a) if self.closing_on == Some(a.slot) => self.closing += (a.closing - self.closing) * (h / CLOSING_TAU).min(1.0),
            Some(a) => (self.closing_on, self.closing) = (Some(a.slot), a.closing),
            None => (self.closing_on, self.closing) = (None, 0.0),
        }
        match seen.behind {
            Some(b) if self.behind_on == Some(b.slot) => self.closing_b += (b.closing - self.closing_b) * (h / CLOSING_TAU).min(1.0),
            Some(b) => (self.behind_on, self.closing_b) = (Some(b.slot), b.closing),
            None => (self.behind_on, self.closing_b) = (None, 0.0),
        }
        // the start: from the first tick (GO) to `LAUNCH_LEAD` before the first braking point or bend, or `LAUNCH_MAX`
        // #613: with a turn 1 in sight, from GO to its apex in a column: the one on its inside goes for the apex
        // and from where it stands on the grid to its start lane gradually (`Merge`, sized once the lane is known)
        let swerve = |gap: f32| gap.abs() / LAUNCH_SWERVE.get().max(1e-3);
        self.launch = match self.launch {
            Launch::Armed => match road.first {
                Some(t1) => {
                    let inside = (me.slot & 1 == 1) == (t1.inside == Side::Right);
                    self.merge = Some(Merge { go: me.s, grid: me.lane, len: 0.0 });
                    Launch::Run { t1, inside, lane: me.lane, t: 0.0, braked: None }
                }
                None => {
                    let lane = if me.slot & 1 == 1 { LAUNCH_HALF.get() } else { -LAUNCH_HALF.get() };
                    self.merge = Some(Merge { go: me.s, grid: me.lane, len: swerve(lane - me.lane).max(1.0) });
                    Launch::On { lane, t: 0.0 }
                }
            },
            Launch::Run { t1, inside, lane, t, braked } => {
                let t = t + h;
                // a place along the line is behind the car once it is more than half the ring ahead
                let passed = |x: f32| (x - me.s).rem_euclid(road.ring.max(1.0)) > road.ring * 0.5;
                let turned = passed(t1.turn_in);
                // the keeper brakes again from `LAUNCH_LEAD` before the braking point or the bend, as the start without a
                // turn 1 ends there: a car that only lifted up to its own braking point ran into the one ahead in its
                // column, which brakes a car's length earlier [O: NeoCity, Hard: lap-1 spins at 180-200 8 -> 41 in 16
                // races, contacts in the first 15 s 0.2 -> 5.9 a race]
                let lead = me.speed.max(0.0) * LAUNCH_LEAD.get();
                let near = turned || road.bend_in.is_some_and(|d| d <= lead) || road.corner.is_some_and(|ap| ap.brake_in <= lead);
                let braked = braked.map(|b| b + h).or_else(|| near.then_some(0.0));
                let s = t1.inside.sign();
                // the outside column keeps inside the room the road leaves on the outside over the whole look ahead
                // (`Road::room`, out to turn 1's exit at the apex): where the line takes the exit to the edge, two cars do
                // not fit side by side out of it and the outside one tucks in [O: NeoCity, Hard, the right-hander at
                // 89-216: the outside column 2-3.6 m outside the line at the apex ran off the left edge at 195-205, where
                // the line leaves 2.8 m; lap-1 spins 8 -> 40 in 16 races]
                let squeeze = |lane: f32| {
                    let out = road.room.iter().map(|&(wl, wr)| if s > 0.0 { wl } else { wr }).fold(f32::MAX, f32::min);
                    let most = (out - me.width * 0.5 - EDGE_MARGIN.get()).max(0.0);
                    if -lane * s > most { -s * most } else { lane }
                };
                if road.upset || t >= LAUNCH_CORNER_MAX.get() || passed(t1.exit) {
                    Launch::Over { t: braked.unwrap_or(0.0).min(LAUNCH_BLEND) }
                } else if passed(t1.apex) && !inside && lane * s < 0.0 {
                    // past the apex the outside column holds its lane outside the line, only squeezed by the road's room:
                    // back to the line at once was a step inwards at the limit, the move the #598 rule keeps out of a bend
                    // [O: Goldbridge, Hard, the left-hander at 200-350, apex 250: 19 lap-1 spins at 250-274 in 16 races,
                    // 17 of them the outside column 2.5-5.6 m outside the line; NeoCity 13 at 175-199 past apex 159]
                    Launch::Run { t1, inside, lane: squeeze(lane), t, braked }
                } else if passed(t1.apex) {
                    // past the apex the columns are over: back to the line. The line crosses the road to the exit (on
                    // NeoCity on to the next bend), and a column held off it was pinned to the edge beside the other [O:
                    // NeoCity, Hard, the right-hander at 89-216, held to its exit: the outside column clamped at the left
                    // edge from 180 on, a car's width from the inside one; contacts in the first 15 s 0.3 -> 6 a race,
                    // lap-1 spins at 180-200 8 -> 45 in 16 races]. Still no attacks to the exit: over at the apex, the
                    // pack attacked at once (contacts 7.9 a race)
                    Launch::Run { t1, inside, lane: 0.0, t, braked }
                } else {
                    // the inside room, and no more than the car can give back by each slice of the road ahead at
                    // `LANE_RATE`: planned from the room at hand, the lane it steers to trailed its plan to the apex
                    // [O: NeoCity, Hard, the right-hander at 89-216, apex 159: the inside column from 6 m inside the line
                    // at 100 still steered 1.3 m inside it at 156, where the road leaves 1.9 m to its paving; on the kerb
                    // on two wheels, it spun at 180-190: 6 lap-1 spins in 16 races, none before #613]
                    let edge = road.room.iter().enumerate().fold(
                        match t1.inside {
                            Side::Left => road.wl,
                            Side::Right => road.wr,
                        },
                        |e, (k, &(wl, wr))| e.min((if s > 0.0 { wr } else { wl }) + LANE_RATE.get() * k as f32 * ROOM_STEP),
                    );
                    // the inside column: `COVER_ROOM` from the inside edge, as a defender covers it; the outside column a
                    // lane further out. In the bend a lane only moves outwards (the #598 rule of the cover: stepping back
                    // in where the road opens out is a move at the limit)
                    let mut want = s * (edge - me.width * 0.5 - EDGE_MARGIN.get() - COVER_ROOM.get()).max(0.0);
                    if !inside {
                        want -= s * LAUNCH_ABREAST.get();
                    }
                    let mut lane = if turned && (want - lane) * s > 0.0 { lane } else { want };
                    if !inside {
                        lane = squeeze(lane);
                    }
                    // the move from the grid place, sized on the first tick that knows the start lane: over
                    // `LAUNCH_MERGE` of the way to the turn-in, no steeper than `LAUNCH_SWERVE` (a grid in the bend
                    // itself, Olympos', has no way to it)
                    if let Some(m) = self.merge.as_mut().filter(|m| m.len <= 0.0) {
                        let ring = road.ring.max(1.0);
                        let to = (t1.turn_in - m.go).rem_euclid(ring);
                        let to = if to > ring * 0.5 { 0.0 } else { to };
                        m.len = (LAUNCH_MERGE.get() * to).max(swerve(lane - m.grid)).max(1.0);
                    }
                    Launch::Run { t1, inside, lane, t, braked }
                }
            }
            Launch::On { lane, t } => {
                let t = t + h;
                let lead = me.speed.max(0.0) * LAUNCH_LEAD.get();
                if road.upset
                    || t >= LAUNCH_MAX.get()
                    || road.bend.is_some()
                    || road.bend_in.is_some_and(|d| d <= lead)
                    || road.corner.is_some_and(|ap| ap.brake_in <= lead)
                {
                    Launch::Over { t: 0.0 }
                } else {
                    Launch::On { lane, t }
                }
            }
            Launch::Over { t } => Launch::Over { t: (t + h).min(LAUNCH_BLEND) },
        };
        self.watch_passes(me, others, road, &seen, h);
        if road.upset {
            // recovering or backing up: no racecraft until the car is driving again
            if self.attacking {
                self.abort(GaveUp::Upset);
            }
            (self.target, self.threat, self.defended, self.defend_in, self.slip) = (None, None, None, false, None);
            (self.beside_by, self.switchback) = (None, None);
            self.go(Mode::Cruise);
            self.cooldown = ATTACK_COOLDOWN.get();
            self.plan = Plan { lane_target: 0.0, pace: base_pace, brake_bias: 0.0, pedal_cap: 1.0 };
            return;
        }
        let beside = seen.left.is_some() || seen.right.is_some();
        let target = self.target.and_then(|s| others.iter().find(|o| o.slot == s));
        let range = (PRESSURE_RANGE.get() + PRESSURE_HEADWAY.get() * me.speed.max(0.0)).min(SIGHT.get());
        let lapper = if self.yield_cool > 0.0 { None } else { lapper(me, others, road, drive) };

        // ---- the modes
        match self.mode {
            Mode::Cruise => {
                if beside {
                    self.go(Mode::SideBySide);
                } else if let Some(l) = lapper {
                    self.start_yield(me, l, road);
                } else if self.try_defend(c, me, others, road, &seen, rng) {
                    // covering the inside: `try_defend` went to Defend
                } else if let Some(a) = seen.ahead.filter(|a| a.gap <= range && (self.closing >= -CLOSING_SLACK || self.switchback.is_some_and(|sw| sw.slot == a.slot))) {
                    // (a car that has just passed us is pressed even as it pulls away: the switchback)
                    (self.target, self.pressed) = (Some(a.slot), 0.0);
                    self.go(Mode::Pressure);
                }
            }
            Mode::Pressure => {
                // press whichever car is ahead now
                match seen.ahead.filter(|a| a.gap <= range * 1.3) {
                    Some(a) if self.target != Some(a.slot) => (self.target, self.pressed) = (Some(a.slot), 0.0),
                    Some(_) => {}
                    None if self.dwell >= MODE_DWELL => {
                        self.target = None;
                        self.go(Mode::Cruise);
                    }
                    None => {}
                }
                if beside {
                    self.go(Mode::SideBySide);
                } else if let Some(l) = lapper {
                    self.start_yield(me, l, road);
                } else if self.try_defend(c, me, others, road, &seen, rng) {
                    // covering the inside: `try_defend` went to Defend
                } else if self.mode == Mode::Pressure {
                    self.pressed += h;
                    if let Some(t) = self.target.and_then(|s| others.iter().find(|o| o.slot == s)).filter(|t| along(me, t, road.ring) > 0.0) {
                        self.try_attack(me, t, others, road, drive, held, rng);
                    }
                }
            }
            Mode::Attack => match target {
                None => self.abort(GaveUp::GotAway),
                Some(t) => {
                    let s = along(me, t, road.ring);
                    let len = (me.length + t.length) * 0.5;
                    if s < -(len + CLEAR_GAP.get()) {
                        self.passed();
                    } else if s.abs() < len {
                        self.hold = self.plan.lane_target;
                        self.go(Mode::SideBySide);
                    } else if s > 0.0 {
                        // still behind: the attack is off when the side closes, takes too long, the target gets away,
                        // or the corner comes with no car alongside
                        let turned_in = self.corner.is_some_and(|id| road.section == id && road.bend.is_some());
                        // phase 7: judged on the road `ATTACK_ROOM_AHEAD` ahead, not the lane's 0.75 s
                        let near = road.within(ATTACK_ROOM_AHEAD.get());
                        if let Some(why) = Self::shut(me, t, others, &near, self.side, drive, (me.width + t.width) * 0.5 + KEEP_SIDE) {
                            // no lane left beside the target (the line has crossed the road, the target moved over to
                            // cover it): across to the other side once if that one is open, then the attack is off
                            let other = self.side.other();
                            if self.switches == 0 && Self::room(me, t, others, &near, other, drive, separation(me.width, t.width, drive)) {
                                (self.side, self.switches, self.target_lane, self.corner, self.in_corner) = (other, 1, intent(t), None, false);
                            } else {
                                let moved = (intent(t) - self.target_lane) * self.side.sign();
                                self.abort(if moved >= COVERED_SHIFT { GaveUp::Covered } else { why });
                            }
                        } else if turned_in && ALONGSIDE_MIN.get() > 0.0 {
                            self.abort(GaveUp::NotAlongside);
                        } else if self.dwell > ATTACK_MAX.get() {
                            self.abort(GaveUp::TooLong);
                        } else if s > range * 1.5 {
                            self.abort(GaveUp::GotAway);
                        }
                    }
                }
            },
            Mode::SideBySide => {
                if !self.attacking {
                    if !beside && self.dwell >= MODE_DWELL {
                        self.go(Mode::Cruise);
                    }
                } else if let Some(t) = target {
                    let s = along(me, t, road.ring);
                    let len = (me.length + t.length) * 0.5;
                    if s < -(len + CLEAR_GAP.get()) {
                        self.passed();
                    } else if s >= len + CLEAR_GAP.get() {
                        // the target is clear ahead again (by as much as a pass needs the other way, so a gap that
                        // hovers at a car length does not end the attack): it did not come off
                        if self.backing {
                            (self.attacking, self.backing, self.corner, self.in_corner) = (false, false, None, false);
                            self.go(Mode::Pressure);
                        } else {
                            self.abort(GaveUp::LostOut);
                        }
                    } else if !self.in_corner && self.corner.is_some_and(|id| road.section == id && road.bend.is_some()) {
                        // turn-in: with too little of the car alongside the corner is the other car's
                        self.in_corner = true;
                        if s > 0.0 && 1.0 - s / len.max(0.1) < ALONGSIDE_MIN.get() {
                            self.backing = true;
                            self.gave_up = Some(GaveUp::NotAlongside);
                            self.tally.aborts += 1;
                            self.tally.why[GaveUp::NotAlongside as usize] += 1;
                            self.cooldown = ATTACK_COOLDOWN.get();
                        }
                    }
                } else {
                    self.attacking = false;
                }
            }
            Mode::Defend => {
                if beside {
                    // a car alongside is the limiter's business; the move stays made until the corner's exit
                    self.go(Mode::SideBySide);
                } else if self.dwell > DEFEND_MAX {
                    // the corner never came (counted as held)
                    self.tally.held += 1;
                    (self.defended, self.defend_in) = (None, false);
                    self.leave_defence(me, others, road, range);
                }
            }
            Mode::Yield => match self.threat.and_then(|s| others.iter().find(|o| o.slot == s)) {
                None => {
                    self.threat = None;
                    self.go(Mode::Cruise);
                }
                Some(l) => {
                    let s = along(me, l, road.ring);
                    let reach = YIELD_RANGE.get() + YIELD_CALM.get() * (1.0 - drive);
                    if s > (me.length + l.length) * 0.5 + CLEAR_GAP.get() {
                        // through
                        self.tally.yields += 1;
                        self.threat = None;
                        self.go(Mode::Cruise);
                    } else if self.dwell > YIELD_MAX.get() || (s < -reach * 1.5 && self.dwell >= MODE_DWELL) {
                        // stuck behind for too long, or it fell back: race again
                        if self.dwell > YIELD_MAX.get() {
                            self.yield_cool = YIELD_COOLDOWN;
                        }
                        self.threat = None;
                        self.go(Mode::Cruise);
                    }
                }
            },
        }
        // the corner of an attack is over once the car has been in it and left its section
        if let Some(id) = self.corner {
            if road.section == id && road.bend.is_some() {
                self.in_corner = true;
            } else if self.in_corner && road.section != id {
                (self.corner, self.in_corner) = (None, false);
            }
        }

        // the corner of a defence: its exit makes the next move possible and tells whether the block held
        if let Some(id) = self.defended {
            if road.section == id && road.bend.is_some() {
                self.defend_in = true;
            } else if self.defend_in && road.section != id {
                let threat = self.threat.filter(|_| self.mode != Mode::Yield).and_then(|s| others.iter().find(|o| o.slot == s));
                if threat.is_some_and(|t| along(me, t, road.ring) > 0.0) {
                    self.tally.beaten += 1;
                } else {
                    self.tally.held += 1;
                }
                (self.defended, self.defend_in) = (None, false);
                match self.mode {
                    Mode::Defend => self.leave_defence(me, others, road, range),
                    Mode::Yield => {}
                    _ => self.threat = None,
                }
            }
        }

        self.mistakes(c, me, others, road, &seen, rng, h);

        // ---- the plan of the mode
        // the lane a car keeps when nothing else wants one: the inside it covers until the corner's exit (going back
        // would be a second move), its grid column at the start, else the line
        // (#613: on its way there from its grid place)
        let merging = match self.launch {
            Launch::On { .. } | Launch::Run { .. } => self.merge.filter(|m| m.k(me.s, road.ring) < 1.0),
            _ => None,
        };
        let line = match (self.defended, self.launch) {
            (Some(_), _) => self.cover,
            (None, Launch::On { lane, .. } | Launch::Run { lane, .. }) => merging.map_or(lane, |m| m.lane(lane, me.s, road.ring)),
            _ => 0.0,
        };
        let (mut lane, mut pace, mut bias, mut cap) = (line, base_pace, 0.0f32, 1.0f32);
        let mut follow = FOLLOW_GAP.get();
        match self.mode {
            Mode::Cruise => {}
            Mode::Pressure => {
                // closer the more the driver goes for it and the longer it has been there
                follow += (FOLLOW_GAP_PRESS.get() - follow) * drive * (self.pressed / PRESS_BUILD).min(1.0);
            }
            Mode::Attack | Mode::SideBySide if self.attacking => {
                follow = FOLLOW_GAP_PRESS.get() * ATTACK_FOLLOW;
                let t = self.target.and_then(|s| others.iter().find(|o| o.slot == s));
                lane = match (self.mode, t) {
                    (Mode::Attack, Some(t)) => Self::beside(me, t, &road.within(ATTACK_ROOM_AHEAD.get()), self.side, drive).0,
                    _ => self.hold,
                };
                if !self.backing {
                    // the push lasts as long as the attack; the late braking is for the corner it was set up into
                    pace *= 1.0 + (ATTACK_PUSH.get() * drive).min(road.push_room.max(0.0));
                    if self.corner.is_some() && !self.in_corner {
                        bias = drive * BRAKE_LATE.get() * self.corner_speed;
                    }
                }
                if self.backing {
                    cap = 0.0;
                }
            }
            Mode::Defend => pace *= DEFEND_PACE.get(),
            Mode::Yield => {
                lane = self.side.sign() * YIELD_LANE.get();
                pace *= YIELD_PACE.get();
            }
            // beside a car that is not ours to pass: our lane, as far as the limiter lets us
            _ => {}
        }
        // the driver's own variation from corner to corner shows when it cruises or follows (a racing move sets its own
        // pace: the push, the cover, the yield); a mistake on its way, in any mode
        if matches!(self.mode, Mode::Cruise | Mode::Pressure) {
            pace *= self.jitter;
        }
        match self.slip {
            Some(Mistake { kind: Slip::EarlyBrake, in_corner: false, corner, .. }) => {
                let early = MISTAKE_EARLY.get() * road.corner.map_or(me.speed, |ap| ap.speed);
                bias -= early;
                if road.corner.is_some_and(|ap| ap.id == corner && ap.brake_in > 0.0 && ap.brake_in <= early) {
                    cap = cap.min(-MISTAKE_DAB.get());
                }
            }
            Some(Mistake { kind: Slip::Slow, .. }) => pace *= MISTAKE_SLOW.get(),
            Some(Mistake { kind: Slip::Wide, outside, wide_t: Some(_), .. }) => lane += outside.sign() * MISTAKE_WIDE.get(),
            _ => {}
        }
        // the start: a short following gap, which comes back to the mode's over `LAUNCH_BLEND` after it
        let launch_follow = LAUNCH_FOLLOW.get();
        if follow > launch_follow {
            follow = launch_follow + (follow - launch_follow) * self.launch_k();
        }
        let lift_only = self.lift_only();

        // ---- always on: the road, the cars beside, the car ahead in our lane
        let half = me.width * 0.5 + EDGE_MARGIN.get() + if road.bend.is_some() { EDGE_MARGIN_BEND.get() } else { 0.0 };
        // phase 7: an attacker pulling out reads the road `ATTACK_ROOM_AHEAD` ahead (as its lane beside the target)
        let lane_road = if self.attacking && !self.backing && matches!(self.mode, Mode::Attack | Mode::SideBySide) { road.within(ATTACK_ROOM_AHEAD.get()) } else { *road };
        let (mut road_lo, mut road_hi) = (-lane_road.wl + half, lane_road.wr - half);
        // #613: a grid place beside the road the line knows (Atlantika's back rows stand 1.3 m outside it) is left as
        // gradually as any other: the road's bound gives way to the move's lane until the move is done [O: Hard, slot 6
        // pulled 3 m in at GO by the clamp alone]
        if let (Some(_), None) = (merging, self.defended) {
            (road_lo, road_hi) = (road_lo.min(line), road_hi.max(line));
        }
        let (mut lo, mut hi) = if road_lo <= road_hi { (road_lo, road_hi) } else { ((road_lo + road_hi) * 0.5, (road_lo + road_hi) * 0.5) };
        let sep = separation(me.width, me.width, drive);
        if let Some(l) = seen.left {
            lo = lo.max(me.offset + l.lateral + sep);
        }
        if let Some(r) = seen.right {
            hi = hi.min(me.offset + r.lateral - sep);
        }
        if lo > hi {
            // no lane with the driver's margin between the road edge and the car beside (or between two cars): stay on
            // the road, in the middle of what there is. If the bodies are about to touch, a car that is clearly behind
            // (the other more than `SQUEEZE_AHEAD` ahead) lifts, so the other gets ahead; level cars both hold (phase 7:
            // before, a car any way behind lifted, and the car beside got every place)
            let mid = ((lo + hi) * 0.5).clamp(road_lo.min(road_hi), road_lo.max(road_hi));
            (lo, hi) = (mid, mid);
            let yields = |nb: Option<Neighbour>| nb.is_some_and(|nb| nb.lateral.abs() < me.width + KEEP_SIDE && nb.along > SQUEEZE_AHEAD.get());
            if yields(seen.left) || yields(seen.right) {
                cap = cap.min(0.0);
            }
        }
        lane = lane.clamp(lo, hi);
        // #613: a column's arc into turn 1 is tighter than the line's. The inside column's is its path along the inside
        // edge (`FirstCorner::inside_radius`), held from GO to the exit: by how far it was off the line, the cut fell
        // to nothing at the apex, where it counts [O: NeoCity, Hard, the right-hander at 89-216: the inside column came
        // from 7 m inside at the turn-in and slid 2-3 m wide after the apex; lap-1 spins 8 -> 41 in 16 races]. The
        // outside column has to come back by as far as it runs off the line (the lane it plans, the lane it steers to
        // or where it is, whichever is furthest: the car lags its plan), at the bend's tightest radius. A margin on top
        if let Launch::Run { t1, inside, .. } = self.launch {
            let r = t1.radius.abs().max(1.0);
            pace *= LAUNCH_PACE.get()
                * if inside {
                    (t1.inside_radius / r).clamp(0.25, 1.0).sqrt()
                } else {
                    // and no faster than its own path's radius allows: it starts where the road is wide, often inside
                    // the line, and crosses it to the apex on a tighter arc than a parallel one [O: Goldbridge, Hard, the
                    // left-hander at 200-350: the outside column from 4.4 m inside the line at 192 to 1 m outside it at
                    // 263, at 180 km/h at 241; it slid 4 m wide of its lane and spun]
                    let off = lane.abs().max(me.lane.abs()).max(me.offset.abs());
                    ((r - off).max(r * 0.5) / r).min(t1.outside_radius / r).clamp(0.25, 1.0).sqrt()
                };
        }
        // #598: in the corner it covers, a cover lane the road squeezed stays squeezed to the section's end. Released
        // where the bend opens out, it stepped back to the inside at the limit [O: NeoCity, Hard, the right-hander at
        // 100-205: cover 3.3 m, clamped to 0.1 in the bend, back to 3.3 at its exit at 190 km/h; the car slid 38 degrees
        // and hit the right-hand wall at node 281]
        if self.mode == Mode::Defend && self.defend_in {
            self.cover = if self.cover > 0.0 { lane.clamp(0.0, self.cover) } else { lane.clamp(self.cover, 0.0) };
        }
        let follow_m = (follow * me.speed).max(FOLLOW_MIN);
        for o in others {
            let s = along(me, o, road.ring);
            if s <= 0.0 || s > SIGHT.get() {
                continue;
            }
            let bumper = s - (me.length + o.length) * 0.5;
            let closing = (me.speed - o.speed).max(0.0);
            // in our lane? Close up, where the two bodies really are; further off, the lanes they steer to
            let (width, apart) = ((me.width + o.width) * 0.5, (o.offset - me.offset).abs());
            let near = bumper < me.length + closing * NEAR_TIME;
            if (near && apart >= width) || (!near && (intent(o) - me.lane).abs() >= width + KEEP_SIDE) {
                continue;
            }
            // a car we overlap along the road and are more than half beside is a car beside us, not one ahead: the
            // lane limiter keeps us apart, braking would only hand it the place
            if bumper < 0.0 && apart >= width * 0.5 {
                continue;
            }
            // phase 7: an attacker pulling out keeps `ATTACK_FOLLOW_SHARE` of the time for the car it attacks
            let ft = if self.attacking && !self.backing && self.target == Some(o.slot) { FOLLOW_TIME.get() * ATTACK_FOLLOW_SHARE.get() } else { FOLLOW_TIME.get() };
            // phase 7: a gap that opens (the car ahead faster) counts `FOLLOW_OPENING` of its speed: a car pulling away
            // gives the throttle back instead of holding the follower at its own part of the following gap
            let rel = me.speed - o.speed;
            let closing_k = if rel >= 0.0 { closing } else { rel * FOLLOW_OPENING.get() };
            let mut keep = ((bumper - closing_k * ft) / follow_m).clamp(-1.0, 1.0);
            // at the start a car lifts behind a slower starter, but brakes only when it is about to touch it: braking
            // for every car ahead sent a wave down the field. #613: from turn 1's braking point on it brakes
            if lift_only && bumper >= FOLLOW_MIN {
                keep = keep.max(0.0);
            }
            cap = cap.min(keep);
        }
        if me.speed < CREEP_SPEED {
            cap = cap.max(CREEP_PEDAL);
        }
        self.plan = Plan { lane_target: lane, pace, brake_bias: bias, pedal_cap: cap };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(slot: usize, node: usize, offset: f32, speed: f32) -> Traffic {
        Traffic { slot, node, offset, lane: 0.0, speed, width: 2.1, length: 4.4, align: 1.0, pos: (0.0, node as f32), route: 0, s: node as f32, race_m: 0.0, steered: true }
    }

    /// A driver's state well after its start (the start is tested on its own).
    fn fresh(c: &Character) -> Racecraft {
        Racecraft { launch: Launch::Over { t: LAUNCH_BLEND }, ..Racecraft::new(c) }
    }

    fn straight(n: usize) -> Vec<f32> {
        vec![0.0; n]
    }

    fn driver(nick: &str) -> Driver {
        Driver { nick: nick.into(), ..Driver::default() }
    }

    #[test]
    fn perception_finds_the_nearest_car_ahead_behind_and_alongside() {
        let me = car(0, 100, 0.5, 30.0);
        let others = [car(1, 130, 2.0, 20.0), car(2, 112, -1.0, 25.0), car(3, 80, 0.0, 35.0), car(4, 95, 0.0, 28.0), car(5, 102, 3.0, 30.0)];
        let p = Perception::build(&me, &others, &straight(1000), 1000.0);
        let a = p.ahead.unwrap();
        assert_eq!((a.slot, a.gap), (2, 12.0), "the nearer of the two cars ahead");
        assert_eq!(a.closing, 5.0, "we are 5 m/s faster than it");
        assert_eq!(a.lateral, -1.5, "it is 1.5 m to our left");
        let b = p.behind.unwrap();
        assert_eq!((b.slot, b.gap), (4, 5.0));
        assert_eq!(b.closing, -2.0, "it is slower than we are: it falls back");
        let s = p.alongside.unwrap();
        assert_eq!((s.slot, s.gap, s.lateral), (5, 2.0, 2.5));
        assert!(p.corner.is_none(), "a straight line has no corner");
    }

    #[test]
    fn a_car_behind_closes_when_it_is_the_faster() {
        let p = Perception::build(&car(0, 100, 0.0, 30.0), &[car(1, 90, 0.0, 36.0)], &straight(1000), 1000.0);
        assert_eq!(p.behind.unwrap().closing, 6.0);
    }

    #[test]
    fn gaps_wrap_round_the_finish_line() {
        // 1000 nodes: a car at node 5 is 15 ahead of one at 990, and the one at 990 is 15 behind it
        let ring = straight(1000);
        let p = Perception::build(&car(0, 990, 0.0, 30.0), &[car(1, 5, 0.0, 30.0)], &ring, 1000.0);
        assert_eq!(p.ahead.unwrap().gap, 15.0);
        let p = Perception::build(&car(1, 5, 0.0, 30.0), &[car(0, 990, 0.0, 30.0)], &ring, 1000.0);
        assert_eq!(p.behind.unwrap().gap, 15.0);
    }

    #[test]
    fn cars_out_of_sight_are_not_perceived() {
        let far = SIGHT.get() as usize + 5;
        let p = Perception::build(&car(0, 100, 0.0, 30.0), &[car(1, 100 + far, 0.0, 10.0), car(2, 100 - far, 0.0, 10.0)], &straight(1000), 1000.0);
        assert_eq!((p.ahead, p.behind, p.alongside), (None, None, None));
    }

    #[test]
    fn the_next_corner_gives_its_inside_side_and_distance() {
        // a right turn (positive radius) from node 120, a left one (negative) from node 300
        let mut r = straight(500);
        r[120..160].fill(60.0);
        r[300..340].fill(-45.0);
        let c = Perception::build(&car(0, 100, 0.0, 30.0), &[], &r, 500.0).corner.unwrap();
        assert_eq!((c.dist, c.inside, c.radius), (20.0, Side::Right, 60.0));
        let c = Perception::build(&car(0, 200, 0.0, 30.0), &[], &r, 500.0).corner.unwrap();
        assert_eq!((c.dist, c.inside, c.radius), (100.0, Side::Left, -45.0));
        // inside a corner: it is the next one, at distance 0
        assert_eq!(Perception::build(&car(0, 130, 0.0, 30.0), &[], &r, 500.0).corner.unwrap().dist, 0.0);
        // beyond the look-ahead
        let far = Perception::build(&car(0, 160, 0.0, 30.0), &[], &r, 500.0).corner.unwrap();
        assert_eq!(far.dist, 140.0);
        assert!(next_corner(160, &r, 100.0).is_none(), "the left turn is 140 nodes away: outside a 100 m look");
        assert_eq!(Side::Right.sign(), 1.0);
        assert_eq!(Side::Left.sign(), -1.0);
    }

    #[test]
    fn the_shipped_table_is_well_formed_and_covers_the_26_profiles() {
        let rows = table_rows(TABLE).expect("assets/ai/characters.txt");
        // the PlayerNick of the 26 League/Profiles/*.adp files
        let nicks = [
            "B", "Scarface", "Spreddo", "Zeb", "Baby", "Bullit", "Everest", "Gangsta", "El Toro", "Shiny", "Crazy Joe", "Bongo", "Radical", "Lightning", "Big Monty",
            "The Russian", "Bulldog", "Stripes", "Barbie", "Redneck", "Doc", "Slasher", "Spitfire", "Shades", "Iceman", "Gekko",
        ];
        for nick in nicks {
            let key = name_key(nick);
            for tr in TRAITS {
                assert_eq!(rows.iter().filter(|r| r.0 == key && r.1 == tr).count(), 1, "{nick} {tr}");
            }
        }
        assert_eq!(rows.len(), nicks.len() * TRAITS.len(), "no name outside the 26");
        // each of the 26 has one Rivals first name, every name of the pool once (#577 phase 4)
        let names = name_rows(TABLE).expect("the name lines");
        let pool = [
            "Kimi", "Max", "Lando", "George", "Charles", "Lewis", "Oscar", "Carlos", "Sergio", "Valtteri", "Daniel", "Esteban", "Pierre", "Sebastian", "Nico", "Fernando", "Jenson", "Mark",
            "Pastor", "Rubens", "Felipe", "Heikki", "Robert", "Michael", "Susie", "Sabine",
        ];
        assert_eq!(names.len(), 26);
        for nick in nicks {
            assert!(rivals_name(nick).is_some_and(|n| pool.contains(&n)), "{nick}");
        }
        for name in pool {
            assert_eq!(names.iter().filter(|r| r.1 == name).count(), 1, "{name}");
        }
    }

    #[test]
    fn rivals_names_are_shown_under_rivals_only() {
        assert_eq!(shown_nick("Crazy Joe", AiStyle::Rivals), "Pastor");
        assert_eq!(shown_nick("CRAZY_JOE", AiStyle::Rivals), "Pastor", "found like the traits, by the key");
        assert_eq!(shown_nick("Crazy Joe", AiStyle::Classic), "Crazy Joe");
        assert_eq!(shown_nick("Modder", AiStyle::Rivals), "Modder", "a profile the table does not know keeps its nick");
        // a malformed name line is refused
        assert!(name_rows("A name Max\nB name Max\n").is_err());
        assert!(name_rows("A name Max\nA name Lewis\n").is_err());
        assert!(name_rows("A name M4x\n").is_err());
        assert_eq!(table_rows("A name Max\nA pace 1.0\n").map(|r| r.len()), Ok(1), "name lines are not traits");
    }

    #[test]
    fn a_driver_is_built_from_the_table_and_its_profile() {
        let mut d = driver("Crazy Joe");
        d.temper = crate::ai::Temper { aggression: 0.5, eagerness: 0.66 };
        d.aggression_raw = Some(0.71);
        let c = Character::for_driver(&d);
        assert_eq!((c.pace, c.defence, c.consistency, c.composure), (0.995, 0.2, 0.15, 0.2));
        assert_eq!(c.aggression, 0.71, "the raw .adp value, not the Classic 0.5");
        assert_eq!(c.eagerness, 0.66);
        // a profile with neither spelling: the Classic temper's value
        d.aggression_raw = None;
        assert_eq!(Character::for_driver(&d).aggression, 0.5);
        // the key ignores case, spaces and punctuation
        assert_eq!(Character::for_driver(&driver("crazy_JOE")).pace, 0.995);
    }

    #[test]
    fn an_unknown_driver_gets_stable_traits_in_range() {
        let a = Character::for_driver(&driver("Mod Driver 7"));
        assert_eq!(a, Character::for_driver(&driver("mod driver 7")), "the same every race");
        assert!((FALLBACK_PACE.0..=FALLBACK_PACE.1).contains(&a.pace), "pace {}", a.pace);
        for v in [a.defence, a.consistency, a.composure] {
            assert!((FALLBACK_UNIT.0..=FALLBACK_UNIT.1).contains(&v), "trait {v}");
        }
        // two names differ somewhere (the hash is not constant)
        assert_ne!(a, Character::for_driver(&driver("Another One")));
    }

    #[test]
    fn pace_spread_scales_the_distance_from_one() {
        assert!((spread_pace(1.02, 1.0) - 1.02).abs() < 1e-6);
        assert_eq!(spread_pace(1.02, 0.0), 1.0, "spread 0 = the Classic corner speed");
        assert!((spread_pace(0.97, 2.0) - 0.94).abs() < 1e-6);
        // the default spread leaves the table's pace as it is
        assert!((Character { pace: 0.97, ..Character::default() }.pace_factor() - 0.97).abs() < 1e-6);
    }

    /// A straight road 8 m wide each side of the line, no corner in sight.
    fn road(nodes: usize) -> Road {
        Road { ring: nodes as f32, wl: 8.0, wr: 8.0, room: [(8.0, 8.0); ROOM_STEPS], section: 0, bend: None, corner: None, bend_in: None, push_room: 1.0, form: 0.0, upset: false, first: None }
    }

    /// The same road with a corner to slow for: braking starts in 60 nodes, its inside is on `inside`.
    fn before_corner(inside: Side) -> Road {
        Road { corner: Some(Approach { id: 7, brake_in: 60.0, speed: 25.0, inside }), ..road(1000) }
    }

    /// The most aggressive driver (drive 1), otherwise average.
    fn keen() -> Character {
        Character { aggression: 1.0, ..Character::default() }
    }

    fn tick(r: &mut Racecraft, c: &Character, me: &Traffic, others: &[Traffic], road: &Road, rng: &mut u32) {
        let seen = Perception::build(me, others, &straight(road.ring as usize), road.ring);
        r.update(c, me, others, road, seen, rng, 0.02);
    }

    /// The sideways distance a driver of `drive` keeps from a car (both 2.1 m wide), and an attacker's pace with full drive.
    fn sep(drive: f32) -> f32 {
        separation(2.1, 2.1, drive)
    }

    fn pushed() -> f32 {
        1.0 + ATTACK_PUSH.get()
    }

    /// A driver that has pressed car 1 for a long time: its next chance to attack is a certainty.
    fn pressing(c: &Character) -> Racecraft {
        let mut r = fresh(c);
        (r.mode, r.target, r.pressed) = (Mode::Pressure, Some(1), 20.0);
        r
    }

    #[test]
    fn perception_sorts_the_cars_beside_into_left_and_right() {
        let me = car(0, 100, 0.5, 30.0);
        let others = [car(1, 102, 3.0, 30.0), car(2, 99, -2.0, 30.0), car(3, 101, 6.0, 30.0), car(4, 110, 0.5, 30.0)];
        let p = Perception::build(&me, &others, &straight(1000), 1000.0);
        assert_eq!(p.right.map(|n| (n.slot, n.lateral)), Some((1, 2.5)), "the nearer of the two on the right");
        assert_eq!(p.left.map(|n| (n.slot, n.lateral)), Some((2, -2.5)));
        // two cars on one offset: the lower slot is the left one for both
        let a = Perception::build(&car(0, 100, 1.0, 30.0), &[car(1, 100, 1.0, 30.0)], &straight(1000), 1000.0);
        let b = Perception::build(&car(1, 100, 1.0, 30.0), &[car(0, 100, 1.0, 30.0)], &straight(1000), 1000.0);
        assert!(a.right.is_some() && a.left.is_none() && b.left.is_some() && b.right.is_none());
    }

    #[test]
    fn alone_a_car_cruises_on_the_line_at_its_pace() {
        let c = Character { pace: 0.97, ..Character::default() };
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 10, 1.5, 30.0), &[], &road(500), &mut 1);
        assert_eq!((r.mode, r.plan.lane_target, r.plan.brake_bias, r.plan.pedal_cap), (Mode::Cruise, 0.0, 0.0, 1.0));
        assert!((r.plan.pace - 0.97).abs() < 1e-6);
        assert!((r.dwell - 0.02).abs() < 1e-6);
    }

    /// #617: on a level with a form drop the pace drifts between the character's and that much less, by the driver's
    /// part of it; a steady level draws nothing from the car's dice.
    #[test]
    fn a_drivers_form_drifts_below_its_pace() {
        let c = Character { pace: 1.0, consistency: 0.0, ..Character::default() };
        let (me, drop) = (car(0, 10, 0.0, 30.0), 0.06);
        let on = Road { form: drop, ..road(500) };
        let (mut r, mut rng) = (fresh(&c), 7u32);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut last: Option<f32> = None;
        // 20 minutes of driving alone
        for _ in 0..60_000 {
            tick(&mut r, &c, &me, &[], &on, &mut rng);
            assert!((0.0..=1.0).contains(&r.form()), "form {}", r.form());
            assert!((r.plan.pace - (1.0 - drop * r.form())).abs() < 1e-6);
            // no jumps: a tick moves the pace by no more than the ease allows
            if let Some(p) = last {
                assert!((r.plan.pace - p).abs() <= drop * 0.02 / FORM_EASE.get() + 1e-6);
            }
            last = Some(r.plan.pace);
            (lo, hi) = (lo.min(r.plan.pace), hi.max(r.plan.pace));
        }
        assert!(hi > 1.0 - drop * 0.15 && lo < 1.0 - drop * 0.85, "the pace went from {lo} to {hi}");
        assert!(rng != 7);
        // the steadiest driver has `FORM_STEADY` of the drop
        let steady = Character { consistency: 1.0, ..c };
        assert!((steady.form_share() - FORM_STEADY.get()).abs() < 1e-6 && (c.form_share() - 1.0).abs() < 1e-6);
        // a steady level: the character's pace, and the dice are not touched
        let (mut r, mut rng) = (fresh(&c), 7u32);
        for _ in 0..3000 {
            tick(&mut r, &c, &me, &[], &road(500), &mut rng);
        }
        assert_eq!((r.plan.pace, r.form(), rng), (1.0, 0.0, 7));
        // on form from GO to the end of the start: the grid's columns run at one pace
        let (mut r, mut rng) = (Racecraft::new(&c), 7u32);
        tick(&mut r, &c, &me, &[], &on, &mut rng);
        assert!(r.launching() && r.form() == 0.0 && rng == 7);
    }

    #[test]
    fn a_car_ahead_in_range_is_pressed_unless_it_pulls_away() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 30.0);
        // 20 m ahead at our speed (the range at 30 m/s is 10 + 0.5 x 30 = 25 m)
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[car(1, 120, 0.0, 30.0)], &road(1000), &mut 1);
        assert_eq!((r.mode, r.target), (Mode::Pressure, Some(1)));
        // pulling away at 5 m/s, or 40 m ahead: not pressed
        for other in [car(1, 120, 0.0, 35.0), car(1, 140, 0.0, 30.0)] {
            let mut r = fresh(&c);
            tick(&mut r, &c, &me, &[other], &road(1000), &mut 1);
            assert_eq!((r.mode, r.target), (Mode::Cruise, None));
        }
    }

    #[test]
    fn a_much_slower_car_is_passed_at_once_on_the_roomier_side() {
        let c = keen();
        let me = car(0, 100, 0.0, 40.0);
        // 30 m ahead, 20 m/s slower: 1.3 s away. On the line the right has as much room as the left: the right
        let mut r = fresh(&c);
        for _ in 0..2 {
            tick(&mut r, &c, &me, &[car(1, 130, 0.0, 20.0)], &road(1000), &mut 1);
        }
        assert_eq!((r.mode, r.side, r.tally.attacks), (Mode::Attack, Side::Right, 1));
        // drive 1: 2.1 m of car and half of the side margin beside the target
        assert!((r.plan.lane_target - sep(1.0)).abs() < 1e-5 && sep(1.0) == 2.1 + SIDE_MARGIN.get() * 0.5, "lane {}", r.plan.lane_target);
        assert_eq!(r.plan.brake_bias, 0.0, "no corner: no late braking");
        // the slow car 2 m right of the line (closer to our lane than the room we keep): more road on its left
        let mut r = fresh(&c);
        for _ in 0..2 {
            tick(&mut r, &c, &me, &[Traffic { lane: 2.0, ..car(1, 130, 2.0, 20.0) }], &road(1000), &mut 1);
        }
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Left));
        assert!((r.plan.lane_target - (2.0 - sep(1.0))).abs() < 1e-5);
        // 3 m right of the line it is out of our way: no pass, we drive by in our lane
        let mut r = fresh(&c);
        for _ in 0..2 {
            tick(&mut r, &c, &me, &[car(1, 130, 3.0, 20.0)], &road(1000), &mut 1);
        }
        assert_eq!((r.mode, r.tally.attacks, r.plan.lane_target), (Mode::Pressure, 0, 0.0));
    }

    #[test]
    fn the_inside_is_chosen_before_a_left_and_a_right_corner() {
        let c = keen();
        let (me, ahead) = (car(0, 100, 0.0, 40.0), car(1, 110, 0.0, 40.0));
        for (inside, lane) in [(Side::Right, sep(1.0)), (Side::Left, -sep(1.0))] {
            let mut r = pressing(&c);
            tick(&mut r, &c, &me, &[ahead], &before_corner(inside), &mut 1);
            assert_eq!((r.mode, r.side, r.tally.attacks), (Mode::Attack, inside, 1));
            assert!((r.plan.lane_target - lane).abs() < 1e-5, "lane {}", r.plan.lane_target);
            // late braking for this corner (`BRAKE_LATE` x 25 m/s) and the push
            assert!((r.plan.brake_bias - BRAKE_LATE.get() * 25.0).abs() < 1e-5 && (r.plan.pace - pushed()).abs() < 1e-5, "bias {} pace {}", r.plan.brake_bias, r.plan.pace);
        }
        // on the track's Hard level there is little room to push: the cap wins
        let mut r = pressing(&c);
        tick(&mut r, &c, &me, &[ahead], &Road { push_room: 0.03, ..before_corner(Side::Right) }, &mut 1);
        assert!((r.plan.pace - 1.03).abs() < 1e-5, "pace {}", r.plan.pace);
        // a driver with no aggression above the floor attacks without either
        let calm = Character::default();
        let mut r = pressing(&calm);
        tick(&mut r, &calm, &me, &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.plan.brake_bias, r.plan.pace), (Mode::Attack, 0.0, 1.0));
    }

    #[test]
    fn no_attack_without_room_on_the_inside_and_one_roll_per_corner() {
        let c = keen();
        let me = car(0, 100, 0.0, 40.0);
        // the car ahead hugs the inside: 5 m right of the line on a road 8 m wide. No attack, and no dice are cast for a
        // side that is shut (#579)
        let mut r = pressing(&c);
        for _ in 0..3 {
            tick(&mut r, &c, &me, &[car(1, 110, 5.0, 40.0)], &before_corner(Side::Right), &mut 1);
        }
        assert_eq!((r.mode, r.tally.attacks, r.rolled), (Mode::Pressure, 0, None));
        // the inside opens up: now the driver rolls (a keen driver long on the tail always goes)
        tick(&mut r, &c, &me, &[car(1, 110, 0.0, 40.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.rolled), (Mode::Attack, Some(7)));
        // once this corner's dice are cast, it gets no second roll
        let mut r = pressing(&c);
        r.rolled = Some(7);
        tick(&mut r, &c, &me, &[car(1, 110, 0.0, 40.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Pressure);
    }

    /// The road beside the line in slices of `ROOM_STEP`: `left` / `right` metres up to slice `from`, then `wl` / `wr`.
    fn closing_road(base: Road, from: usize, wl: f32, wr: f32) -> Road {
        let mut room = base.room;
        for w in room.iter_mut().skip(from) {
            *w = (wl, wr);
        }
        Road { room, ..base }
    }

    #[test]
    fn an_attack_takes_the_side_that_stays_open() {
        let c = keen();
        let (me, ahead) = (car(0, 100, 0.0, 40.0), car(1, 110, 0.0, 40.0));
        // a straight on which the car ahead holds us up; the right closes in 1 s (the line crosses to that edge), the
        // left stays open: the attack goes left even though the right is as roomy now
        let held = |r: &mut Racecraft| r.plan.pedal_cap = 0.5;
        let mut r = pressing(&c);
        held(&mut r);
        tick(&mut r, &c, &me, &[ahead], &closing_road(road(1000), 4, 8.0, 1.0), &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Left));
        let mut r = pressing(&c);
        held(&mut r);
        tick(&mut r, &c, &me, &[ahead], &closing_road(road(1000), 4, 1.0, 8.0), &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Right));
        // both sides shut within 1 s: no attack and no dice
        let mut r = pressing(&c);
        held(&mut r);
        tick(&mut r, &c, &me, &[ahead], &closing_road(road(1000), 4, 1.0, 1.0), &mut 1);
        assert_eq!((r.mode, r.tally.attacks), (Mode::Pressure, 0));
        assert!(r.roll_in <= 0.0, "no roll was used up");
    }

    #[test]
    fn an_attack_into_a_corner_needs_the_inside_to_last_to_the_braking_point() {
        let c = keen();
        let (me, ahead) = (car(0, 100, 0.0, 40.0), car(1, 110, 0.0, 40.0));
        // braking in 60 m at 40 m/s: 1.5 s. The inside (right) shuts after 1 s: no attack
        let mut r = pressing(&c);
        tick(&mut r, &c, &me, &[ahead], &closing_road(before_corner(Side::Right), 4, 8.0, 1.0), &mut 1);
        assert_eq!((r.mode, r.rolled), (Mode::Pressure, None));
        // it shuts after 1.5 s, at the braking point: the attack is on
        let mut r = pressing(&c);
        tick(&mut r, &c, &me, &[ahead], &closing_road(before_corner(Side::Right), 6, 8.0, 1.0), &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Right));
    }

    #[test]
    fn a_car_in_the_way_is_passed_on_the_side_that_lasts_longest() {
        let c = Character::default();
        // closing at 10 m/s on a car 12 m ahead in our lane: a must-pass. Both sides have room now; the right lasts 0.5 s,
        // the left 1.5 s
        let me = car(0, 100, 0.0, 40.0);
        let slow = car(1, 112, 0.0, 30.0);
        let mut room = road(1000).room;
        for (k, w) in room.iter_mut().enumerate() {
            *w = (if k < 6 { 8.0 } else { 1.0 }, if k < 2 { 8.0 } else { 1.0 });
        }
        let mut r = fresh(&c);
        (r.mode, r.target) = (Mode::Pressure, Some(1));
        tick(&mut r, &c, &me, &[slow], &Road { room, ..road(1000) }, &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Left));
        // neither side lasts half of `ROOM_LAST`: no pass is started, the keeper holds the car back instead
        let mut room = road(1000).room;
        for (k, w) in room.iter_mut().enumerate() {
            *w = if k < 2 { (8.0, 8.0) } else { (1.0, 1.0) };
        }
        let mut r = fresh(&c);
        (r.mode, r.target) = (Mode::Pressure, Some(1));
        tick(&mut r, &c, &me, &[slow], &Road { room, ..road(1000) }, &mut 1);
        assert_eq!((r.mode, r.tally.attacks), (Mode::Pressure, 0));
        assert!(r.plan.pedal_cap < 1.0);
    }

    #[test]
    fn a_driver_does_not_choose_to_attack_at_low_speed_or_from_far_back() {
        let c = keen();
        // 10 m/s: the start pack
        let mut r = pressing(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 10.0), &[car(1, 108, 0.0, 10.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Pressure);
        // 20 m back (15.6 m bumper to bumper) at equal speed: more than an attack makes up
        let mut r = pressing(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 40.0), &[car(1, 120, 0.0, 40.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.rolled), (Mode::Pressure, None));
    }

    #[test]
    fn an_attack_aborts_when_the_side_shuts() {
        let c = keen();
        let (me, ahead) = (car(0, 100, 0.0, 40.0), car(1, 110, 0.0, 40.0));
        let attack = || {
            let mut r = pressing(&c);
            tick(&mut r, &c, &me, &[ahead], &before_corner(Side::Right), &mut 1);
            assert_eq!(r.mode, Mode::Attack);
            r
        };
        // the road narrows on the inside: across to the outside, without the corner's late braking, still pushing
        let mut r = attack();
        tick(&mut r, &c, &me, &[ahead], &Road { wr: 2.0, ..before_corner(Side::Right) }, &mut 1);
        assert_eq!((r.mode, r.side, r.tally.aborts, r.plan.brake_bias), (Mode::Attack, Side::Left, 0, 0.0));
        assert!((r.plan.lane_target + sep(1.0)).abs() < 1e-5 && (r.plan.pace - pushed()).abs() < 1e-5);
        // then that side shuts too, and there is no going straight back: given up
        tick(&mut r, &c, &me, &[ahead], &Road { wl: 2.0, ..before_corner(Side::Right) }, &mut 1);
        assert_eq!((r.mode, r.tally.aborts, r.gave_up), (Mode::Pressure, 1, Some(GaveUp::SideClosed)));
        assert!(r.cooldown > 0.0);
        // and no new attack while the driver cools down, whatever the dice
        r.rolled = None;
        tick(&mut r, &c, &me, &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.attacks), (Mode::Pressure, 1));
        // a third car in the lane beside the target, and no road on the other side
        let mut r = attack();
        tick(&mut r, &c, &me, &[ahead, Traffic { lane: sep(1.0), ..car(2, 105, sep(1.0), 40.0) }], &Road { wl: 2.0, ..before_corner(Side::Right) }, &mut 1);
        assert_eq!((r.mode, r.tally.aborts), (Mode::Pressure, 1));
        // a lane that is short of the driver's margin but still a car wide keeps the attack on
        let mut r = attack();
        tick(&mut r, &c, &me, &[ahead], &Road { wr: 3.67, ..before_corner(Side::Right) }, &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Right));
        assert!(2.32 < sep(1.0) && (r.plan.lane_target - 2.32).abs() < 1e-5, "the lane the road leaves: {}", r.plan.lane_target);
    }

    #[test]
    fn an_attacker_not_alongside_at_turn_in_gives_the_corner_up() {
        let c = keen();
        let ahead = car(1, 110, 0.0, 40.0);
        let in_corner = Road { section: 7, bend: Some(Side::Right), corner: None, ..road(1000) };
        let attack = |me: &Traffic| {
            let mut r = pressing(&c);
            tick(&mut r, &c, &car(0, 100, 0.0, 40.0), &[ahead], &before_corner(Side::Right), &mut 1);
            // closing up beside the target, still before the corner
            tick(&mut r, &c, me, &[ahead], &before_corner(Side::Right), &mut 1);
            r
        };
        // still a length behind when the corner starts
        let me = car(0, 100, 2.6, 40.0);
        let mut r = attack(&me);
        assert_eq!(r.mode, Mode::Attack);
        tick(&mut r, &c, &me, &[ahead], &in_corner, &mut 1);
        assert_eq!((r.mode, r.tally.aborts), (Mode::Pressure, 1));
        // 4 m behind: a tenth of the car alongside, less than the quarter it needs: lift until the target is clear
        let me = car(0, 106, 2.6, 40.0);
        let mut r = attack(&me);
        assert_eq!(r.mode, Mode::SideBySide);
        tick(&mut r, &c, &me, &[ahead], &in_corner, &mut 1);
        assert_eq!((r.mode, r.tally.aborts, r.plan.pedal_cap), (Mode::SideBySide, 1, 0.0));
        assert_eq!((r.plan.brake_bias, r.plan.pace), (0.0, 1.0), "no late braking or push while backing out");
        tick(&mut r, &c, &car(0, 105, 2.6, 38.0), &[ahead], &in_corner, &mut 1);
        assert_eq!(r.mode, Mode::SideBySide, "5 m back: still lifting");
        tick(&mut r, &c, &car(0, 103, 2.6, 38.0), &[ahead], &in_corner, &mut 1);
        assert_eq!((r.mode, r.tally.aborts), (Mode::Pressure, 1), "a length and 2 m back: dropped out, counted once");
        // 2 m behind: more than half the car alongside: the corner is fought out, with the push
        let me = car(0, 108, 2.6, 40.0);
        let mut r = attack(&me);
        tick(&mut r, &c, &me, &[ahead], &in_corner, &mut 1);
        assert_eq!((r.mode, r.tally.aborts, r.plan.pedal_cap), (Mode::SideBySide, 0, 1.0));
        assert!((r.plan.pace - pushed()).abs() < 1e-5 && r.plan.brake_bias == 0.0, "the push stays through the corner, the late braking ends at turn-in");
    }

    #[test]
    fn a_pass_completes_a_length_clear_and_is_counted() {
        let c = keen();
        let ahead = car(1, 110, 0.0, 40.0);
        let mut r = pressing(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 40.0), &[ahead], &before_corner(Side::Right), &mut 1);
        // alongside, then a nose ahead: the lane is held
        tick(&mut r, &c, &car(0, 109, 2.6, 42.0), &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::SideBySide);
        let hold = r.plan.lane_target;
        tick(&mut r, &c, &car(0, 115, 2.6, 42.0), &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.passes, r.plan.lane_target), (Mode::SideBySide, 0, hold), "5 m ahead: not clear yet");
        // a car length and 2 m clear: the pass is made, back to the line
        tick(&mut r, &c, &car(0, 117, 2.6, 42.0), &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally, r.target), (Mode::Cruise, Tally { attacks: 1, passes: 1, ..Tally::default() }, None));
        assert_eq!(r.plan.lane_target, 0.0);
    }

    #[test]
    fn side_by_side_keeps_a_cars_width_and_lifts_when_squeezed() {
        let c = Character::default();
        let (a, b) = (car(0, 100, -0.5, 40.0), car(1, 100, 0.5, 40.0));
        let (mut ra, mut rb) = (fresh(&c), fresh(&c));
        tick(&mut ra, &c, &a, &[b], &road(1000), &mut 1);
        tick(&mut rb, &c, &b, &[a], &road(1000), &mut 1);
        assert_eq!((ra.mode, rb.mode), (Mode::SideBySide, Mode::SideBySide));
        // each plans a lane the car's width and a calm driver's margin from where the other is: both move apart
        assert!((ra.plan.lane_target - (0.5 - sep(0.0))).abs() < 1e-5 && (rb.plan.lane_target - (sep(0.0) - 0.5)).abs() < 1e-5, "{} {}", ra.plan.lane_target, rb.plan.lane_target);
        assert_eq!((ra.plan.pedal_cap, rb.plan.pedal_cap), (1.0, 1.0));
        // the most aggressive driver leaves half the margin, never less than the car's width
        let mut keen_a = fresh(&keen());
        tick(&mut keen_a, &keen(), &a, &[b], &road(1000), &mut 1);
        assert!((keen_a.plan.lane_target - (0.5 - sep(1.0))).abs() < 1e-5 && sep(1.0) >= 2.1);
        // the road ends 1.5 m to the left: no lane with the margin between its edge and the car beside: stay on the road.
        // The bodies are 1 m from centre to centre: level cars both hold their ground (phase 7)
        let narrow = Road { wl: 1.5, ..road(1000) };
        let mut ra = fresh(&c);
        tick(&mut ra, &c, &a, &[b], &narrow, &mut 1);
        assert!((ra.plan.lane_target + 0.15).abs() < 1e-5, "lane {}", ra.plan.lane_target);
        assert_eq!(ra.plan.pedal_cap, 1.0, "level: holds");
        let mut rb = fresh(&c);
        tick(&mut rb, &c, &b, &[a], &Road { wr: 1.5, ..road(1000) }, &mut 1);
        assert_eq!(rb.plan.pedal_cap, 1.0, "level, the other one: holds too");
        // squeezed by a car beside (2.1 m centre to centre, the bodies just apart): less than `SQUEEZE_AHEAD` behind it
        // a car holds, clearly behind it lifts
        let beside = |node: usize| car(1, node, 1.6, 40.0);
        let mut ra = fresh(&c);
        tick(&mut ra, &c, &a, &[beside(102)], &narrow, &mut 1);
        assert_eq!(ra.plan.pedal_cap, 1.0, "2 m behind: holds");
        let mut ra = fresh(&c);
        tick(&mut ra, &c, &a, &[beside(103)], &narrow, &mut 1);
        assert_eq!(ra.plan.pedal_cap, 0.0, "3 m behind: lifts");
        let mut ra = fresh(&c);
        tick(&mut ra, &c, &a, &[car(1, 102, 0.5, 40.0)], &narrow, &mut 1);
        assert!(ra.plan.pedal_cap <= 0.0, "the bodies overlap: the keeper brakes");
        // squeezed, but with air between the bodies (the other car is moving over): no lift
        let mut ra = fresh(&c);
        tick(&mut ra, &c, &a, &[car(1, 102, 2.0, 40.0)], &narrow, &mut 1);
        assert_eq!(ra.plan.pedal_cap, 1.0);
        // the other car pulls clear: back to the line
        for _ in 0..40 {
            tick(&mut ra, &c, &a, &[car(1, 140, 0.5, 45.0)], &road(1000), &mut 1);
        }
        assert_eq!((ra.mode, ra.plan.lane_target), (Mode::Cruise, 0.0));
    }

    #[test]
    fn a_passed_car_switches_back_once_on_the_other_side_without_the_dice() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 40.0);
        let other = |node: usize| Traffic { lane: -2.6, ..car(1, node, -2.6, 45.0) };
        // a car beside on the left draws ahead: a nose ahead it is not past yet, a length and 2 m ahead it is
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[other(100)], &road(1000), &mut 1);
        assert_eq!(r.mode, Mode::SideBySide);
        tick(&mut r, &c, &me, &[other(105)], &road(1000), &mut 1);
        assert!(r.switchback.is_none(), "5 m ahead: not past");
        tick(&mut r, &c, &me, &[other(108)], &road(1000), &mut 1);
        assert_eq!(r.switchback.map(|sw| (sw.slot, sw.side)), Some((1, Side::Right)));
        // it pulls away, yet it is pressed; before a left corner (whose inside the dice would take) the attack goes
        // down the right, at once
        for _ in 0..30 {
            tick(&mut r, &c, &me, &[other(108)], &road(1000), &mut 1);
        }
        assert_eq!((r.mode, r.target), (Mode::Pressure, Some(1)));
        tick(&mut r, &c, &me, &[other(108)], &before_corner(Side::Left), &mut 1);
        assert_eq!((r.mode, r.side, r.tally.attacks, r.tally.switchbacks), (Mode::Attack, Side::Right, 1, 1));
        assert!(r.switchback.is_none(), "one switchback per pass");
        // too late: the corner comes after `SWITCHBACK_TIME`
        let mut r = fresh(&c);
        for node in [100, 108] {
            tick(&mut r, &c, &me, &[other(node)], &road(1000), &mut 1);
        }
        for _ in 0..(SWITCHBACK_TIME.get() / 0.02) as usize + 2 {
            tick(&mut r, &c, &me, &[other(108)], &road(1000), &mut 1);
        }
        assert!(r.switchback.is_none());
        // a car that drops back from beside us has not passed
        let mut r = fresh(&c);
        for node in [100, 92] {
            tick(&mut r, &c, &me, &[other(node)], &road(1000), &mut 1);
        }
        assert!(r.switchback.is_none());
    }

    #[test]
    fn a_fast_closer_is_defended_against_by_every_driver() {
        let calm = Character { defence: 0.0, ..Character::default() };
        let me = car(0, 200, 0.0, 40.0);
        // 10 m behind and 6 m/s faster, 2 s before the braking point: covered in about `DEFEND_FLOOR` of the rolls
        let moves: u32 = (1..=500u32)
            .map(|seed| {
                let (mut r, mut rng) = (fresh(&calm), seed);
                tick(&mut r, &calm, &me, &[car(1, 190, 0.0, 46.0)], &corner_in(80.0, Side::Right), &mut rng);
                r.tally.defends
            })
            .sum();
        let want = DEFEND_FLOOR.get() * 500.0;
        assert!((moves as f32 - want).abs() < 40.0, "{moves} moves in 500");
        // at our speed it is not
        let mut r = fresh(&calm);
        tick(&mut r, &calm, &me, &[car(1, 190, 0.0, 40.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(r.tally.defends, 0);
        // out of range now (the range at 40 m/s is 24 m), but in range by the braking point when it closes fast
        let c = wall();
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[car(1, 160, 0.0, 50.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.defends), (Mode::Defend, 1));
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[car(1, 160, 0.0, 41.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(r.tally.defends, 0);
    }

    #[test]
    fn the_lane_is_clamped_to_the_road() {
        let c = keen();
        // passing a slow car that sits 4 m right of the line, the road 5 m wide on its left: the lane beside it would be
        // left of the car, on the road; with less road it is not, and there is no side
        let me = Traffic { lane: 4.0, ..car(0, 100, 4.0, 40.0) };
        let slow = car(1, 130, 4.0, 20.0);
        let mut r = fresh(&c);
        for _ in 0..2 {
            tick(&mut r, &c, &me, &[slow], &Road { wl: 5.0, ..road(1000) }, &mut 1);
        }
        assert_eq!(r.mode, Mode::Attack);
        assert!((r.plan.lane_target - (4.0 - sep(1.0))).abs() < 1e-5);
        let mut r = fresh(&c);
        for _ in 0..2 {
            tick(&mut r, &c, &me, &[slow], &Road { wl: -1.0, wr: 6.0, ..road(1000) }, &mut 1);
        }
        assert_eq!(r.mode, Mode::Pressure, "no room on either side");
        // a lane target never leaves the road: 1.35 m (half the car and the edge margin) inside its edges
        let p = r.plan.lane_target;
        assert!((1.0 + 1.35 - 1e-5..=6.0 - 1.35 + 1e-5).contains(&p), "lane {p}");
    }

    #[test]
    fn the_gap_keeper_lifts_and_brakes_behind_a_car_in_the_lane() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 40.0);
        let cap = |other: Traffic| {
            let mut r = fresh(&c);
            tick(&mut r, &c, &me, &[other], &road(1000), &mut 1);
            r.plan.pedal_cap
        };
        // the following gap at 40 m/s is 0.30 s = 12 m. 20 m of clear road at our speed: free
        assert_eq!(cap(car(1, 124, 0.0, 40.0)), 1.0);
        // 6 m at our speed: half throttle
        assert!((cap(car(1, 110, 0.4, 40.0)) - (10.0 - 4.4) / 12.0).abs() < 1e-5);
        // 3.6 m behind a car 10 m/s slower: brake
        assert!(cap(car(1, 108, 0.0, 30.0)) < -0.5);
        // the same car a lane away (its side 0.9 m from ours): free
        assert_eq!(cap(car(1, 108, 3.0, 30.0)), 1.0);
        // a car beside us, its tail ahead of our nose, 1.5 m to the side: the limiter's business, no braking; right in
        // front of us (0.5 m to the side) it is a car we are running into
        assert_eq!(cap(car(1, 103, 1.5, 40.0)), 1.0);
        assert!(cap(car(1, 103, 0.5, 40.0)) < 0.0);
        // a car behind does not hold us
        assert_eq!(cap(car(1, 92, 0.0, 50.0)), 1.0);
        // at walking pace a car is never held to a standstill: it nudges past a car that stands in its way
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 3.0), &[car(1, 105, 0.0, 0.0)], &road(1000), &mut 1);
        assert_eq!(r.plan.pedal_cap, CREEP_PEDAL);
        // 15 m ahead, lanes are compared, not where the cars happen to be: a car steering to a lane 3 m from ours is not in
        // our way though it is right ahead of us now, and one steering to our lane is, though it is 2 m to the side now
        let on = |lane: f32, offset: f32| Traffic { lane, ..car(1, 115, offset, 34.0) };
        assert_eq!(cap(on(3.0, 0.5)), 1.0);
        assert!(cap(on(0.0, 2.4)) < 1.0);
        // a car far from the lane it steers to (a human's lane is never written) is taken where it is
        assert_eq!(cap(on(0.0, 5.0)), 1.0);
    }

    #[test]
    fn an_upset_car_drops_its_racecraft() {
        let c = keen();
        let (me, ahead) = (car(0, 100, 0.0, 40.0), car(1, 110, 0.0, 40.0));
        let mut r = pressing(&c);
        tick(&mut r, &c, &me, &[ahead], &before_corner(Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Attack);
        tick(&mut r, &c, &me, &[ahead], &Road { upset: true, ..before_corner(Side::Right) }, &mut 1);
        assert_eq!((r.mode, r.target, r.tally.aborts), (Mode::Cruise, None, 1));
        assert_eq!(r.plan, Plan { lane_target: 0.0, pace: 1.0, brake_bias: 0.0, pedal_cap: 1.0 });
    }

    #[test]
    fn drive_is_the_aggression_above_the_floor() {
        assert_eq!(Character::default().drive(), 0.0);
        assert_eq!(keen().drive(), 1.0);
        assert!((Character { aggression: 0.75, ..Character::default() }.drive() - 0.5).abs() < 1e-6);
        assert_eq!(Character { aggression: 0.2, ..Character::default() }.drive(), 0.0);
    }

    /// A scripted chase: a car follows another round a ring, the gap breathing, a corner coming up every 400 nodes.
    fn chase(seed: u32) -> (Vec<Mode>, Tally) {
        let c = Character { aggression: 0.8, defence: 0.6, ..Character::default() };
        let mut r = fresh(&c);
        let mut rng = seed;
        let mut modes = Vec::new();
        for k in 0..6000usize {
            let node = k * 4 / 5;
            let gap = 6 + (k / 150) % 9;
            let me = car(0, node % 2000, 0.0, 40.0);
            let ahead = car(1, (node + gap) % 2000, ((k / 700) % 3) as f32 - 1.0, 40.0);
            // and a car behind, breathing on another rhythm
            let behind = car(2, (node + 2000 - 8 - (k / 230) % 7) % 2000, 1.0, 40.0);
            let field = [ahead, behind];
            let to_corner = 400 - node % 400;
            let rd = Road { corner: (to_corner > 150).then_some(Approach { id: node / 400, brake_in: (to_corner - 150) as f32, speed: 25.0, inside: if (node / 400) % 2 == 0 { Side::Right } else { Side::Left } }), section: node / 400 + usize::from(to_corner <= 150) * 1000, bend: (to_corner <= 100).then_some(Side::Right), ..road(2000) };
            let seen = Perception::build(&me, &field, &straight(2000), 2000.0);
            r.update(&c, &me, &field, &rd, seen, &mut rng, 0.02);
            if modes.last() != Some(&r.mode) {
                modes.push(r.mode);
            }
        }
        (modes, r.tally)
    }

    /// Phase 6: a bold driver takes an alternative route more often than a shy one; nobody beside another car or
    /// letting a lapping car through does.
    #[test]
    fn bold_drivers_take_a_route_more_often_and_nobody_side_by_side_does() {
        let taken = |c: &Character, mode: Mode| {
            let r = Racecraft { mode, ..fresh(c) };
            let mut rng = 7u32;
            (0..2000).filter(|_| r.takes_route(c, &mut rng)).count() as f32 / 2000.0
        };
        let bold = Character { aggression: 1.0, eagerness: 1.0, ..Character::default() };
        let shy = Character { aggression: AGGRESSION_FLOOR.get(), eagerness: 0.0, ..Character::default() };
        assert!((taken(&bold, Mode::Cruise) - ROUTE_BOLD.get()).abs() < 0.03, "{}", taken(&bold, Mode::Cruise));
        assert!((taken(&shy, Mode::Pressure) - ROUTE_SHY.get()).abs() < 0.03, "{}", taken(&shy, Mode::Pressure));
        assert_eq!((taken(&bold, Mode::SideBySide), taken(&bold, Mode::Yield)), (0.0, 0.0));
    }

    #[test]
    fn the_same_seed_gives_the_same_mode_sequence() {
        let (modes, tally) = chase(12345);
        assert_eq!((modes.clone(), tally), chase(12345));
        assert!(modes.contains(&Mode::Pressure) && modes.contains(&Mode::Attack) && modes.contains(&Mode::Defend), "the chase must exercise the modes: {modes:?}");
        assert!(tally.attacks > 0 && tally.defends > 0 && tally.held + tally.beaten > 0, "{tally:?}");
        // other dice, another race (not a law, but these two seeds differ)
        assert_ne!(chase(12345), chase(777));
    }

    /// `corners` corner approaches in a row (one tick each, the braking point 1 s ahead at 40 m/s), a car on the tail
    /// or not: the mistakes the driver makes.
    fn approaches(c: &Character, chased: bool, corners: usize, seed: u32) -> u32 {
        let mut r = fresh(c);
        let mut rng = seed;
        let me = car(0, 100, 0.0, 40.0);
        let tail = [car(1, 95, 0.0, 40.0)];
        if chased {
            r.chased = CHASE_BUILD.get();
        }
        for id in 0..corners {
            let rd = Road { corner: Some(Approach { id, brake_in: 40.0, speed: 25.0, inside: Side::Right }), ..road(1000) };
            r.slip = None;
            tick(&mut r, c, &me, if chased { &tail } else { &[] }, &rd, &mut rng);
            assert_eq!(r.slip_rolled, Some(id), "one roll per corner");
        }
        r.tally.slips.iter().sum()
    }

    #[test]
    fn a_steady_driver_makes_no_mistakes_and_pressure_makes_a_nervous_one_err() {
        let perfect = Character { consistency: 1.0, composure: 1.0, ..Character::default() };
        assert_eq!(approaches(&perfect, false, 400, 1), 0);
        assert_eq!(approaches(&perfect, true, 400, 1), 0, "full composure: pressure changes nothing");
        // a nervous driver: 1.5 % a corner alone, about 13.5 % with a car on its tail
        let nervous = Character { consistency: 0.5, composure: 0.0, ..Character::default() };
        let (alone, chased) = (approaches(&nervous, false, 400, 1), approaches(&nervous, true, 400, 1));
        assert!(alone < 20 && chased > 30 && chased > 4 * alone.max(1), "alone {alone}, chased {chased}");
    }

    #[test]
    fn the_pressure_builds_with_a_car_on_the_tail_and_ebbs_without() {
        let c = Character::default();
        let mut r = fresh(&c);
        let me = car(0, 100, 0.0, 40.0);
        for _ in 0..75 {
            tick(&mut r, &c, &me, &[car(1, 95, 0.0, 40.0)], &road(1000), &mut 1);
        }
        assert!((r.pressure() - 1.5 / CHASE_BUILD.get()).abs() < 1e-3, "{}", r.pressure());
        // a car far back, or a lap up, is no pressure
        for _ in 0..75 {
            tick(&mut r, &c, &me, &[car(1, 60, 0.0, 40.0)], &road(1000), &mut 1);
        }
        assert!(r.pressure() < 1e-3);
        let lapper = Traffic { race_m: 2000.0, ..car(1, 95, 0.0, 40.0) };
        tick(&mut r, &c, &me, &[lapper], &road(1000), &mut 1);
        assert!(r.pressure() < 1e-3);
    }

    /// A state with a mistake of `kind` for corner 7 (inside on the right) on its way.
    fn slipping(c: &Character, kind: Slip) -> Racecraft {
        let mut r = fresh(c);
        r.slip = Some(Mistake { kind, corner: 7, outside: Side::Left, in_corner: false, t: 0.0, wide_t: None });
        r.slip_rolled = Some(7);
        r
    }

    #[test]
    fn each_mistake_shapes_the_plan_for_its_corner_only() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 40.0);
        let in_bend = Road { section: 7, bend: Some(Side::Right), ..road(1000) };
        let out = Road { section: 8, ..road(1000) };
        // early brake: the window opens sooner (a negative bias, at the corner's speed) until turn-in, and in that time
        // ahead of the real braking point the car dabs the brake
        let mut r = slipping(&c, Slip::EarlyBrake);
        tick(&mut r, &c, &me, &[], &corner_in(60.0, Side::Right), &mut 1);
        assert!((r.plan.brake_bias + MISTAKE_EARLY.get() * 25.0).abs() < 1e-4, "{}", r.plan.brake_bias);
        assert_eq!(r.plan.pedal_cap, 1.0, "60 m before the braking point: not yet");
        tick(&mut r, &c, &me, &[], &corner_in(5.0, Side::Right), &mut 1);
        assert_eq!(r.plan.pedal_cap, -MISTAKE_DAB.get());
        tick(&mut r, &c, &me, &[], &in_bend, &mut 1);
        assert_eq!((r.slip(), r.plan.brake_bias), (None, 0.0));
        // a slow corner: the pace drops to the corner's exit
        let mut r = slipping(&c, Slip::Slow);
        tick(&mut r, &c, &me, &[], &in_bend, &mut 1);
        assert!((r.plan.pace - MISTAKE_SLOW.get()).abs() < 1e-5);
        tick(&mut r, &c, &me, &[], &out, &mut 1);
        assert_eq!(r.slip(), None);
        assert!((r.plan.pace - 1.0).abs() < 1e-5);
        // running wide: nothing until the exit, then the lane goes to the corner's outside for `MISTAKE_WIDE_TIME`
        let mut r = slipping(&c, Slip::Wide);
        tick(&mut r, &c, &me, &[], &in_bend, &mut 1);
        assert_eq!(r.plan.lane_target, 0.0);
        tick(&mut r, &c, &me, &[], &out, &mut 1);
        assert!((r.plan.lane_target + MISTAKE_WIDE.get()).abs() < 1e-5, "{}", r.plan.lane_target);
        for _ in 0..((MISTAKE_WIDE_TIME.get() / 0.02) as usize + 1) {
            tick(&mut r, &c, &me, &[], &out, &mut 1);
        }
        assert_eq!((r.slip(), r.plan.lane_target), (None, 0.0));
        // running wide stays on the road and clear of a car beside
        let mut r = slipping(&c, Slip::Wide);
        tick(&mut r, &c, &me, &[], &in_bend, &mut 1);
        tick(&mut r, &c, &me, &[car(1, 100, -3.5, 40.0)], &Road { wl: 1.0, ..out }, &mut 1);
        assert!(r.plan.lane_target >= -1.0 + 1.05 + EDGE_MARGIN.get() - 1e-4, "{}", r.plan.lane_target);
    }

    /// #590: running wide ends, the lane back on the line, when the next bend starts or a braking point comes nearer than
    /// the way back.
    #[test]
    fn running_wide_ends_before_the_next_bend() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 40.0);
        let in_bend = Road { section: 7, bend: Some(Side::Right), ..road(1000) };
        let out = Road { section: 8, ..road(1000) };
        let wide = || {
            let mut r = slipping(&c, Slip::Wide);
            tick(&mut r, &c, &me, &[], &in_bend, &mut 1);
            tick(&mut r, &c, &me, &[], &out, &mut 1);
            assert!((r.plan.lane_target + MISTAKE_WIDE.get()).abs() < 1e-5, "{}", r.plan.lane_target);
            r
        };
        let mut r = wide();
        tick(&mut r, &c, &me, &[], &Road { section: 9, bend: Some(Side::Left), ..out }, &mut 1);
        assert_eq!((r.slip(), r.plan.lane_target), (None, 0.0), "the next bend");
        // at 40 m/s the way back is `MISTAKE_WIDE / LANE_RATE + MISTAKE_WIDE_ROOM` seconds
        let back = (MISTAKE_WIDE.get() / LANE_RATE.get() + MISTAKE_WIDE_ROOM.get()) * 40.0;
        let next = |brake_in: f32| Road { corner: Some(Approach { id: 9, brake_in, speed: 25.0, inside: Side::Left }), ..out };
        let mut r = wide();
        tick(&mut r, &c, &me, &[], &next(back + 10.0), &mut 1);
        assert_eq!(r.slip(), Some(Slip::Wide), "the braking point far enough");
        tick(&mut r, &c, &me, &[], &next(back - 10.0), &mut 1);
        assert_eq!((r.slip(), r.plan.lane_target), (None, 0.0), "the braking point too near");
    }

    /// #590: a car well to the side of ours is not in the way: no attack by choice on it, and the lane beyond it is our
    /// own, never one towards it [O: Olympos node 2586].
    #[test]
    fn a_car_out_of_the_way_is_driven_by_not_attacked() {
        let c = keen();
        let me = car(0, 100, 0.0, 40.0);
        let off = car(1, 120, 7.0, 30.0);
        let mut r = pressing(&c);
        for _ in 0..50 {
            tick(&mut r, &c, &me, &[off], &before_corner(Side::Left), &mut 1);
        }
        assert_eq!((r.mode, r.tally.attacks), (Mode::Pressure, 0));
        let rd = road(1000);
        assert_eq!(Racecraft::beside(&me, &off, &rd, Side::Left, 1.0).0, 0.0);
        // the other side, and a car in the way, as before: the lane beside it, on the road
        let hi = rd.wr - me.width * 0.5 - EDGE_MARGIN.get();
        assert!((Racecraft::beside(&me, &off, &rd, Side::Right, 1.0).0 - hi).abs() < 1e-5);
        let ahead = Traffic { lane: 0.5, ..car(1, 120, 0.5, 30.0) };
        assert!((Racecraft::beside(&me, &ahead, &rd, Side::Left, 1.0).0 - (0.5 - sep(1.0))).abs() < 1e-5);
    }

    #[test]
    fn no_mistake_at_the_start_and_none_left_when_upset() {
        let nervous = Character { consistency: 0.0, composure: 0.0, ..Character::default() };
        let mut r = Racecraft::new(&nervous);
        let mut rng = 1;
        for id in 0..200 {
            let rd = Road { corner: Some(Approach { id, brake_in: 400.0, speed: 25.0, inside: Side::Right }), ..road(1000) };
            tick(&mut r, &nervous, &car(0, 100, 0.0, 40.0), &[], &rd, &mut rng);
        }
        assert!(r.launching() && r.slip_rolled.is_none() && r.tally.slips == [0; SLIPS]);
        let mut r = slipping(&nervous, Slip::Slow);
        tick(&mut r, &nervous, &car(0, 100, 0.0, 40.0), &[], &Road { upset: true, ..road(1000) }, &mut 1);
        assert_eq!(r.slip(), None);
    }

    /// The road with a corner whose braking point is `brake_in` m ahead, its inside on `inside` (section 7).
    fn corner_in(brake_in: f32, inside: Side) -> Road {
        Road { corner: Some(Approach { id: 7, brake_in, speed: 25.0, inside }), ..road(1000) }
    }

    /// A driver who always defends.
    fn wall() -> Character {
        Character { defence: 1.0, ..Character::default() }
    }

    #[test]
    fn the_start_keeps_the_grid_column_to_the_first_braking_point() {
        let c = Character::default();
        let mut r = Racecraft::new(&c);
        assert!(r.launching());
        // an odd grid slot: the right-hand column, `LAUNCH_HALF` right of the line, wherever the grid lies; at GO the lane
        // is where the car stands (its lane, here on the line), the column once it has driven `LAUNCH_SWERVE`'s way over
        tick(&mut r, &c, &car(1, 100, -9.0, 0.0), &[], &road(1000), &mut 1);
        assert_eq!((r.mode, r.plan.lane_target), (Mode::Cruise, 0.0));
        tick(&mut r, &c, &car(1, 150, -5.0, 30.0), &[], &corner_in(60.0, Side::Left), &mut 1);
        assert!(r.launching() && r.plan.lane_target == LAUNCH_HALF.get());
        // an even one: the left-hand column
        let mut l = Racecraft::new(&c);
        tick(&mut l, &c, &car(2, 100, -9.0, 0.0), &[], &road(1000), &mut 1);
        tick(&mut l, &c, &car(2, 150, -9.0, 30.0), &[], &road(1000), &mut 1);
        assert_eq!(l.plan.lane_target, -LAUNCH_HALF.get());
        // at the first braking point the start is over: back to the line
        tick(&mut r, &c, &car(1, 200, 1.8, 40.0), &[], &corner_in(0.0, Side::Left), &mut 1);
        assert!(!r.launching());
        assert_eq!(r.plan.lane_target, 0.0);
        // and it is over after `LAUNCH_MAX` on a long straight
        let mut r = Racecraft::new(&c);
        for _ in 0..(LAUNCH_MAX.get() / 0.02) as usize + 2 {
            tick(&mut r, &c, &car(1, 100, 1.8, 40.0), &[], &road(1000), &mut 1);
        }
        assert!(!r.launching());
        // a car put back on the track does not start again; one that never started does
        assert!(!r.respawned(&c).launching());
        assert!(Racecraft::new(&c).respawned(&c).launching());
    }

    #[test]
    fn with_a_turn_1_the_columns_run_two_abreast_to_its_apex() {
        // #613: a right-hander from 300 to 500 m, apex at 400
        let c = Character::default();
        let t1 = FirstCorner { turn_in: 300.0, apex: 400.0, exit: 500.0, inside: Side::Right, radius: 100.0, inside_radius: 80.0, outside_radius: 100.0 };
        let grid = Road { first: Some(t1), ..road(1000) };
        let inner = 8.0 - 2.1 * 0.5 - EDGE_MARGIN.get() - COVER_ROOM.get();
        // an odd slot (the right-hand column) is the inside one: it goes for the inside edge, at a pace below the base
        let mut r = Racecraft::new(&c);
        tick(&mut r, &c, &car(1, 100, 1.8, 0.0), &[], &grid, &mut 1);
        assert_eq!(r.start_run(), Some(StartRun { inside: true }));
        // (on its way from its grid place to `LAUNCH_MERGE` of the way to the turn-in, 120 m)
        tick(&mut r, &c, &car(1, 110, 1.8, 20.0), &[], &road(1000), &mut 1);
        assert!(r.plan.lane_target > 0.0 && r.plan.lane_target < 0.1 * inner, "merging {}", r.plan.lane_target);
        tick(&mut r, &c, &car(1, 230, 1.8, 20.0), &[], &road(1000), &mut 1);
        assert!((r.plan.lane_target - inner).abs() < 1e-4, "inside lane {}", r.plan.lane_target);
        assert!(r.plan.pace < c.pace_factor() * LAUNCH_PACE.get());
        // an even slot runs a lane outside it, nearer the line: slowed less
        let mut l = Racecraft::new(&c);
        tick(&mut l, &c, &car(2, 100, -1.8, 0.0), &[], &grid, &mut 1);
        tick(&mut l, &c, &car(2, 110, -1.8, 20.0), &[], &road(1000), &mut 1);
        tick(&mut l, &c, &car(2, 230, -1.8, 20.0), &[], &road(1000), &mut 1);
        assert_eq!(l.start_run(), Some(StartRun { inside: false }));
        assert!((l.plan.lane_target - (inner - LAUNCH_ABREAST.get())).abs() < 1e-4);
        assert!(l.plan.pace > r.plan.pace, "outside {} inside {}", l.plan.pace, r.plan.pace);
        // in the bend the road opening out does not take a lane back in
        tick(&mut r, &c, &car(1, 320, 1.0, 30.0), &[], &Road { wr: 3.0, ..road(1000) }, &mut 1);
        let squeezed = r.plan.lane_target;
        assert!(squeezed < inner);
        tick(&mut r, &c, &car(1, 330, 1.0, 30.0), &[], &road(1000), &mut 1);
        assert_eq!(r.plan.lane_target, squeezed);
        // past the apex back to the line, still in the start; past the exit the start is over
        tick(&mut r, &c, &car(1, 410, 1.0, 30.0), &[], &road(1000), &mut 1);
        assert!(r.launching() && r.plan.lane_target == 0.0);
        tick(&mut r, &c, &car(1, 510, 1.0, 30.0), &[], &road(1000), &mut 1);
        assert!(!r.launching() && r.start_run().is_none());
        // the outside column, taken outside the line where the bend narrows, holds that lane past the apex (no step in
        // at the limit); only the road's outside room squeezes it
        tick(&mut l, &c, &car(2, 320, -1.0, 30.0), &[], &Road { wr: 3.0, ..road(1000) }, &mut 1);
        let held = l.plan.lane_target;
        assert!(held < 0.0, "outside lane {held}");
        tick(&mut l, &c, &car(2, 410, held, 30.0), &[], &road(1000), &mut 1);
        assert!(l.launching() && l.plan.lane_target == held, "past the apex {}", l.plan.lane_target);
        tick(&mut l, &c, &car(2, 420, held, 30.0), &[], &Road { room: [(1.5, 8.0); ROOM_STEPS], ..road(1000) }, &mut 1);
        assert!(l.plan.lane_target > held && l.plan.lane_target <= 0.0, "squeezed {}", l.plan.lane_target);
    }

    #[test]
    fn at_go_a_car_leaves_its_grid_place_straight_and_moves_over_gradually() {
        // #613: a right-hander from 300 m; the inside column's lane is near the right edge, the car stands 5 m left of
        // the line, 1 m outside the road the line knows (4 m to its left)
        let c = Character::default();
        let t1 = FirstCorner { turn_in: 300.0, apex: 400.0, exit: 500.0, inside: Side::Right, radius: 100.0, inside_radius: 80.0, outside_radius: 100.0 };
        let narrow = Road { wl: 4.0, room: [(4.0, 8.0); ROOM_STEPS], ..road(1000) };
        let inner = 8.0 - 2.1 * 0.5 - EDGE_MARGIN.get() - COVER_ROOM.get();
        let at = |r: &mut Racecraft, s: usize| {
            tick(r, &c, &Traffic { lane: -5.0, ..car(1, s, -5.0, 10.0) }, &[], &Road { first: (s == 100).then_some(t1), ..narrow }, &mut 1);
            r.plan.lane_target
        };
        let mut r = Racecraft::new(&c);
        // at GO the lane is where it stands, the road's bound given way
        assert_eq!(at(&mut r, 100), -5.0);
        // then it moves over eased, steadily the same way, and is in its lane by `LAUNCH_SWERVE`'s way (142 m: more
        // than `LAUNCH_MERGE` of the 200 m to the turn-in), before the turn-in
        let lanes: Vec<f32> = [101, 110, 150, 200, 250, 262, 280].iter().map(|&s| at(&mut r, s)).collect();
        assert!(lanes.windows(2).all(|w| w[1] >= w[0]), "{lanes:?}");
        assert!(lanes[0] - -5.0 < 0.01, "no step at GO: {lanes:?}");
        assert!(lanes[3] < inner - 1.0, "still on its way at 200: {lanes:?}");
        assert!((lanes[6] - inner).abs() < 1e-4, "in its lane at 280: {lanes:?}");
    }

    #[test]
    fn in_the_run_to_turn_1_the_keeper_brakes_from_the_braking_point() {
        let c = Character::default();
        let t1 = FirstCorner { turn_in: 300.0, apex: 400.0, exit: 500.0, inside: Side::Right, radius: 100.0, inside_radius: 80.0, outside_radius: 100.0 };
        let mut r = Racecraft::new(&c);
        tick(&mut r, &c, &car(1, 100, 6.0, 0.0), &[], &Road { first: Some(t1), ..road(1000) }, &mut 1);
        // a much slower car right ahead in the lane: before the braking point the start only lifts
        let ahead = Traffic { lane: 6.0, ..car(3, 108, 6.0, 10.0) };
        tick(&mut r, &c, &Traffic { lane: 6.0, ..car(1, 100, 6.0, 30.0) }, &[ahead], &road(1000), &mut 1);
        assert!(r.plan.pedal_cap >= 0.0, "cap {}", r.plan.pedal_cap);
        // from the braking point on it brakes for it
        tick(&mut r, &c, &Traffic { lane: 6.0, ..car(1, 200, 6.0, 30.0) }, &[Traffic { lane: 6.0, ..car(3, 208, 6.0, 10.0) }], &corner_in(0.0, Side::Right), &mut 1);
        assert!(r.launching() && r.plan.pedal_cap < 0.0, "cap {}", r.plan.pedal_cap);
    }

    #[test]
    fn at_the_start_a_car_lifts_but_does_not_brake_for_a_slower_starter() {
        let c = Character::default();
        let me = car(0, 100, 0.0, 20.0);
        // 1.6 m bumper to bumper and 8 m/s slower
        let slow = car(1, 106, 0.0, 12.0);
        let mut r = Racecraft::new(&c);
        tick(&mut r, &c, &me, &[slow], &road(1000), &mut 1);
        assert_eq!(r.plan.pedal_cap, 0.0, "lifts, does not brake");
        // after the start the keeper brakes for it
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[slow], &road(1000), &mut 1);
        assert!(r.plan.pedal_cap < 0.0);
        // about to touch (0.6 m): brakes at the start too
        let mut r = Racecraft::new(&c);
        tick(&mut r, &c, &me, &[car(1, 105, 0.0, 12.0)], &road(1000), &mut 1);
        assert!(r.plan.pedal_cap < 0.0);
        // the start's following gap is short: 4 m behind a car at our speed, 30 m/s, is free (after the start it is not)
        let mut r = Racecraft::new(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 30.0), &[car(1, 108, 0.0, 30.0)], &road(1000), &mut 1);
        assert_eq!(r.plan.pedal_cap, 1.0);
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 100, 0.0, 30.0), &[car(1, 108, 0.0, 30.0)], &road(1000), &mut 1);
        assert!(r.plan.pedal_cap < 1.0);
        // no attack by choice at the start, however keen
        let k = keen();
        let mut r = Racecraft { mode: Mode::Pressure, target: Some(1), pressed: 20.0, ..Racecraft::new(&k) };
        tick(&mut r, &k, &car(0, 100, 0.0, 40.0), &[car(1, 110, 0.0, 40.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.attacks), (Mode::Pressure, 0));
        // nor a pass of a car in the other grid column, however much slower
        let mut r = Racecraft::new(&k);
        let (me, other) = (Traffic { lane: 1.8, ..car(1, 100, 1.8, 20.0) }, Traffic { lane: -1.8, ..car(2, 106, -1.8, 10.0) });
        tick(&mut r, &k, &me, &[other], &road(1000), &mut 1);
        tick(&mut r, &k, &me, &[other], &road(1000), &mut 1);
        assert_eq!((r.tally.attacks, r.plan.lane_target), (0, 1.8));
    }

    #[test]
    fn a_threatened_car_covers_the_inside_before_a_left_and_a_right_corner() {
        let c = wall();
        for inside in [Side::Right, Side::Left] {
            let mut r = fresh(&c);
            // 10 m behind at our speed, 2 s before the braking point
            tick(&mut r, &c, &car(0, 200, 0.0, 40.0), &[car(1, 190, 0.0, 40.0)], &corner_in(80.0, inside), &mut 1);
            assert_eq!((r.mode, r.side, r.threat, r.tally.defends), (Mode::Defend, inside, Some(1), 1));
            // `COVER_ROOM` from the inside edge (8 m of road, half the car and the edge margin)
            let cover = 8.0 - 1.05 - EDGE_MARGIN.get() - COVER_ROOM.get();
            assert!((r.plan.lane_target - inside.sign() * cover).abs() < 1e-5, "lane {}", r.plan.lane_target);
            assert!((r.plan.pace - DEFEND_PACE.get()).abs() < 1e-5);
        }
        // the human's car (not steered: its lane is never written) is defended against just the same
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 200, 0.0, 40.0), &[Traffic { steered: false, ..car(1, 190, 0.0, 40.0) }], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Defend);
    }

    #[test]
    fn no_defending_move_in_the_braking_zone_alongside_by_a_calm_driver_or_against_a_lapped_car() {
        let c = wall();
        let (me, behind) = (car(0, 200, 0.0, 40.0), car(1, 190, 0.0, 40.0));
        let quiet = |r: &Racecraft| (r.mode, r.tally.defends);
        // 0.4 s before the braking point: too late
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[behind], &corner_in(16.0, Side::Right), &mut 1);
        assert_eq!(quiet(&r), (Mode::Cruise, 0));
        // 4 s before it: too early (the move is made later)
        tick(&mut r, &c, &me, &[behind], &corner_in(160.0, Side::Right), &mut 1);
        assert_eq!(quiet(&r), (Mode::Cruise, 0));
        // a car half alongside has that place: side by side, no move
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[car(1, 198, 3.0, 40.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(quiet(&r), (Mode::SideBySide, 0));
        // a driver with no defence rolls and never moves
        let calm = Character { defence: 0.0, ..Character::default() };
        let mut r = fresh(&calm);
        tick(&mut r, &calm, &me, &[behind], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!((quiet(&r), r.defend_rolled), ((Mode::Cruise, 0), Some(7)));
        // a car a lap down is not racing us for the place
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[Traffic { race_m: -1500.0, ..behind }], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(quiet(&r), (Mode::Cruise, 0));
        // already on the inside (the line hugs it): no move needed
        let mut r = fresh(&c);
        tick(&mut r, &c, &Traffic { lane: 6.5, ..car(0, 200, 6.5, 40.0) }, &[behind], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(quiet(&r), (Mode::Cruise, 0));
    }

    #[test]
    fn one_defending_move_per_straight_and_the_next_after_the_corner() {
        let c = wall();
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 200, 0.0, 40.0), &[car(1, 190, 0.0, 40.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Defend);
        let cover = r.plan.lane_target;
        // the attacker goes for the other side: the defender stays where it went (no second move)
        tick(&mut r, &c, &car(0, 205, 0.0, 40.0), &[car(1, 196, -3.0, 41.0)], &corner_in(75.0, Side::Right), &mut 1);
        assert_eq!((r.mode, r.plan.lane_target, r.tally.defends), (Mode::Defend, cover, 1));
        // through the corner, and out of it with the attacker still behind: the block held, back to the line
        tick(&mut r, &c, &car(0, 260, 5.0, 30.0), &[car(1, 252, 3.0, 30.0)], &Road { section: 7, bend: Some(Side::Right), ..road(1000) }, &mut 1);
        assert_eq!(r.mode, Mode::Defend);
        tick(&mut r, &c, &car(0, 300, 0.0, 35.0), &[car(1, 292, 0.0, 35.0)], &Road { section: 8, ..road(1000) }, &mut 1);
        assert_eq!((r.mode, r.tally.held, r.tally.beaten, r.plan.lane_target), (Mode::Cruise, 1, 0, 0.0));
        // the next corner: another move
        let next = Road { corner: Some(Approach { id: 9, brake_in: 80.0, speed: 25.0, inside: Side::Left }), section: 8, ..road(1000) };
        tick(&mut r, &c, &car(0, 310, 0.0, 40.0), &[car(1, 300, 0.0, 40.0)], &next, &mut 1);
        assert_eq!((r.mode, r.side, r.tally.defends), (Mode::Defend, Side::Left, 2));
        // the attacker is ahead at that corner's exit: beaten
        tick(&mut r, &c, &car(0, 380, -5.0, 30.0), &[car(1, 372, -3.0, 30.0)], &Road { section: 9, bend: Some(Side::Left), ..road(1000) }, &mut 1);
        tick(&mut r, &c, &car(0, 420, 0.0, 35.0), &[car(1, 440, 0.0, 37.0)], &Road { section: 10, ..road(1000) }, &mut 1);
        assert_eq!((r.tally.held, r.tally.beaten), (1, 1));
    }

    #[test]
    fn a_cover_lane_the_bend_squeezed_stays_squeezed_to_the_corners_exit() {
        let c = wall();
        let mut r = fresh(&c);
        tick(&mut r, &c, &car(0, 200, 0.0, 40.0), &[car(1, 190, 0.0, 40.0)], &corner_in(80.0, Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Defend);
        let cover = r.plan.lane_target;
        assert!(cover > 2.0, "cover {cover}");
        // in the corner the road leaves room on the inside for a lane of 0.5 m at most
        let bend = Road { section: 7, bend: Some(Side::Right), wr: 0.5 + 1.0 + EDGE_MARGIN.get() + EDGE_MARGIN_BEND.get(), ..road(1000) };
        tick(&mut r, &c, &car(0, 260, 0.5, 40.0), &[car(1, 250, 0.0, 40.0)], &bend, &mut 1);
        assert!((r.plan.lane_target - 0.5).abs() < 0.05, "lane {}", r.plan.lane_target);
        // where the bend opens out, still in its section: no step back to the inside
        tick(&mut r, &c, &car(0, 280, 0.5, 40.0), &[car(1, 270, 0.0, 40.0)], &Road { section: 7, bend: Some(Side::Right), ..road(1000) }, &mut 1);
        assert_eq!(r.mode, Mode::Defend);
        assert!(r.plan.lane_target <= 0.55, "lane {}", r.plan.lane_target);
    }

    #[test]
    fn the_start_leaves_the_grid_column_before_the_first_bend() {
        let c = Character::default();
        let mut r = Racecraft::new(&c);
        // (standing in its column: its lane is where it stands, as `GameAi::drive` puts it)
        tick(&mut r, &c, &Traffic { lane: 1.8, ..car(1, 100, 1.8, 0.0) }, &[], &road(1000), &mut 1);
        assert!(r.launching());
        // 40 m/s, the bend 100 m ahead: more than `LAUNCH_LEAD` away, still in the column
        tick(&mut r, &c, &car(1, 110, 1.8, 40.0), &[], &Road { bend_in: Some(40.0 * LAUNCH_LEAD.get() + 10.0), ..road(1000) }, &mut 1);
        assert!(r.launching() && r.plan.lane_target == LAUNCH_HALF.get());
        // within it: the start is over, back to the line on the straight
        tick(&mut r, &c, &car(1, 120, 1.8, 40.0), &[], &Road { bend_in: Some(40.0 * LAUNCH_LEAD.get() - 10.0), ..road(1000) }, &mut 1);
        assert!(!r.launching());
        assert_eq!(r.plan.lane_target, 0.0);
    }

    #[test]
    fn an_attacker_whose_side_is_covered_switches_once_then_gives_up() {
        let c = keen();
        let me = car(0, 100, 0.0, 40.0);
        let mut r = pressing(&c);
        tick(&mut r, &c, &me, &[car(1, 110, 0.0, 40.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Attack, Side::Right));
        // the car ahead covers the inside: across to the outside
        let ahead = |off: f32| Traffic { lane: off, ..car(1, 110, off, 40.0) };
        tick(&mut r, &c, &me, &[ahead(5.5)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.side, r.tally.aborts), (Mode::Attack, Side::Left, 0));
        // it moves over there as well: given up, covered (no second switch)
        tick(&mut r, &c, &me, &[ahead(-5.5)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.aborts, r.gave_up), (Mode::Pressure, 1, Some(GaveUp::Covered)));
    }

    #[test]
    fn a_car_about_to_be_lapped_keeps_to_the_outside_and_eases_off() {
        let c = Character::default();
        let me = Traffic { race_m: 3000.0, ..car(0, 200, 0.0, 30.0) };
        // the leader a lap (1000 m) up, 15 m behind and faster
        let leader = |node: usize, off: f32| Traffic { race_m: 3800.0 + node as f32, ..car(1, node, off, 40.0) };
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[leader(185, 0.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.side, r.threat), (Mode::Yield, Side::Left, Some(1)));
        assert!((r.plan.lane_target + YIELD_LANE.get()).abs() < 1e-5 && (r.plan.pace - YIELD_PACE.get()).abs() < 1e-5, "lane {} pace {}", r.plan.lane_target, r.plan.pace);
        // alongside: still letting it by
        tick(&mut r, &c, &Traffic { node: 205, s: 205.0, ..me }, &[leader(204, 2.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!(r.mode, Mode::Yield);
        // through, a length and more ahead: counted, back to the line
        tick(&mut r, &c, &Traffic { node: 210, s: 210.0, ..me }, &[leader(218, 2.0)], &before_corner(Side::Right), &mut 1);
        assert_eq!((r.mode, r.tally.yields, r.plan.lane_target), (Mode::Cruise, 1, 0.0));
        // on a straight it keeps to the side away from the lapper
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[Traffic { lane: 2.0, ..leader(185, 2.0) }], &road(1000), &mut 1);
        assert_eq!((r.mode, r.side), (Mode::Yield, Side::Left));
    }

    #[test]
    fn only_a_lapping_car_is_yielded_to_and_a_calm_driver_yields_sooner() {
        // the same lap, just behind across the finish line (nodes 995 and 5 of a 1000 m ring): raced, not let by
        let c = Character::default();
        let mut r = fresh(&c);
        tick(&mut r, &c, &Traffic { race_m: 1005.0, ..car(0, 5, 0.0, 30.0) }, &[Traffic { race_m: 990.0, ..car(1, 990, 0.0, 40.0) }], &road(1000), &mut 1);
        assert_ne!(r.mode, Mode::Yield);
        // a lapper 40 m back: inside a calm driver's range (50 m), outside the keenest one's (25 m)
        let me = Traffic { race_m: 3000.0, ..car(0, 200, 0.0, 30.0) };
        let far = Traffic { race_m: 3960.0, ..car(1, 160, 0.0, 40.0) };
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[far], &road(1000), &mut 1);
        assert_eq!(r.mode, Mode::Yield);
        let k = keen();
        let mut r = fresh(&k);
        tick(&mut r, &k, &me, &[far], &road(1000), &mut 1);
        assert_eq!(r.mode, Mode::Cruise);
        // a lapper that is falling back is not waited for
        let mut r = fresh(&c);
        tick(&mut r, &c, &me, &[Traffic { speed: 25.0, ..far }], &road(1000), &mut 1);
        assert_eq!(r.mode, Mode::Cruise);
    }

    #[test]
    fn a_car_the_ai_does_not_steer_is_taken_where_it_is() {
        // 15 m ahead, its lane says the line (never written for the human), its body is 2.4 m to the side: not in our
        // lane, so the keeper leaves us free; the same car steered to the line would be in it
        let c = Character::default();
        let me = car(0, 100, 0.0, 40.0);
        let cap = |o: Traffic| {
            let mut r = fresh(&c);
            tick(&mut r, &c, &me, &[o], &road(1000), &mut 1);
            r.plan.pedal_cap
        };
        assert_eq!(cap(Traffic { steered: false, ..car(1, 115, 2.4, 34.0) }), 1.0);
        assert!(cap(car(1, 115, 2.4, 34.0)) < 1.0);
    }

    #[test]
    fn gaps_are_metres_along_the_line_not_node_numbers() {
        // the ring's closing segment: the last node and node 0 are one apart in number and 27 m apart on the road (track
        // 2); two cars on the grid there are 10 m apart, not level
        let me = Traffic { s: 980.0, ..car(0, 999, 2.5, 0.0) };
        let ahead = Traffic { s: 990.0, ..car(1, 0, 2.5, 0.0) };
        let p = Perception::build(&me, &[ahead], &straight(1000), 1000.0);
        assert_eq!((p.ahead.map(|a| a.gap), p.alongside), (Some(10.0), None));
    }
}
