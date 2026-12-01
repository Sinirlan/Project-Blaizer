//! RIVALS (#577 phase 5; design, not RE): the racing line the Rivals drivers follow.
//!
//! The original's ai.dat line is a path down the road that keeps to one edge through a whole bend: on Atlantika's first
//! kink it stays 3 m from the inside edge of an 18 m road, with a radius of 60 m. Its drivers take it at the grip limit
//! (5-6 g) and are still slow, because a player sweeps across the road there and drives a 130-160 m arc [O: the
//! recording `ai-test.MDE`, a player's Titan at 287 km/h against the AI's at 182-208 km/h on the same stretch]. Raising
//! the corner speeds on the original's line only makes the cars spin [O: `--tune G_AI`, +5 %: 20 spins a race for 3].
//!
//! `optimise` moves every node sideways inside the road (its width less `LINE_MARGIN` on either side) so that the path
//! bends as little as possible: the minimum-curvature line, the standard first approximation of a racing line. It
//! returns a line in the file's own format with the same node count: positions, directions, the road's width either
//! side of the new line, radii and sections. A Rivals race swaps it in for every car (`Race::set_ai_style`), so
//! everything that reads the line (the tracker, offsets and lanes, the speed law, the steering law, the racecraft layer)
//! works in the new line's frame, as if the track had shipped with it. Classic never calls it.
//!
//! The solve is a bounded least-squares problem (the squared curvature summed along the path, one unknown per node: its
//! offset along the node's normal, between the two road edges), solved by projected Gauss-Seidel sweeps from a coarse
//! level (every 32nd node) down to every node. Only `+ - * /` and `sqrt` on `f64`, in a fixed order: the result is the
//! same on every machine, which a replay needs (it drives the AI again).
//!
//! #582: where the practising cars are in the air (`flights`) the curvature weighs `FLIGHT_WEIGHT` at least, as much
//! as a bend of 25 m, so the line runs straight from take-off to landing and does its turning before and after: a
//! car in the air cannot follow a bend.

use crate::flights::Zone;
use motor_data::aidat::{Corner, Node, RacingLine};

motor_tune::tunable! {
    /// Rivals: how far the racing line stays from the road's edge: the car's half width, the lane's edge margins and a
    /// little more, so that the line is a lane the racecraft layer may plan everywhere [design choice].
    /// range: 1..4
    /// unit: m
    /// applies: restart
    /// area: AI/Rivals
    pub LINE_MARGIN: f32 = 1.9;
    /// Rivals: a stretch of the racing line with a radius above this is a straight (the original's lines stop at about
    /// 500 m; its steering gain `1 - |R| x 0.0015` reaches 0 at 667 m) [design choice].
    /// range: 200..650
    /// unit: m
    /// applies: restart
    /// area: AI/Rivals
    pub LINE_STRAIGHT: f32 = 500.0;
    /// Rivals: how much of the way from the file's line to the racing line the drivers' line goes: 1 = the racing
    /// line, 0 = the file's line itself, untouched (the line of phases 1-4) [design choice].
    /// range: 0..1
    /// applies: restart
    /// area: AI/Rivals
    pub LINE_BLEND: f32 = 1.0;
    /// Rivals: the least the curvature weighs for the racing line where the practising cars are in the air (the
    /// track's flights file): the line runs straight from take-off to landing and turns before and after. The weight
    /// of a bend is (400 m / its radius) squared, so 256 is a bend of 25 m: next to a tighter one a flight gives way
    /// (as a factor on the bend's own weight it took Atlantika's hairpin after the ledge from 31 m to 17 m [O]).
    /// 1 = no difference, the line of #577 [design choice, #582].
    /// range: 1..711
    /// applies: restart
    /// area: AI/Rivals
    pub FLIGHT_WEIGHT: f32 = 256.0;
    /// Rivals (#587): the racing line keeps this far from soft ground (grass, gravel), less than `LINE_MARGIN` from the
    /// file's edge: enough to keep the wheels off it (a car's half width, 1.05 m, and a little), not a lane's room. The
    /// full margin pinned the line to the middle of a narrow strip of tarmac and into the next bend from the wrong side
    /// [O: Olympos nodes 2740-2780, a wedge of grass on the right of a 4 m strip: the bend after it, 1 spin in 32 races
    /// before, 42 with the full margin]. 1.2 (#587) left a car that keeps within 0.3 m of its lane two wheels on that
    /// wedge's end [O, #586: practice, all 14 cars, 172 times at node 2770; none at 1.4, 1.5 or 1.6; Hard 3.96 spins a
    /// race for 2.89 at 1.4] [design choice].
    /// range: 1..1.9
    /// unit: m
    /// applies: restart
    /// area: AI/Rivals
    pub PAVED_MARGIN: f32 = 1.4;
}

/// The strides of the solve, coarse to fine, and the sweeps each level gets at most.
const LEVELS: [(usize, usize); 6] = [(32, 4000), (16, 1500), (8, 800), (4, 400), (2, 300), (1, 200)];
/// A level is done when no offset moved by more than this in a sweep (m).
const SETTLED: f64 = 1e-5;
/// Over-relaxation of the sweeps (1 = plain Gauss-Seidel; below 2 it converges).
const RELAX: f64 = 1.4;
/// The cost is the curvature to the power `2 + 2 PEAK` (see `solve`). 1 = the fourth power: on a 90 degree test corner
/// of 40 m in a 16 m road the tightest radius is 65 m (52 m with 0; one even arc would be 75 m); 2 does not settle (the
/// weights and the line chase each other into a zigzag).
const PEAK: usize = 1;
/// Bends wider than this (m) are not weighted by their curvature, and bends tighter than `PEAK_TIGHT` no more than
/// one of that radius: the weights stay within bounds whatever the line does on its way.
const PEAK_RADIUS: f64 = 400.0;
const PEAK_TIGHT: f64 = 15.0;
/// The weights and the control points' spacing are renewed every this many sweeps.
const RENEW: usize = 20;
/// How far a weight moves towards its new value at each renewal.
const PEAK_STEP: f64 = 0.5;
/// The weights are renewed on the levels of this stride and coarser; the finer ones keep what those hand down.
const PEAK_STRIDE: usize = 8;
/// The radius at a node is that of the circle through the nodes this far either side of it.
const CURVE_SPAN: usize = 5;
/// A bend shorter than this many nodes is a straight; a straight this short between two bends of one hand is bend.
const MIN_RUN: usize = 6;
/// A line with fewer nodes than this is left alone.
const MIN_NODES: usize = 64;
/// An obstacle narrows the road for the nodes within its radius plus this (m) along the line.
const OBSTACLE_REACH: f64 = 6.0;
/// An obstacle whose edge is closer than this to the file's line (m; a car's half width) stands on the file's own path.
const OBSTACLE_ON_LINE: f64 = 1.05;
/// An obstacle further than this from every node (m) is nowhere near the road.
const OBSTACLE_SIGHT: f64 = 40.0;
/// A step between two nodes longer than this (m) is filled with nodes about `FILL_STEP` apart (`filled`).
const FILL_OVER: f64 = 3.0;
const FILL_STEP: f64 = 1.0;
/// #582: a flight's weight holds from this far before the take-off (m: the car has to leave the ground settled, its
/// hands still) to this far past the landing (its path swings to its nose first). No further: a car that takes off
/// faster on the straighter line flies further (Atlantika node 320: 19 nodes at 271 km/h, 34 at 315), but a straight
/// held for half the flight's length more made the bend after it tighter and cost more than it gave [O: the 14 cars'
/// mean lap over six tracks, three practice lengths each: -3.76 s with 5 m, -2.97 s with half the length more], ...
const FLIGHT_LEAD: f64 = 10.0;
const FLIGHT_TRAIL: f64 = 5.0;
/// ... and runs out over this many metres either side, as the fourth power of what is left of them (a weight of
/// hundreds is down to a sixteenth half way): a step in the weights would start the line's turning all at once at the lip.
const FLIGHT_RAMP: f64 = 20.0;

