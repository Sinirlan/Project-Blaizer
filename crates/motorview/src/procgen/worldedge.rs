//! REMASTER World Editor: the original world's open edge as a graph (#791 phase 4, 12-world-fill 12.23.3), for the
//! ground magnet (a point lands on the edge) and the Ground tool's "From edge" strip (a row of quads pulled out from a
//! stretch of edge). Pure, game space; the editor builds one graph per scene from `fill::open_edges_sided`.

use super::groundmesh::{self as gm, Point};
use glam::Vec3;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

motor_tune::tunable! {
    /// World Editor (#791): how far below the original world's edge a ground point snapped onto it (magnet, From edge) is pinned, so the two surfaces meet without z-fighting along the seam [design choice: the old skirt's seam offset].
    /// range: 0..1
    /// unit: m
    /// area: World Editor
    pub EDGE_SEAM: f32 = 0.05;
}

motor_tune::tunable! {
    /// World Editor (#791): the longest side of a From-edge strip's quads along the edge; longer stretches of world edge are split.
    /// range: 0.5..50
    /// unit: m
    /// area: World Editor
    pub STRIP_STEP: f32 = 4.0;
}

motor_tune::tunable! {
    /// World Editor (#796): a From-edge strip's outward direction is taken across this share of the strip's width on each side along the edge, so a small step in the world edge moves the far row by about the step and not by the width; 0 = every point's own mitred direction (the old strip, spikes at steps) [design choice].
    /// range: 0..2
    /// unit: x width
    /// area: World Editor
    pub STRIP_SMOOTH: f32 = 0.5;
}

/// A world-edge corner wins over the point on the edge within this many pixels of the cursor.
pub const SNAP_END_PX: f32 = 6.0;
/// A From-edge strip's width range, metres [design choice: no inward strips, no runaway ones].
pub const STRIP_WIDTH: (f32, f32) = (1.0, 500.0);
/// The longest a mitred outward normal gets at a sharp corner (shares of the width).
const MITRE_MAX: f32 = 2.0;

/// The open edge of the original world: welded points, each edge's two points and outward side (unit XZ), and each
/// point's (neighbour, edge) pairs.
#[derive(Default)]
pub struct EdgeGraph {
    pub pts: Vec<Vec3>,
    pub edges: Vec<[u32; 2]>,
    pub out: Vec<Vec3>,
    adj: Vec<Vec<(u32, u32)>>,
}

/// A point on the graph: an edge and the share along it from its first point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct EdgeAt {
    pub edge: u32,
    pub t: f32,
}

/// A chain point: its place and its own outward direction (mitred at a corner). `strip` smooths these over the width
/// (`outward`).
pub type ChainPoint = (Vec3, Vec3);

/// `n` mitred between the unit sides `a` and `b`: as long as it must be for the width to hold, at most `MITRE_MAX`.
fn mitre(a: Vec3, b: Vec3) -> Vec3 {
    let n = (a + b).with_y(0.0).normalize_or(a);
    let c = n.dot(a).max(1.0 / MITRE_MAX);
    n / c
}