/// #587: ai.dat's road is probed across this finely (m) for where its paving runs (`paved`) ...
const PAVED_STEP: f32 = 0.25;
/// ... soft ground counts from this many samples in a row (one alone is a kerb's lip or a seam) ...
const PAVED_RUN: usize = 2;
/// ... and a paved run narrower than this (m) is not a road: the node keeps the file's widths.
const PAVED_MIN: f32 = 2.5;
/// A cut fades out along the line at this (m a metre) before and after the nodes it was found at: a step in the road's
/// edge (a wedge of grass ending at one node) would put a kink in the line [O: Olympos node 2768, radius 31 m].
const PAVED_TAPER: f32 = 0.15;

/// #587: `line` with each node's road cut to its paving: ai.dat's road takes in grass and gravel beside the tarmac in
/// places, and a line that keeps `LINE_MARGIN` from the file's edge runs over them [O: NeoCity nodes 130-170, the first
/// right-hander after the start: asphalt to 3.0-3.5 m right of the file's line, grass raised 0.15 m from 4.0-4.5 m, the
/// file's edge at 5.7-7.0 m; the racing line lay at +3.1 m at node 140 and +5.0 m at node 160, a car alone slid 45
/// degrees there every lap and the field spun 13.5 times a race]. The road becomes the paved run across it that holds
/// the file's point, or the one nearest it when the file's line itself is on the grass, so it may lie wholly to one side
/// of the node (a width below 0) [O: Olympos nodes 2740-2780, where the tarmac drifts left of the file's road and its
/// line runs onto the grass: keeping the file's widths where its point is soft put a step in the road, an S of 51 m
/// radius in the line and 29 spins at the bend after it]. `soft_at(node, x, z)` tells whether the ground at a point
/// beside node `node` is soft (`Material::soft`).
pub fn paved(line: &RacingLine, soft_at: impl Fn(usize, f32, f32) -> bool) -> RacingLine {
    let mut out = line.clone();
    for (i, q) in out.nodes.iter_mut().enumerate() {
        let g = q.dir[0].hypot(q.dir[2]);
        if g < 1e-6 {
            continue;
        }
        // the normal to the right, as `frame` has it; samples k = -left..=right at k x PAVED_STEP
        let (rx, rz) = (q.dir[2] / g, -q.dir[0] / g);
        let (left, right) = ((q.w_left.max(0.0) / PAVED_STEP) as i32, (q.w_right.max(0.0) / PAVED_STEP) as i32);
        let raw: Vec<bool> = (-left..=right).map(|k| soft_at(i, q.x + rx * k as f32 * PAVED_STEP, q.z + rz * k as f32 * PAVED_STEP)).collect();
        // soft only in runs of PAVED_RUN or more
        let m = raw.len();
        let mut soft = vec![false; m];
        let mut j = 0;
        while j < m {
            let end = (j..m).find(|&e| !raw[e]).unwrap_or(m);
            if end - j >= PAVED_RUN {
                soft[j..end].fill(true);
            }
            j = end.max(j + 1);
        }
        // the paved runs (first and last sample), the one holding the file's point (sample `left`) or nearest it
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut j = 0;
        while j < m {
            if soft[j] {
                j += 1;
                continue;
            }
            let end = (j..m).find(|&e| soft[e]).unwrap_or(m);
            runs.push((j, end - 1));
            j = end;
        }
        let at = left as usize;
        let away = |r: &(usize, usize)| if at < r.0 { r.0 - at } else { at.saturating_sub(r.1) };
        let Some(&(a, b)) = runs.iter().min_by_key(|r| away(r)) else { continue };
        if (b - a + 1) as f32 * PAVED_STEP < PAVED_MIN {
            continue;
        }
        // its edges half a step out from its last paved samples, moved out by what the line may come closer to soft
        // ground than to the file's edge (`PAVED_MARGIN`); the file's edges where the run reaches them
        let slack = (LINE_MARGIN.get() - PAVED_MARGIN.get()).max(0.0);
        if a > 0 {
            q.w_left = q.w_left.min(-((a as i32 - left) as f32 - 0.5) * PAVED_STEP + slack);
        }
        if b + 1 < m {
            q.w_right = q.w_right.min(((b as i32 - left) as f32 + 0.5) * PAVED_STEP + slack);
        }
    }
    // the cuts (how much each side lost) spread along the ring, fading by `PAVED_TAPER` a metre: twice round, so that a
    // cut near the ring's end reaches over it
    let n = out.nodes.len();
    if n > 2 {
        let step: Vec<f32> = (0..n).map(|i| (out.nodes[(i + 1) % n].x - out.nodes[i].x).hypot(out.nodes[(i + 1) % n].z - out.nodes[i].z)).collect();
        let mut cut: Vec<[f32; 2]> = (0..n).map(|i| [line.nodes[i].w_left - out.nodes[i].w_left, line.nodes[i].w_right - out.nodes[i].w_right]).collect();
        for k in 1..2 * n {
            let (i, j) = (k % n, (k - 1) % n);
            let (from, fade) = (cut[j], PAVED_TAPER * step[j]);
            for (c, f) in cut[i].iter_mut().zip(from) {
                *c = c.max(f - fade);
            }
        }
        for k in (0..2 * n - 1).rev() {
            let (i, j) = (k % n, (k + 1) % n);
            let (from, fade) = (cut[j], PAVED_TAPER * step[i]);
            for (c, f) in cut[i].iter_mut().zip(from) {
                *c = c.max(f - fade);
            }
        }
        for (q, (f, c)) in out.nodes.iter_mut().zip(line.nodes.iter().zip(&cut)) {
            (q.w_left, q.w_right) = (f.w_left - c[0], f.w_right - c[1]);
        }
    }
    out
}

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn len(a: P2) -> f64 {
    dot(a, a).sqrt()
}

/// The signed radius at `b` of the path `a -> b -> c` (the circle through the three), positive for a right turn as in
/// ai.dat, 0 when the three are in line or the radius is `straight` or more.
fn radius3(a: P2, b: P2, c: P2, straight: f64) -> f64 {
    let (ab, bc, ac) = (sub(b, a), sub(c, b), sub(c, a));
    let den = len(ab) * len(bc) * len(ac);
    if den < 1e-9 {
        return 0.0;
    }
    // x right, z forward: a right turn has a negative cross product
    let k = -2.0 * (ab[0] * bc[1] - ab[1] * bc[0]) / den;
    if k.abs() * straight <= 1.0 {
        0.0
    } else {
        1.0 / k
    }
}

/// The offsets (m, positive = right of the file's line) that give the path whose bends are the least tight inside
/// `lo..hi`. The cost is the path's curvature to the power `2 + 2 PEAK` summed along it: with `PEAK` 0 the plain
/// minimum-curvature line, which piles its bending up at the apex; higher powers spread it out towards one even arc
/// (the widest radius the road allows), which is what a car with far more grip than power wants. The powers come in as
/// weights that follow the curvature (`PEAK` multiplications, no `powf`), renewed every `RENEW` sweeps together with
/// the control points' spacing. `fly` is the least the curvature weighs at every node (`flight_weights`: 1 on the
/// ground, which is the least a weight is anyway); a control point takes the mean of the nodes it stands for, on every
/// level: straightening a flight moves the line for hundreds of metres either side, which only the coarse levels can do.
fn solve(c: &[P2], nrm: &[P2], lo: &[f64], hi: &[f64], fly: &[f64]) -> Vec<f64> {
    let n = c.len();
    let mut e = vec![0.0f64; n];
    for (i, e) in e.iter_mut().enumerate() {
        *e = 0.0f64.clamp(lo[i], hi[i]);
    }
    // the curvature's weight at every node, handed down from level to level
    let mut weight = vec![1.0f64; n];
    for (stride, sweeps) in LEVELS {
        let idx: Vec<usize> = (0..n).step_by(stride).collect();
        let m = idx.len();
        if m < 8 {
            continue;
        }
        // the weights follow the curvature on the coarse levels only: from node to node the file's spacing (0.6 and
        // 1.2 m in turn) makes the curvature too rough to weigh by, and the line came out jagged by a few degrees
        let weigh = stride >= PEAK_STRIDE;
        let mut p: Vec<P2> = idx.iter().map(|&i| [c[i][0] + e[i] * nrm[i][0], c[i][1] + e[i] * nrm[i][1]]).collect();
        let mut ek: Vec<f64> = idx.iter().map(|&i| e[i]).collect();
        let mut peak: Vec<f64> = idx.iter().map(|&i| weight[i]).collect();
        // the flights' weight at each control point: the mean over the nodes nearest to it (all 1.0 gives 1.0 to the
        // bit, and the line of before)
        let (mut fly_sum, mut fly_n) = (vec![0.0f64; m], vec![0.0f64; m]);
        for (i, &f) in fly.iter().enumerate().take(n) {
            let k = (i + stride / 2) / stride;
            let k = if k < m { k } else { 0 };
            fly_sum[k] += f;
            fly_n[k] += 1.0;
        }
        let fly_k: Vec<f64> = (0..m).map(|k| if fly_n[k] > 0.0 { fly_sum[k] / fly_n[k] } else { 1.0 }).collect();
        // the curvature vector at k is a[k] P[k-1] + b[k] P[k] + cc[k] P[k+1]; its weight w[k] is the length it stands
        // for times the curvature's own weight
        let (mut a, mut b, mut cc, mut w, mut h) = (vec![0.0; m], vec![0.0; m], vec![0.0; m], vec![0.0; m], vec![0.0; m]);
        for sweep in 0..sweeps {
            if sweep % RENEW == 0 {
                for k in 0..m {
                    h[k] = len(sub(p[(k + 1) % m], p[k])).max(1e-3);
                }
                for k in 0..m {
                    let (h1, h2) = (h[(k + m - 1) % m], h[k]);
                    a[k] = 2.0 / ((h1 + h2) * h1);
                    cc[k] = 2.0 / ((h1 + h2) * h2);
                    b[k] = -(a[k] + cc[k]);
                }
                for k in 0..m {
                    if weigh && sweep > 0 {
                        let (q, r, s) = (p[(k + m - 1) % m], p[k], p[(k + 1) % m]);
                        let d = [a[k] * q[0] + b[k] * r[0] + cc[k] * s[0], a[k] * q[1] + b[k] * r[1] + cc[k] * s[1]];
                        // (curvature x `PEAK_RADIUS`) squared, within bounds: wider bends count alike, tighter ones no more
                        let u = (dot(d, d) * PEAK_RADIUS * PEAK_RADIUS).clamp(1.0, (PEAK_RADIUS / PEAK_TIGHT) * (PEAK_RADIUS / PEAK_TIGHT));
                        let mut to = 1.0;
                        for _ in 0..PEAK {
                            to *= u;
                        }
                        // part of the way to the new weight each time: the weights and the line settle together
                        peak[k] += PEAK_STEP * (to - peak[k]);
                    }
                    w[k] = (h[(k + m - 1) % m] + h[k]) * 0.5 * peak[k].max(fly_k[k]);
                }
            }
            let mut moved = 0.0f64;
            for k in 0..m {
                let (km, kp) = ((k + m - 1) % m, (k + 1) % m);
                let nk = nrm[idx[k]];
                let curve = |j: usize| -> f64 {
                    let (q, r, s) = (p[(j + m - 1) % m], p[j], p[(j + 1) % m]);
                    (a[j] * q[0] + b[j] * r[0] + cc[j] * s[0]) * nk[0] + (a[j] * q[1] + b[j] * r[1] + cc[j] * s[1]) * nk[1]
                };
                // moving P[k] by d along its normal changes the curvature at k-1, k and k+1 by cc[k-1] d, b[k] d, a[k+1] d
                let (g0, g1, g2) = (w[km] * cc[km], w[k] * b[k], w[kp] * a[kp]);
                let num = g0 * curve(km) + g1 * curve(k) + g2 * curve(kp);
                let den = g0 * cc[km] + g1 * b[k] + g2 * a[kp];
                if den <= 0.0 {
                    continue;
                }
                let i = idx[k];
                let to = (ek[k] - RELAX * num / den).clamp(lo[i], hi[i]);
                moved = moved.max((to - ek[k]).abs());
                ek[k] = to;
                p[k] = [c[i][0] + to * nk[0], c[i][1] + to * nk[1]];
            }
            if moved < SETTLED && sweep % RENEW == RENEW - 1 {
                break;
            }
        }
        // every node from the control points either side of it (by its place between them): its offset, inside its own
        // bounds, and its weight
        for k in 0..m {
            let (i0, i1) = (idx[k], if k + 1 < m { idx[k + 1] } else { n });
            let (e0, e1, w0, w1) = (ek[k], ek[(k + 1) % m], peak[k], peak[(k + 1) % m]);
            for i in i0..i1 {
                let t = (i - i0) as f64 / (i1 - i0) as f64;
                e[i] = (e0 + (e1 - e0) * t).clamp(lo[i], hi[i]);
                weight[i] = w0 + (w1 - w0) * t;
            }
        }
    }
    e
}