impl EdgeGraph {
    /// The graph of `edges` (game space: each edge's ends and its outward side), welded on a 1 cm grid as
    /// `fill::largest_loop` does.
    pub fn new(edges: &[([Vec3; 2], Vec3)]) -> Self {
        let segs: Vec<[Vec3; 2]> = edges.iter().map(|e| e.0).collect();
        let (pts, ends, _) = super::fill::weld_graph(&segs);
        let mut adj = vec![Vec::new(); pts.len()];
        for (k, &[a, b]) in ends.iter().enumerate() {
            adj[a].push((b as u32, k as u32));
            adj[b].push((a as u32, k as u32));
        }
        let edges_ = ends.iter().map(|&[a, b]| [a as u32, b as u32]).collect();
        Self { pts, edges: edges_, out: edges.iter().map(|e| e.1.with_y(0.0).normalize_or_zero()).collect(), adj }
    }

    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }

    /// Edge `k`'s two ends.
    pub fn seg(&self, k: u32) -> [Vec3; 2] {
        self.edges[k as usize].map(|i| self.pts[i as usize])
    }

    pub fn at(&self, e: EdgeAt) -> Vec3 {
        let [a, b] = self.seg(e.edge);
        a.lerp(b, e.t)
    }

    /// The point of the graph nearest `p` on the plan (its height is ignored: `--world-strip` gives x and z).
    pub fn nearest(&self, p: Vec3) -> Option<EdgeAt> {
        let p = p.with_y(0.0);
        (0..self.edges.len() as u32)
            .map(|k| {
                let [a, b] = self.seg(k).map(|q| q.with_y(0.0));
                let v = b - a;
                let t = if v.length_squared() < 1e-12 { 0.0 } else { ((p - a).dot(v) / v.length_squared()).clamp(0.0, 1.0) };
                (EdgeAt { edge: k, t }, p.distance_squared(a + v * t))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|x| x.0)
    }

    /// The point of the graph under the cursor: the edge nearest on screen within `pick_px`, at its corner within
    /// `SNAP_END_PX`, else at its point nearest the mouse ray.
    pub fn snap(&self, project: &dyn Fn(Vec3) -> Option<(f32, f32)>, cursor: (f32, f32), ray: (Vec3, Vec3), pick_px: f32) -> Option<EdgeAt> {
        let dist = |q: (f32, f32)| (q.0 - cursor.0).hypot(q.1 - cursor.1);
        let (k, _) = (0..self.edges.len() as u32)
            .filter_map(|k| {
                let [a, b] = self.seg(k);
                Some((k, gm::seg_px(cursor, project(a)?, project(b)?)))
            })
            .filter(|h| h.1 <= pick_px)
            .min_by(|x, y| x.1.total_cmp(&y.1))?;
        let [a, b] = self.seg(k);
        let ends = [(0.0, project(a).map_or(f32::MAX, dist)), (1.0, project(b).map_or(f32::MAX, dist))];
        let end = ends.into_iter().filter(|e| e.1 <= SNAP_END_PX).min_by(|x, y| x.1.total_cmp(&y.1));
        Some(EdgeAt { edge: k, t: end.map_or_else(|| gm::ray_seg_t(ray, a, b), |e| e.0) })
    }

    /// The shortest way along the graph from `a` to `b` (the shorter way round a loop), each point with its outward
    /// direction; `None` when they are not on one chain or are the same point.
    pub fn chain(&self, a: EdgeAt, b: EdgeAt) -> Option<Vec<ChainPoint>> {
        let (pa, pb) = (self.at(a), self.at(b));
        let (oa, ob) = (self.out[a.edge as usize], self.out[b.edge as usize]);
        if a.edge == b.edge {
            return (pa.distance(pb) > 0.01).then(|| vec![(pa, oa), (pb, ob)]);
        }
        // Dijkstra from a's two ends (each at its distance from a) to b's two ends
        let n = self.pts.len();
        let mut dist = vec![f32::INFINITY; n];
        // the point and edge each point is reached by
        let mut prev: Vec<Option<(u32, u32)>> = vec![None; n];
        let mut heap = BinaryHeap::new();
        for v in self.edges[a.edge as usize] {
            let d = pa.distance(self.pts[v as usize]);
            if d < dist[v as usize] {
                dist[v as usize] = d;
                heap.push(Reverse((d.to_bits(), v)));
            }
        }
        let targets = self.edges[b.edge as usize];
        let mut settled = 0;
        while let Some(Reverse((d, v))) = heap.pop() {
            let d = f32::from_bits(d);
            if d > dist[v as usize] {
                continue;
            }
            if targets.contains(&v) {
                settled += 1;
                if settled == 2 {
                    break;
                }
            }
            for &(w, e) in &self.adj[v as usize] {
                let nd = d + self.pts[v as usize].distance(self.pts[w as usize]);
                if nd < dist[w as usize] {
                    (dist[w as usize], prev[w as usize]) = (nd, Some((v, e)));
                    heap.push(Reverse((nd.to_bits(), w)));
                }
            }
        }
        let end = targets.into_iter().map(|v| (v, dist[v as usize] + self.pts[v as usize].distance(pb))).filter(|x| x.1.is_finite()).min_by(|x, y| x.1.total_cmp(&y.1))?.0;
        // walk back from the end: the path's points and the edge leading into each (a's edge into the first)
        let (mut verts, mut ins, mut cur) = (vec![end], Vec::new(), end);
        while let Some((p, e)) = prev[cur as usize] {
            ins.push(e);
            verts.push(p);
            cur = p;
        }
        ins.push(a.edge);
        verts.reverse();
        ins.reverse();
        let mut out = vec![(pa, oa)];
        for (i, &v) in verts.iter().enumerate() {
            let e_out = ins.get(i + 1).copied().unwrap_or(b.edge);
            out.push((self.pts[v as usize], mitre(self.out[ins[i] as usize], self.out[e_out as usize])));
        }
        out.push((pb, ob));
        out.dedup_by(|x, y| x.0.distance(y.0) < 0.01);
        (out.len() >= 2).then_some(out)
    }
}