/// `line` with every long step between two nodes filled with nodes about `FILL_STEP` apart. The file's ring closes with
/// one step of 14-72 m from its last node back to node 0 (over the grid), and on Atlantika the road turns 8 degrees
/// across it: a car in that hole is tracked on a node far behind it, reads a sideways error that is not there, and at
/// 338 km/h the correction and the jump to node 0 spun it [O]. The new nodes lie on the straight chord between the two
/// ends, which is where the original's drivers cross the hole, with the narrower of the two ends' widths on either
/// side: nothing says the road is wider in between (on Atlantika a car 2.1 m right of the chord, inside widths run
/// evenly from end to end, hit a wall 10 m before node 0 [O]). The slope runs evenly from one end to the other. They
/// come after the node they follow, so the file's nodes keep their numbers up to the first hole (the last node, on the
/// shipped tracks).
fn filled(line: &RacingLine) -> RacingLine {
    let n = line.nodes.len();
    let mut nodes = Vec::with_capacity(n + 128);
    for i in 0..n {
        let (a, b) = (&line.nodes[i], &line.nodes[(i + 1) % n]);
        nodes.push(a.clone());
        let (pa, pb) = ([f64::from(a.x), f64::from(a.z)], [f64::from(b.x), f64::from(b.z)]);
        let d = len(sub(pb, pa));
        if d <= FILL_OVER {
            continue;
        }
        let along = [(pb[0] - pa[0]) / d, (pb[1] - pa[1]) / d];
        let (ga, gb) = (f64::from(a.dir[0]).hypot(f64::from(a.dir[2])).max(1e-6), f64::from(b.dir[0]).hypot(f64::from(b.dir[2])).max(1e-6));
        let steps = (d / FILL_STEP).round().max(2.0) as usize;
        for k in 1..steps {
            let t = k as f64 / steps as f64;
            let g = ga + (gb - ga) * t;
            nodes.push(Node {
                x: (pa[0] + (pb[0] - pa[0]) * t) as f32,
                z: (pa[1] + (pb[1] - pa[1]) * t) as f32,
                w_left: a.w_left.min(b.w_left),
                w_right: a.w_right.min(b.w_right),
                dir: [(along[0] * g) as f32, (f64::from(a.dir[1]) + (f64::from(b.dir[1]) - f64::from(a.dir[1])) * t) as f32, (along[1] * g) as f32],
                radius: 0.0,
                corner: a.corner,
            });
        }
    }
    RacingLine { nodes, corners: line.corners.clone() }
}

/// Something that stands on or beside the road and is not in the line's widths: a cone, a sign board (the scene's
/// rigid bodies). The racing line keeps `LINE_MARGIN` clear of its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Obstacle {
    pub x: f32,
    pub z: f32,
    /// half its width on the ground (m)
    pub radius: f32,
}

/// The racing line of `line`: see the module's notes. A line too short to work on comes back as it is. The result has
/// the file's nodes under their numbers and after them the nodes that fill the ring's closing step (`filled`).
/// `obstacles` narrow the road where they stand: ai.dat's widths do not know the cones and boards of the scene (on
/// Atlantika a row of cones stands 2.8 m right of the line just before node 0, inside the 3.4 m the file gives there;
/// a car on a line 1.5 m further right clipped one at 342 km/h and was thrown into the wall [O]).
pub fn optimise(line: &RacingLine, obstacles: &[Obstacle]) -> RacingLine {
    match solved(line, obstacles, &[]) {
        Some(s) => finish(&s),
        None => line.clone(),
    }
}

/// A line worked out (`solved`): the file's line with its long steps filled, and how far each node moves along its
/// normal (m, positive = right). `finish` makes the racing line of it; `route_line` the line of a route.
#[derive(Debug, Clone)]
pub struct Solved {
    line: RacingLine,
    e: Vec<f64>,
    /// #582: the flights the line was solved with (`route_line` solves a route's line with the same)
    flights: Vec<Zone>,
}

impl Solved {
    /// The racing line of the offsets (`optimise`'s result).
    pub fn line(&self) -> RacingLine {
        finish(self)
    }
}

/// The nodes' positions, the ground length of their directions, and the normals to their right.
fn frame(line: &RacingLine) -> (Vec<P2>, Vec<f64>, Vec<P2>) {
    let n = line.nodes.len();
    let c: Vec<P2> = line.nodes.iter().map(|q| [f64::from(q.x), f64::from(q.z)]).collect();
    // the ground part of each node's direction (the file's is a 3D unit vector) and the normal to its right: the
    // tracker's offset is `o . (dz, -dx)`
    let ground: Vec<f64> = line.nodes.iter().map(|q| f64::from(q.dir[0]).hypot(f64::from(q.dir[2]))).collect();
    let nrm: Vec<P2> = (0..n)
        .map(|i| {
            let q = &line.nodes[i];
            let (dx, dz) = if ground[i] > 1e-6 {
                (f64::from(q.dir[0]) / ground[i], f64::from(q.dir[2]) / ground[i])
            } else {
                let d = sub(c[(i + 1) % n], c[(i + n - 1) % n]);
                let l = len(d).max(1e-9);
                (d[0] / l, d[1] / l)
            };
            [dz, -dx]
        })
        .collect();
    (c, ground, nrm)
}

/// #582: the least the curvature weighs at every node of the path `c`: `weight` over each of `flights` (zones that
/// fit the ring) and for `FLIGHT_LEAD` before and `FLIGHT_TRAIL` after it, running out to 1 over `FLIGHT_RAMP` either
/// side; 1 everywhere else.
fn flight_weights(c: &[P2], flights: &[Zone], weight: f64) -> Vec<f64> {
    let n = c.len();
    let mut fly = vec![1.0f64; n];
    if weight <= 1.0 {
        return fly;
    }
    for z in flights {
        for i in z.nodes(n) {
            fly[i] = weight;
        }
        if z.from >= n || z.to >= n {
            continue;
        }
        // back from the take-off and on from the landing: the hold, then the ramp
        for (at, step, hold) in [(z.from, n - 1, FLIGHT_LEAD), (z.to, 1, FLIGHT_TRAIL)] {
            let (mut k, mut gone) = (at, 0.0f64);
            for _ in 0..n / 2 {
                let next = (k + step) % n;
                gone += len(sub(c[next], c[k]));
                if gone >= hold + FLIGHT_RAMP {
                    break;
                }
                let left = if gone <= hold { 1.0 } else { 1.0 - (gone - hold) / FLIGHT_RAMP };
                let f = 1.0 + (weight - 1.0) * (left * left) * (left * left);
                fly[next] = fly[next].max(f);
                k = next;
            }
        }
    }
    fly
}

/// The first half of `optimise`: the offsets of the racing line of `line`. `None` for a line too short to work on.
/// `flights` (#582): where the cars are in the air, in nodes of the line as it comes back (the file's nodes under
/// their numbers): the line runs straight there (`FLIGHT_WEIGHT`).
pub fn solved(line: &RacingLine, obstacles: &[Obstacle], flights: &[Zone]) -> Option<Solved> {
    solved_weighted(line, obstacles, flights, f64::from(FLIGHT_WEIGHT.get()))
}