/// How far out along the chain point nearest `hit` (plan distance) the cursor lies, the strip's width, clamped to
/// `STRIP_WIDTH`. The direction is the one `strip` draws that point with, taken at the width the first guess gives.
pub fn strip_width(chain: &[ChainPoint], hit: Vec3) -> f32 {
    let d2 = |p: Vec3| p.with_y(0.0).distance_squared(hit.with_y(0.0));
    let Some(k) = (0..chain.len()).min_by(|&a, &b| d2(chain[a].0).total_cmp(&d2(chain[b].0))) else { return STRIP_WIDTH.0 };
    let clamp = |w: f32| w.clamp(STRIP_WIDTH.0, STRIP_WIDTH.1);
    let along = |n: Vec3| (hit - chain[k].0).with_y(0.0).dot(n);
    let w1 = clamp(along(chain[k].1.normalize_or_zero()));
    clamp(along(outward(chain, w1)[k].normalize_or_zero()))
}

/// The outward direction of every row point for a strip `width` wide [design choice, #796]: the normal of the edge's chord
/// across `STRIP_SMOOTH` x width either side of the point (the length-weighted mean of the sides in that stretch), unit
/// length. A step shorter than the width then moves the far row by about the step, not by the width times its corner.
/// A point whose chord is degenerate or turns against its own side (a U-bend shorter than the stretch) keeps its own
/// direction; `STRIP_SMOOTH` 0 keeps every point's own mitred direction (the old strip).
pub fn outward(row: &[ChainPoint], width: f32) -> Vec<Vec3> {
    let h = STRIP_SMOOTH.get() * width;
    if h <= 0.0 || row.len() < 2 {
        return row.iter().map(|c| c.1).collect();
    }
    let left = |v: Vec3| Vec3::new(v.z, 0.0, -v.x);
    // the stretch length up to each point (plan), and the chain's side: the sides' vote, weighted by segment length
    let mut s = vec![0.0f32];
    let mut vote = 0.0;
    for w in row.windows(2) {
        let seg = (w[1].0 - w[0].0).with_y(0.0);
        s.push(s[s.len() - 1] + seg.length());
        vote += left(seg).dot(w[0].1 + w[1].1);
    }
    let sign = if vote < 0.0 { -1.0 } else { 1.0 };
    let total = s[s.len() - 1];
    let at = |d: f32| {
        let d = d.clamp(0.0, total);
        let i = s.partition_point(|&x| x <= d).clamp(1, row.len() - 1);
        let t = if s[i] > s[i - 1] { (d - s[i - 1]) / (s[i] - s[i - 1]) } else { 0.0 };
        row[i - 1].0.lerp(row[i].0, t).with_y(0.0)
    };
    (0..row.len())
        .map(|i| {
            let own = row[i].1.with_y(0.0).normalize_or_zero();
            let chord = at(s[i] + h) - at(s[i] - h);
            let n = left(chord) * sign;
            if chord.length() < 0.01 || n.normalize_or_zero().dot(own) <= 0.0 {
                own
            } else {
                n.normalize()
            }
        })
        .collect()
}

/// The chain's points with every stretch longer than `STRIP_STEP` split evenly (the split points face their stretch's
/// own side).
pub fn resample(chain: &[ChainPoint]) -> Vec<ChainPoint> {
    let step = STRIP_STEP.get().max(0.1);
    let mut out: Vec<ChainPoint> = Vec::new();
    for w in chain.windows(2) {
        let ((a, na), (b, nb)) = (w[0], w[1]);
        out.push((a, na));
        let len = (b - a).with_y(0.0).length();
        let k = (len / step).ceil() as usize;
        let side = Vec3::new(b.z - a.z, 0.0, a.x - b.x).normalize_or_zero();
        let side = if side.dot(na + nb) < 0.0 { -side } else { side };
        for j in 1..k {
            out.push((a.lerp(b, j as f32 / k as f32), side));
        }
    }
    out.extend(chain.last().copied());
    out
}

/// A From-edge strip: the inner row on the chain (`resample`d), pinned `EDGE_SEAM` below it; the outer row `width` out
/// along each point's `outward` direction at the same heights; one quad per stretch. Points: inner row, then outer row.
pub fn strip(chain: &[ChainPoint], width: f32) -> (Vec<Point>, Vec<Vec<u32>>) {
    let row = resample(chain);
    let n = row.len() as u32;
    let seam = EDGE_SEAM.get();
    let inner = row.iter().map(|(p, _)| ([p.x, p.z], Some(p.y - seam)));
    let dirs = outward(&row, width);
    let outer = row.iter().zip(&dirs).map(|((p, _), d)| ([p.x + d.x * width, p.z + d.z * width], Some(p.y - seam)));
    let points = inner.chain(outer).collect();
    let faces = (0..n.saturating_sub(1)).map(|i| vec![i, i + 1, n + i + 1, n + i]).collect();
    (points, faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The open edge of a 20 x 20 m square of ground at height 2: its four sides, one edge each.
    fn square() -> EdgeGraph {
        // corners anticlockwise seen from above (x right, z forward)
        let c = [Vec3::new(0.0, 2.0, 0.0), Vec3::new(20.0, 2.0, 0.0), Vec3::new(20.0, 2.0, 20.0), Vec3::new(0.0, 2.0, 20.0)];
        let outs = [Vec3::NEG_Z, Vec3::X, Vec3::Z, Vec3::NEG_X];
        EdgeGraph::new(&(0..4).map(|k| ([c[k], c[(k + 1) % 4]], outs[k])).collect::<Vec<_>>())
    }

    #[test]
    fn open_edges_face_away_from_their_triangle() {
        use crate::scene::Vertex;
        let v = |x: f32, z: f32| Vertex { pos: [x, 0.0, z], ..bytemuck::Zeroable::zeroed() };
        // a quad of two triangles: its four sides are open, the diagonal is not
        let tris = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)];
        let sided = super::super::fill::open_edges_sided(&tris, true);
        assert_eq!(sided.len(), 4);
        for ([a, b], out) in sided {
            let mid = (a + b) * 0.5;
            // outward: away from the quad's centre
            assert!(out.dot(mid - Vec3::new(5.0, 0.0, 5.0)) > 0.0, "{a} {b} {out}");
            assert!((out.length() - 1.0).abs() < 1e-5 && out.y == 0.0);
        }
        assert_eq!(super::super::fill::open_edges(&tris).len(), 4);
    }

    #[test]
    fn nearest_point_and_snapping_corners() {
        let g = square();
        let e = g.nearest(Vec3::new(10.0, 5.0, -3.0)).unwrap();
        assert!(g.at(e).distance(Vec3::new(10.0, 2.0, 0.0)) < 1e-4);
        // a top-down view: 10 px per metre, the cursor straight above
        let project = |p: Vec3| Some((p.x * 10.0, p.z * 10.0));
        let ray = |x: f32, z: f32| (Vec3::new(x, 100.0, z), Vec3::NEG_Y);
        let s = g.snap(&project, (100.0, 5.0), ray(10.0, 0.5), 12.0).unwrap();
        assert!(g.at(s).distance(Vec3::new(10.0, 2.0, 0.0)) < 1e-3, "on the side: {:?}", g.at(s));
        // within 6 px of a corner: the corner
        let s = g.snap(&project, (196.0, 3.0), ray(19.6, 0.3), 12.0).unwrap();
        assert!(g.at(s).distance(Vec3::new(20.0, 2.0, 0.0)) < 1e-4);
        assert!(g.snap(&project, (100.0, 100.0), ray(10.0, 10.0), 12.0).is_none(), "the middle is far from every edge");
    }

    #[test]
    fn chains_go_the_shorter_way_round() {
        let g = square();
        let a = g.nearest(Vec3::new(5.0, 2.0, 0.0)).unwrap();
        let b = g.nearest(Vec3::new(0.0, 2.0, 5.0)).unwrap();
        let c = g.chain(a, b).unwrap();
        let places: Vec<Vec3> = c.iter().map(|p| p.0).collect();
        // round the corner at the origin, not the other three
        assert_eq!(places, vec![Vec3::new(5.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 5.0)]);
        // the corner's direction is mitred out between -z and -x
        let n = c[1].1;
        assert!(n.x < 0.0 && n.z < 0.0 && (n.length() - 2f32.sqrt()).abs() < 1e-4, "{n}");
        // the other way: b to a goes back the same short way
        assert_eq!(g.chain(b, a).unwrap().len(), 3);
        // one edge: straight
        let d = g.nearest(Vec3::new(15.0, 2.0, 0.0)).unwrap();
        assert_eq!(g.chain(a, d).unwrap().len(), 2);
        assert!(g.chain(a, a).is_none());
    }

    #[test]
    fn two_loops_do_not_join() {
        let sq = |x0: f32| -> Vec<([Vec3; 2], Vec3)> {
            let c = [Vec3::new(x0, 0.0, 0.0), Vec3::new(x0 + 10.0, 0.0, 0.0), Vec3::new(x0 + 10.0, 0.0, 10.0), Vec3::new(x0, 0.0, 10.0)];
            (0..4).map(|k| ([c[k], c[(k + 1) % 4]], Vec3::X)).collect()
        };
        let g = EdgeGraph::new(&[sq(0.0), sq(100.0)].concat());
        let (a, b) = (g.nearest(Vec3::new(5.0, 0.0, 0.0)).unwrap(), g.nearest(Vec3::new(105.0, 0.0, 0.0)).unwrap());
        assert!(g.chain(a, b).is_none());
    }

    #[test]
    fn a_strip_meets_the_edge_and_reaches_out() {
        let g = square();
        let a = g.nearest(Vec3::new(1.0, 2.0, 0.0)).unwrap();
        let b = g.nearest(Vec3::new(19.0, 2.0, 0.0)).unwrap();
        let c = g.chain(a, b).unwrap();
        assert_eq!(strip_width(&c, Vec3::new(10.0, 0.0, -7.5)), 7.5);
        assert_eq!(strip_width(&c, Vec3::new(10.0, 0.0, 3.0)), STRIP_WIDTH.0, "no inward strip");
        let (pts, faces) = strip(&c, 6.0);
        // 18 m along the edge: five stretches of 3.6 m, six points a row
        assert_eq!(pts.len(), 12);
        assert_eq!(faces.len(), 5);
        let n = pts.len() / 2;
        for i in 0..n {
            let (inner, outer) = (pts[i], pts[n + i]);
            assert_eq!(inner.0[1], 0.0, "the inner row is on the edge");
            assert!((inner.1.unwrap() - (2.0 - EDGE_SEAM.get())).abs() < 1e-6, "pinned below the edge");
            assert_eq!(outer.1, inner.1);
            assert!((outer.0[1] + 6.0).abs() < 1e-5 && (outer.0[0] - inner.0[0]).abs() < 1e-5, "{outer:?}");
        }
        for w in pts[..n].windows(2) {
            assert!((w[1].0[0] - w[0].0[0]).abs() <= STRIP_STEP.get() + 1e-4);
        }
        assert!(faces.iter().all(|f| f.len() == 4 && f.iter().all(|&v| (v as usize) < pts.len())));
    }

    /// The signed areas (plan, x right, z forward) of a strip's quads.
    fn areas(pts: &[Point], faces: &[Vec<u32>]) -> Vec<f32> {
        faces
            .iter()
            .map(|f| {
                let q: Vec<[f32; 2]> = f.iter().map(|&i| pts[i as usize].0).collect();
                (0..4).map(|k| q[k][0] * q[(k + 1) % 4][1] - q[(k + 1) % 4][0] * q[k][1]).sum::<f32>() * 0.5
            })
            .collect()
    }

    #[test]
    fn a_step_in_the_edge_does_not_throw_the_outer_row() {
        // #796: a 200 m edge along x, outward -z, with a 1 m bump (two 45 degree corners) like the track-2 pit-road rim
        let p = |x: f32, z: f32| Vec3::new(x, 1.0, z);
        let pts = [p(0.0, 0.0), p(100.0, 0.0), p(101.0, 1.0), p(102.0, 0.0), p(200.0, 0.0)];
        let outs = [Vec3::NEG_Z, Vec3::new(1.0, 0.0, -1.0).normalize(), Vec3::new(-1.0, 0.0, -1.0).normalize(), Vec3::NEG_Z];
        let g = EdgeGraph::new(&(0..4).map(|k| ([pts[k], pts[k + 1]], outs[k])).collect::<Vec<_>>());
        let c = g.chain(g.nearest(p(0.0, 0.0)).unwrap(), g.nearest(p(200.0, 0.0)).unwrap()).unwrap();
        for width in [20.0, 300.0] {
            let (pts, faces) = strip(&c, width);
            let n = pts.len() / 2;
            for i in 0..n {
                let (inner, outer) = (pts[i].0, pts[n + i].0);
                assert!((outer[1] + width).abs() < 0.01 * width + 1.5, "width {width}: outer {outer:?} for inner {inner:?}");
                assert!((outer[0] - inner[0]).abs() < 0.01 * width + 1.5, "width {width}: outer {outer:?} for inner {inner:?}");
            }
            let a = areas(&pts, &faces);
            assert!(a.iter().all(|&x| x < 0.0), "width {width}: a quad folds: {a:?}");
        }
        // STRIP_SMOOTH 0 is the old strip: the corners' own mitred directions
        let own: Vec<Vec3> = outward(&c, 0.0);
        assert_eq!(own, c.iter().map(|x| x.1).collect::<Vec<_>>());
    }

    #[test]
    fn a_strip_round_a_square_corner_has_no_fold() {
        let g = square();
        let a = g.nearest(Vec3::new(5.0, 2.0, 0.0)).unwrap();
        let b = g.nearest(Vec3::new(0.0, 2.0, 5.0)).unwrap();
        let c = g.chain(a, b).unwrap();
        let (pts, faces) = strip(&c, 6.0);
        let n = pts.len() / 2;
        let a = areas(&pts, &faces);
        assert!(a.iter().all(|&x| x < 0.0) || a.iter().all(|&x| x > 0.0), "{a:?}");
        for i in 0..n {
            // every outer point is out of the edge and no further than the width from the nearest edge point
            let o = pts[n + i].0;
            let d = (o[0].min(0.0)).hypot(o[1].min(0.0));
            assert!(d > 3.0 && d <= 6.0 + 1e-3, "outer {o:?} is {d} m out");
        }
    }
}