/// `solved` with the flights' weight given (`FLIGHT_WEIGHT`).
fn solved_weighted(line: &RacingLine, obstacles: &[Obstacle], flights: &[Zone], weight: f64) -> Option<Solved> {
    if line.nodes.len() < MIN_NODES {
        return None;
    }
    let line = filled(line);
    let n = line.nodes.len();
    let margin = f64::from(LINE_MARGIN.get());
    let (c, _, nrm) = frame(&line);
    // the room either side: the narrowest of the node and its neighbours, less the margin; a road too narrow for two
    // margins gives its middle
    let (mut lo, mut hi) = (vec![0.0f64; n], vec![0.0f64; n]);
    for i in 0..n {
        let (mut wl, mut wr) = (f64::MAX, f64::MAX);
        for d in [n - 2, n - 1, 0, 1, 2] {
            let q = &line.nodes[(i + d) % n];
            (wl, wr) = (wl.min(f64::from(q.w_left)), wr.min(f64::from(q.w_right)));
        }
        (lo[i], hi[i]) = (-(wl - margin), wr - margin);
        if lo[i] > hi[i] {
            let mid = (wr - wl) * 0.5;
            (lo[i], hi[i]) = (mid, mid);
        }
    }
    // the obstacles: each takes the road from its inner edge outwards, for the nodes it stands beside. One that stands on
    // the file's own path is left alone (its drivers pass there as it is)
    for ob in obstacles {
        let at = [f64::from(ob.x), f64::from(ob.z)];
        let Some(near) = (0..n).min_by(|&a, &b| dot(sub(at, c[a]), sub(at, c[a])).total_cmp(&dot(sub(at, c[b]), sub(at, c[b])))) else { continue };
        let r = f64::from(ob.radius.max(0.0));
        let off = dot(sub(at, c[near]), nrm[near]);
        if off.abs() < r + OBSTACLE_ON_LINE || len(sub(at, c[near])) > OBSTACLE_SIGHT {
            continue;
        }
        let reach = r + OBSTACLE_REACH;
        for step in [1usize, n - 1] {
            let (mut k, mut gone) = (near, 0.0);
            for _ in 0..n / 2 {
                let o = dot(sub(at, c[k]), nrm[k]);
                if o > 0.0 {
                    hi[k] = hi[k].min(o - r - margin);
                } else {
                    lo[k] = lo[k].max(o + r + margin);
                }
                if lo[k] > hi[k] {
                    (lo[k], hi[k]) = (0.0, 0.0);
                }
                let next = (k + step) % n;
                gone += len(sub(c[next], c[k]));
                if gone > reach {
                    break;
                }
                k = next;
            }
        }
    }
    let blend = f64::from(LINE_BLEND.get().clamp(0.0, 1.0));
    let e: Vec<f64> = solve(&c, &nrm, &lo, &hi, &flight_weights(&c, flights, weight)).into_iter().map(|e| e * blend).collect();
    Some(Solved { line, e, flights: flights.to_vec() })
}

/// The second half of `optimise`: the line of the offsets, in the file's format (positions, the road's width either
/// side, directions, radii, sections).
fn finish(s: &Solved) -> RacingLine {
    let (line, e) = (&s.line, &s.e);
    let n = line.nodes.len();
    let straight = f64::from(LINE_STRAIGHT.get());
    let (c, ground, nrm) = frame(line);
    let p: Vec<P2> = (0..n).map(|i| [c[i][0] + e[i] * nrm[i][0], c[i][1] + e[i] * nrm[i][1]]).collect();

    // radii: the circle through the nodes `CURVE_SPAN` either side
    let mut radius: Vec<f64> = (0..n).map(|i| radius3(p[(i + n - CURVE_SPAN) % n], p[i], p[(i + CURVE_SPAN) % n], straight)).collect();
    // runs of one hand round the ring: a bend too short to be one becomes straight, then a straight too short to be
    // one between two bends of the same hand becomes bend
    let hand = |r: f64| if r > 0.0 { 1i8 } else if r < 0.0 { -1 } else { 0 };
    for fill in [false, true] {
        // start the walk on a boundary so that no run is split by the ring's end
        let Some(start) = (0..n).find(|&i| hand(radius[i]) != hand(radius[(i + n - 1) % n])) else { break };
        let mut i = 0;
        while i < n {
            let h0 = hand(radius[(start + i) % n]);
            let mut j = i;
            while j < n && hand(radius[(start + j) % n]) == h0 {
                j += 1;
            }
            if j - i < MIN_RUN {
                let (before, after) = (hand(radius[(start + i + n - 1) % n]), hand(radius[(start + j) % n]));
                for k in i..j {
                    let q = (start + k) % n;
                    if !fill && h0 != 0 {
                        radius[q] = 0.0;
                    } else if fill && h0 == 0 && before != 0 && before == after {
                        radius[q] = f64::from(before) * straight;
                    }
                }
            }
            i = j;
        }
    }

    let mut nodes = Vec::with_capacity(n);
    for i in 0..n {
        let old = &line.nodes[i];
        let t = sub(p[(i + 1) % n], p[(i + n - 1) % n]);
        let l = len(t).max(1e-9);
        // keep the ground length of the file's direction (its vertical part stays)
        let g = if ground[i] > 1e-6 { ground[i] } else { 1.0 };
        nodes.push(Node {
            x: p[i][0] as f32,
            z: p[i][1] as f32,
            w_left: (f64::from(old.w_left) + e[i]) as f32,
            w_right: (f64::from(old.w_right) - e[i]) as f32,
            dir: [(t[0] / l * g) as f32, old.dir[1], (t[1] / l * g) as f32],
            radius: radius[i] as f32,
            corner: 0,
        });
    }
    // sections: each run of one hand (a bend) or of none (a straight) from node 0 on, as the file numbers them
    let mut corners: Vec<Corner> = Vec::new();
    let mut i = 0;
    while i < n {
        let h0 = hand(radius[i]);
        let mut j = i;
        let mut tight = 0.0f32;
        while j < n && hand(radius[j]) == h0 {
            if h0 != 0 && (tight == 0.0 || nodes[j].radius.abs() < tight.abs()) {
                tight = nodes[j].radius;
            }
            nodes[j].corner = corners.len() as i32;
            j += 1;
        }
        corners.push(Corner { id: corners.len() as i32, nodes: (j - i) as i32, min_radius: tight });
        i = j;
    }
    RacingLine { nodes, corners }
}

/// Two lines whose offsets at a node are closer than this (m) are the same line there.
const ROUTE_SAME: f64 = 0.02;
/// The line of a route goes back to the main line where the two have been the same for this many nodes, ...
const ROUTE_KEEP: usize = 40;
/// ... at the latest this many nodes from the route's own nodes, ...
const ROUTE_REACH: usize = 600;
/// ... over a ramp of this many nodes.
const ROUTE_RAMP: usize = 30;

/// RIVALS (#577 phase 6): the racing line of a route. `main` is the track's solved line; `variant` is the file's line
/// with the nodes `replaced` moved onto the route (`routes::splice`: the same node count, the same nodes everywhere
/// else). The route's line is solved like the main one, so it sets the car up for the route's entry and takes its exit
/// as a racing line would; away from the route the two solutions come together, and from there on the result *is* the
/// main line, node for node, to the bit: a car changes between the two there without a step in its offset. Returns the
/// line and the first and last node that differ from the main line; `None` when the lines do not fit together (another
/// node count, a route over the ring's end). The main line's flights (#582) count for the route's line too, but for
/// those that touch the route's own nodes: they were flown on the road the route leaves.
pub fn route_line(main: &Solved, variant: &RacingLine, obstacles: &[Obstacle], replaced: std::ops::Range<usize>) -> Option<(RacingLine, usize, usize)> {
    let flights: Vec<Zone> = main.flights.iter().copied().filter(|z| !z.nodes(main.e.len()).any(|i| replaced.contains(&i))).collect();
    let var = solved(variant, obstacles, &flights)?;
    let n = var.e.len();
    if n != main.e.len() || replaced.start < ROUTE_RAMP + 2 || replaced.end + ROUTE_RAMP + 2 >= variant.nodes.len() || replaced.is_empty() {
        return None;
    }
    let differs = |i: usize| (var.e[i] - main.e[i]).abs() > ROUTE_SAME;
    // back from the route's first node and on from its last: the last node that differs before `ROUTE_KEEP` that do not
    let (mut from, mut same, mut i) = (replaced.start, 0, replaced.start);
    while i > ROUTE_RAMP + 1 && replaced.start - i < ROUTE_REACH && same < ROUTE_KEEP {
        i -= 1;
        if differs(i) {
            (from, same) = (i, 0);
        } else {
            same += 1;
        }
    }
    let last = variant.nodes.len() - ROUTE_RAMP - 2;
    let (mut to, mut same, mut i) = (replaced.end - 1, 0, replaced.end - 1);
    while i < last && i - replaced.end < ROUTE_REACH && same < ROUTE_KEEP {
        i += 1;
        if differs(i) {
            (to, same) = (i, 0);
        } else {
            same += 1;
        }
    }
    let (a, b) = (from - ROUTE_RAMP, to + ROUTE_RAMP);
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let e: Vec<f64> = (0..n)
        .map(|i| {
            if replaced.contains(&i) || (from..=to).contains(&i) {
                var.e[i]
            } else if i <= a || i >= b {
                main.e[i]
            } else {
                let w = if i < from { (i - a) as f64 / ROUTE_RAMP as f64 } else { (b - i) as f64 / ROUTE_RAMP as f64 };
                main.e[i] + smooth(w) * (var.e[i] - main.e[i])
            }
        })
        .collect();
    Some((finish(&Solved { line: var.line, e, flights }), a + 1, b - 1))
}

/// What `optimise` did to a line, for `motorrace --line` and the notes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineStats {
    /// the tightest radius of the line (m)
    pub min_radius: f32,
    /// nodes in bends, and the mean of 1 / |R| over them (1/m)
    pub bend_nodes: usize,
    pub mean_curvature: f32,
    /// the path's length round the ring (m)
    pub length: f32,
}

pub fn stats(line: &RacingLine) -> LineStats {
    let n = line.nodes.len();
    let bends: Vec<f32> = line.nodes.iter().filter(|q| q.radius != 0.0).map(|q| q.radius.abs()).collect();
    let length = (0..n).map(|i| {
        let (a, b) = (&line.nodes[i], &line.nodes[(i + 1) % n]);
        (b.x - a.x).hypot(b.z - a.z)
    });
    LineStats {
        min_radius: bends.iter().copied().fold(f32::MAX, f32::min),
        bend_nodes: bends.len(),
        mean_curvature: if bends.is_empty() { 0.0 } else { bends.iter().map(|r| 1.0 / r).sum::<f32>() / bends.len() as f32 },
        length: length.sum(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring of `n` nodes through `at(i)` (x, z), the road `wl` / `wr` wide either side; directions from the neighbours,
    /// radii and sections left empty (the solve reads positions, directions and widths only).
    fn ring(n: usize, at: impl Fn(usize) -> (f32, f32), wl: f32, wr: f32) -> RacingLine {
        let pts: Vec<(f32, f32)> = (0..n).map(&at).collect();
        let nodes = (0..n)
            .map(|i| {
                let (a, b) = (pts[(i + n - 1) % n], pts[(i + 1) % n]);
                let (dx, dz) = (b.0 - a.0, b.1 - a.1);
                let l = dx.hypot(dz);
                Node { x: pts[i].0, z: pts[i].1, w_left: wl, w_right: wr, dir: [dx / l, 0.0, dz / l], radius: 0.0, corner: 0 }
            })
            .collect();
        RacingLine { nodes, corners: Vec::new() }
    }

    /// #587: a straight road 8 m wide either side heading +z (the right is +x), a node a metre: grass from 4.5 m to the
    /// right is cut off and the cut fades along the line, a lone soft sample is not cut, a node all on grass keeps its
    /// widths, a road beside a line on the grass is kept.
    #[test]
    fn paved_cuts_the_road_where_the_grass_starts() {
        let line = ring(200, |i| (0.0, i as f32), 8.0, 8.0);
        // the line may come `PAVED_MARGIN` to soft ground, `LINE_MARGIN` to the file's edge: the cut is that much less
        let slack = LINE_MARGIN.get() - PAVED_MARGIN.get();
        // grass from x = 4.5 at nodes 100-109; one soft sample at x = -3.0 (left) everywhere
        let p = paved(&line, |i, x, _| ((100..110).contains(&i) && x >= 4.5) || (x + 3.0).abs() < 0.01);
        for (i, q) in p.nodes.iter().enumerate().take(110).skip(100) {
            assert!((q.w_right - (4.375 + slack)).abs() < 1e-3, "node {i}: w_right {}", q.w_right);
            assert_eq!(q.w_left, 8.0, "node {i}: the lone sample left is a lip");
        }
        // the cut (3.625 m less the slack), fading 0.15 a metre: 2.25 less 15 m before, nothing 25 m after
        assert!((p.nodes[85].w_right - (8.0 - (3.625 - slack - 2.25))).abs() < 1e-3, "w_right {}", p.nodes[85].w_right);
        assert_eq!(p.nodes[135].w_right, 8.0);
        // all grass: no road to keep to
        let p = paved(&line, |i, _, _| i == 100);
        assert_eq!((p.nodes[100].w_left, p.nodes[100].w_right), (8.0, 8.0));
        // the file's line on the grass, the tarmac 1.5-8 m to its left: the road lies wholly left of the node
        let q = &paved(&line, |i, x, _| i == 100 && x > -1.5).nodes[100];
        assert_eq!(q.w_left, 8.0);
        assert!((q.w_right - (slack - 1.375)).abs() < 1e-3, "w_right {}", q.w_right);
    }

    /// A rounded square of side `2 a` with corner radius `r`, driven clockwise seen from above (x right, z forward):
    /// right turns. About one node a metre.
    fn square(a: f32, r: f32) -> impl Fn(usize) -> (f32, f32) {
        let side = 2.0 * (a - r);
        let arc = std::f32::consts::FRAC_PI_2 * r;
        let lap = 4.0 * (side + arc);
        move |i| {
            let mut s = i as f32 % lap;
            // the four sides in turn: up the left side, across the top to the right, down, back
            let frames: [((f32, f32), (f32, f32)); 4] = [((-a, -(a - r)), (0.0, 1.0)), ((-(a - r), a), (1.0, 0.0)), ((a, a - r), (0.0, -1.0)), ((a - r, -a), (-1.0, 0.0))];
            for (p0, d) in frames {
                if s < side {
                    return (p0.0 + d.0 * s, p0.1 + d.1 * s);
                }
                s -= side;
                if s < arc {
                    // the corner after this side: centre to the right of the heading
                    let end = (p0.0 + d.0 * side, p0.1 + d.1 * side);
                    let right = (d.1, -d.0);
                    let centre = (end.0 + right.0 * r, end.1 + right.1 * r);
                    let t = s / r;
                    let (sin, cos) = t.sin_cos();
                    // from `-right` rotating towards the heading
                    return (centre.0 + r * (-right.0 * cos + d.0 * sin), centre.1 + r * (-right.1 * cos + d.1 * sin));
                }
                s -= arc;
            }
            (-a, -(a - r))
        }
    }

    fn square_nodes(a: f32, r: f32) -> usize {
        (4.0 * (2.0 * (a - r) + std::f32::consts::FRAC_PI_2 * r)) as usize
    }

    #[test]
    fn a_right_turn_has_a_positive_radius() {
        // heading +z, then bending towards +x
        assert!(radius3([0.0, 0.0], [0.0, 10.0], [1.0, 20.0], 500.0) > 0.0);
        assert!(radius3([0.0, 0.0], [0.0, 10.0], [-1.0, 20.0], 500.0) < 0.0);
        assert_eq!(radius3([0.0, 0.0], [0.0, 10.0], [0.0, 20.0], 500.0), 0.0);
        // a circle of 100 m
        let r = radius3([-100.0, 0.0], [-99.5, 9.987_5], [-98.0, 19.9], 500.0);
        assert!((r - 100.0).abs() < 2.0, "{r}");
    }

    #[test]
    fn corners_open_up_inside_the_road() {
        // 40 m corners on a road 8 m wide either side of the line
        let line = ring(square_nodes(200.0, 40.0), square(200.0, 40.0), 8.0, 8.0);
        let best = optimise(&line, &[]);
        assert_eq!(best.nodes.len(), line.nodes.len());
        let s = stats(&best);
        // the line may cut 6.1 m to the inside at the apex and start 6.1 m outside: far wider than the 40 m it was drawn with
        assert!(s.min_radius > 62.0, "{s:?}");
        // right turns: positive radii, and sections that cover every node
        assert!(best.nodes.iter().all(|q| q.radius >= 0.0));
        assert_eq!(best.corners.iter().map(|c| c.nodes as usize).sum::<usize>(), best.nodes.len());
        assert!(best.corners.iter().filter(|c| c.min_radius != 0.0).count() >= 4);
        for (i, q) in best.nodes.iter().enumerate() {
            // inside the road with the margin, and the road as wide as it was
            assert!(q.w_left >= LINE_MARGIN.get() - 1e-3 && q.w_right >= LINE_MARGIN.get() - 1e-3, "node {i}: {} {}", q.w_left, q.w_right);
            assert!((q.w_left + q.w_right - 16.0).abs() < 1e-3);
            assert_eq!(q.corner, best.corners[q.corner as usize].id);
            assert_eq!(q.radius != 0.0, best.corners[q.corner as usize].min_radius != 0.0, "node {i}");
        }
    }

    #[test]
    fn a_road_with_no_room_keeps_its_line() {
        // exactly two margins wide: nowhere to go
        let m = LINE_MARGIN.get();
        let line = ring(square_nodes(200.0, 40.0), square(200.0, 40.0), m, m);
        let best = optimise(&line, &[]);
        for (a, b) in line.nodes.iter().zip(&best.nodes) {
            assert!((a.x - b.x).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3);
        }
        // and the radii are the drawn ones
        let s = stats(&best);
        assert!((s.min_radius - 40.0).abs() < 2.0, "{s:?}");
    }

    #[test]
    fn the_same_line_twice_is_the_same_to_the_bit() {
        let line = ring(square_nodes(150.0, 30.0), square(150.0, 30.0), 6.0, 9.0);
        let (a, b) = (optimise(&line, &[]), optimise(&line, &[]));
        for (p, q) in a.nodes.iter().zip(&b.nodes) {
            assert_eq!((p.x.to_bits(), p.z.to_bits(), p.radius.to_bits()), (q.x.to_bits(), q.z.to_bits(), q.radius.to_bits()));
        }
    }

    /// Phase 6: a route's line leaves the main line for the route and is the main line again, to the bit, away from it.
    #[test]
    fn a_routes_line_is_the_main_line_away_from_the_route() {
        let line = ring(square_nodes(200.0, 40.0), square(200.0, 40.0), 8.0, 8.0);
        // a lay-by on the second straight: nodes 450..550 moved up to 14 m to the left, 4 m wide either side
        let mut variant = line.clone();
        for (i, q) in variant.nodes.iter_mut().enumerate().take(550).skip(450) {
            let t = (i - 450) as f32 / 100.0;
            let bump = 14.0 * (std::f32::consts::PI * t).sin().powi(2);
            let (nx, nz) = (q.dir[2], -q.dir[0]);
            (q.x, q.z, q.w_left, q.w_right) = (q.x - nx * bump, q.z - nz * bump, 4.0, 4.0);
        }
        // #582: a flight on the main line far from the route counts for the route's line too; one flown where the
        // route leaves the road does not
        let flights = [Zone { from: 1000, to: 1030 }, Zone { from: 480, to: 520 }];
        let main = solved(&line, &[], &flights).expect("long enough");
        let best = main.line();
        let (route, from, to) = route_line(&main, &variant, &[], 450..550).expect("fits");
        let alone = route_line(&solved(&line, &[], &flights[..1]).expect("long enough"), &variant, &[], 450..550).expect("fits").0;
        assert_eq!((route.nodes[500].x.to_bits(), route.nodes[500].z.to_bits()), (alone.nodes[500].x.to_bits(), alone.nodes[500].z.to_bits()));
        assert!((31..450).contains(&from) && (549..1300).contains(&to), "{from}..{to}");
        assert_eq!(route.nodes.len(), best.nodes.len());
        for (i, (p, q)) in best.nodes.iter().zip(&route.nodes).enumerate() {
            if i + 8 < from || i > to + 8 {
                assert_eq!((p.x.to_bits(), p.z.to_bits(), p.w_left.to_bits(), p.radius.to_bits(), p.dir), (q.x.to_bits(), q.z.to_bits(), q.w_left.to_bits(), q.radius.to_bits(), q.dir), "node {i}");
            }
        }
        // on the route it stays inside the route's road (4 m either side of a centre 14 m out, less the margin), off
        // the main road (8 m either side of z = 200)
        let (p, q) = (&best.nodes[500], &route.nodes[500]);
        assert!((q.z - 214.0).abs() < 2.2 && (p.z - 200.0).abs() < 6.2 && q.w_left > 1.8 && q.w_right > 1.8, "{p:?} {q:?}");
        // a route over the ring's end, or a line of another node count: none
        assert!(route_line(&main, &variant, &[], 0..40).is_none());
        assert!(route_line(&main, &RacingLine { nodes: variant.nodes[..900].to_vec(), corners: Vec::new() }, &[], 450..550).is_none());
    }

    /// A circle of radius `r` driven clockwise (right turns), a node a metre.
    fn circle(r: f32) -> impl Fn(usize) -> (f32, f32) {
        move |i| {
            let t = i as f32 / r;
            (r * t.sin(), r * t.cos())
        }
    }

    /// How far the line turns from node `a` to node `b` (degrees, by the nodes' directions).
    fn turn(line: &RacingLine, a: usize, b: usize) -> f32 {
        crate::flights::turn_deg(line, Zone { from: a, to: b })
    }

    /// #582: no flights, or flights that weigh as the ground does, give the line of before to the bit.
    #[test]
    fn flights_that_weigh_nothing_change_nothing() {
        let line = ring(square_nodes(200.0, 40.0), square(200.0, 40.0), 8.0, 8.0);
        let plain = optimise(&line, &[]);
        let zones = [Zone { from: 300, to: 340 }, Zone { from: 1290, to: 20 }];
        let same = solved_weighted(&line, &[], &zones, 1.0).expect("long enough").line();
        for (p, q) in plain.nodes.iter().zip(&same.nodes) {
            assert_eq!((p.x.to_bits(), p.z.to_bits(), p.radius.to_bits(), p.dir), (q.x.to_bits(), q.z.to_bits(), q.radius.to_bits(), q.dir));
        }
        // a zone that does not fit the ring is no zone
        let off = solved_weighted(&line, &[], &[Zone { from: 300, to: 99_999 }], 256.0).expect("long enough").line();
        assert_eq!(off.nodes[320].x.to_bits(), plain.nodes[320].x.to_bits());
    }

    /// #582: the line runs straight over a flight inside a bend and does its turning before and after.
    #[test]
    fn the_line_runs_straight_over_a_flight() {
        // a bend of 200 m all the way round, the road 9 m either side: left alone the line keeps to the inside edge
        // (193 m: this solve also shortens the path)
        let n = (std::f32::consts::TAU * 200.0) as usize;
        let line = ring(n, circle(200.0), 9.0, 9.0);
        let plain = optimise(&line, &[]);
        let (a, b) = (500, 545);
        assert!((turn(&plain, a, b) - 12.9).abs() < 1.0, "{}", turn(&plain, a, b));
        let best = solved_weighted(&line, &[], &[Zone { from: a, to: b }], 256.0).expect("long enough").line();
        assert!(turn(&best, a, b).abs() < 1.5, "the line turns {} degrees over the flight", turn(&best, a, b));
        // the turning went before and after: a tighter bend either side of the flight, begun from the outside edge,
        // and the flight is a chord of the bend that touches the inside edge at its middle
        for i in [a - 60, b + 80] {
            assert!((plain.nodes[i].radius - 193.0).abs() < 4.0 && best.nodes[i].radius > 80.0 && best.nodes[i].radius < 175.0, "node {i}: {} for {}", best.nodes[i].radius, plain.nodes[i].radius);
        }
        for i in [a - 125, b + 125] {
            assert!(best.nodes[i].w_left < LINE_MARGIN.get() + 1.0 && plain.nodes[i].w_right < LINE_MARGIN.get() + 0.5, "node {i}: {:?} for {:?}", best.nodes[i], plain.nodes[i]);
        }
        let mid = &best.nodes[(a + b) / 2];
        assert!(mid.radius == 0.0 && mid.w_right < LINE_MARGIN.get() + 0.5, "{mid:?}");
        for (i, q) in best.nodes.iter().enumerate() {
            // inside the road with the margin, and no kink: bends of one hand, none tighter than 80 m
            assert!(q.w_left >= LINE_MARGIN.get() - 1e-3 && q.w_right >= LINE_MARGIN.get() - 1e-3, "node {i}: {} {}", q.w_left, q.w_right);
            assert!(q.radius >= 0.0 && (q.radius == 0.0 || q.radius > 80.0), "node {i}: radius {}", q.radius);
        }
        // and the same to the bit a second time
        let again = solved_weighted(&line, &[], &[Zone { from: a, to: b }], 256.0).expect("long enough").line();
        assert!(best.nodes.iter().zip(&again.nodes).all(|(p, q)| (p.x.to_bits(), p.z.to_bits()) == (q.x.to_bits(), q.z.to_bits())));
    }

    #[test]
    fn a_hole_in_the_ring_is_filled() {
        // the same square with the last 50 nodes missing: a 50 m step back to node 0
        let all = square_nodes(200.0, 40.0);
        let line = ring(all, square(200.0, 40.0), 8.0, 8.0);
        let holed = RacingLine { nodes: line.nodes[..all - 50].to_vec(), corners: Vec::new() };
        let best = optimise(&holed, &[]);
        assert!(best.nodes.len() >= all - 3 && best.nodes.len() <= all + 3, "{} for {all}", best.nodes.len());
        // the file's nodes keep their numbers: node 100 is still on the first side
        assert!((best.nodes[100].x - line.nodes[100].x).abs() < 8.0 && (best.nodes[100].z - line.nodes[100].z).abs() < 1.0);
        // no step longer than a couple of metres anywhere round the ring
        let n = best.nodes.len();
        for i in 0..n {
            let (a, b) = (&best.nodes[i], &best.nodes[(i + 1) % n]);
            assert!((b.x - a.x).hypot(b.z - a.z) < 2.5, "step after node {i}");
        }
    }

    #[test]
    fn the_line_keeps_clear_of_an_obstacle() {
        // a cone 5 m inside the file's line at the apex of the first corner, where the free line cuts in by 6 m
        let line = ring(square_nodes(200.0, 40.0), square(200.0, 40.0), 8.0, 8.0);
        let free = optimise(&line, &[]);
        let k = 350;
        let q = &line.nodes[k];
        let right = (q.dir[2], -q.dir[0]);
        let cone = Obstacle { x: q.x + 5.0 * right.0, z: q.z + 5.0 * right.1, radius: 0.3 };
        let gap = |l: &RacingLine| l.nodes[k - 8..k + 8].iter().map(|p| (cone.x - p.x).hypot(cone.z - p.z)).fold(f32::MAX, f32::min);
        assert!(gap(&free) < 1.5, "the free line does not pass the cone closely: {}", gap(&free));
        let best = optimise(&line, &[cone]);
        assert!(gap(&best) >= cone.radius + LINE_MARGIN.get() - 0.05, "{}", gap(&best));
        // one on the file's own path changes nothing
        let on = Obstacle { x: q.x + 0.5 * right.0, z: q.z + 0.5 * right.1, radius: 0.3 };
        let same = optimise(&line, &[on]);
        assert_eq!(same.nodes[k].x.to_bits(), free.nodes[k].x.to_bits());
    }

    #[test]
    fn a_short_line_is_left_alone() {
        let line = ring(20, |i| (i as f32, 0.0), 5.0, 5.0);
        assert_eq!(optimise(&line, &[]).nodes.len(), 20);
    }
}
