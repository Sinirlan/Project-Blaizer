//! REMASTER World Editor ground meshes (#791 phase 2, 12-world-fill 12.23): the topology a ground piece's `points` and
//! `faces` (index rings into the points) need for the Edit Mesh mode: edges, delete, dissolve, the selection converted
//! between vertex, edge and face mode, and the picking and moving maths. Pure, game space.
//!
//! A ring list here is always explicit: `rings` turns the file's "no `Face` words" (one face of all points in order)
//! into that face, `pack` turns it back, so an untouched outline is written as it was read.

use glam::Vec3;

/// One ground point: plan position and the pinned height (`None`: draped on the world).
pub type Point = ([f32; 2], Option<f32>);

/// The faces as explicit rings (`fill::ground_faces`: no faces = one face of all points; bad faces dropped).
pub fn rings(n: usize, faces: &[Vec<u32>]) -> Vec<Vec<u32>> {
    super::fill::ground_faces(n, faces).into_iter().map(|f| f.into_iter().map(|i| i as u32).collect()).collect()
}

/// Rings back to the file form: one face of all `n` points in order is stored as no faces.
pub fn pack(n: usize, rings: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let outline = rings.len() == 1 && rings[0].len() == n && rings[0].iter().enumerate().all(|(i, &v)| v as usize == i);
    if outline { Vec::new() } else { rings }
}

/// The edges of one ring, (low, high) each.
pub fn ring_edges(r: &[u32]) -> impl Iterator<Item = [u32; 2]> + '_ {
    (0..r.len()).map(move |k| {
        let (a, b) = (r[k], r[(k + 1) % r.len()]);
        [a.min(b), a.max(b)]
    })
}

/// Every edge once, (low, high), in the order the rings first name them.
pub fn edges(rings: &[Vec<u32>]) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for e in rings.iter().flat_map(|r| ring_edges(r)) {
        if !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

/// Drop the points no ring uses and renumber the rings.
fn compact<P: Clone>(points: &[P], rings: Vec<Vec<u32>>) -> (Vec<P>, Vec<Vec<u32>>) {
    let mut used = vec![false; points.len()];
    for &v in rings.iter().flatten() {
        used[v as usize] = true;
    }
    // the kept points stay in their old order
    let mut map = vec![0u32; points.len()];
    let mut pts = Vec::new();
    for (i, p) in points.iter().enumerate().filter(|&(i, _)| used[i]) {
        map[i] = pts.len() as u32;
        pts.push(p.clone());
    }
    (pts, rings.into_iter().map(|r| r.into_iter().map(|v| map[v as usize]).collect()).collect())
}

/// The result of a delete or dissolve: the new points and rings, or `None` when no face would be left.
pub type Edit<P> = Option<(Vec<P>, Vec<Vec<u32>>)>;

fn keep_faces<P: Clone>(points: &[P], rings: &[Vec<u32>], drop: impl Fn(usize, &[u32]) -> bool) -> Edit<P> {
    let kept: Vec<Vec<u32>> = rings.iter().enumerate().filter(|(i, r)| !drop(*i, r)).map(|(_, r)| r.clone()).collect();
    (!kept.is_empty()).then(|| compact(points, kept))
}

/// Delete vertices: the faces that use any of them go, then the points no face uses.
pub fn delete_verts<P: Clone>(points: &[P], rings: &[Vec<u32>], sel: &[u32]) -> Edit<P> {
    keep_faces(points, rings, |_, r| r.iter().any(|v| sel.contains(v)))
}

/// Delete edges: the faces that have any of them go, then the points no face uses.
pub fn delete_edges<P: Clone>(points: &[P], rings: &[Vec<u32>], sel: &[[u32; 2]]) -> Edit<P> {
    keep_faces(points, rings, |_, r| ring_edges(r).any(|e| sel.contains(&e)))
}

/// Delete faces (indices into `rings`), then the points no face uses.
pub fn delete_faces<P: Clone>(points: &[P], rings: &[Vec<u32>], sel: &[usize]) -> Edit<P> {
    keep_faces(points, rings, |i, _| sel.contains(&i))
}

/// Dissolve one vertex, as Blender's "dissolve vertices": the faces round it become one face without it when they chain
/// edge to edge (an inner vertex's closed fan, a border vertex's open one); otherwise it is only taken out of each ring.
/// A ring left with fewer than 3 corners goes.
fn dissolve_one(rings: &mut Vec<Vec<u32>>, v: u32) {
    let at: Vec<usize> = (0..rings.len()).filter(|&i| rings[i].contains(&v)).collect();
    if at.is_empty() {
        return;
    }
    // each face's way round from the corner after `v` to the one before it
    let paths: Vec<Vec<u32>> = at
        .iter()
        .map(|&i| {
            let r = &rings[i];
            let k = r.iter().position(|&x| x == v).unwrap_or(0);
            (1..r.len()).map(|s| r[(k + s) % r.len()]).collect()
        })
        .collect();
    let merged = (at.len() > 1).then(|| chain(&paths)).flatten();
    let mut out: Vec<Vec<u32>> = Vec::with_capacity(rings.len());
    for (i, r) in rings.iter().enumerate() {
        match at.iter().position(|&j| j == i) {
            None => out.push(r.clone()),
            Some(0) if merged.is_some() => out.push(merged.clone().unwrap_or_default()),
            Some(_) if merged.is_some() => {}
            Some(_) => out.push(r.iter().copied().filter(|&x| x != v).collect()),
        }
    }
    out.retain(|r| r.len() >= 3);
    *rings = out;
}

/// The paths joined end to start into one ring (each joint once), when every path links into a single chain.
fn chain(paths: &[Vec<u32>]) -> Option<Vec<u32>> {
    let n = paths.len();
    // the chain starts at a path no other path leads into (an open fan), else anywhere (a closed one)
    let start = (0..n).find(|&i| !paths.iter().any(|q| q.last() == paths[i].first())).unwrap_or(0);
    let mut used = vec![false; n];
    let mut ring = paths[start].clone();
    used[start] = true;
    for _ in 1..n {
        let end = *ring.last()?;
        let next = (0..n).find(|&j| !used[j] && paths[j].first() == Some(&end))?;
        used[next] = true;
        ring.extend_from_slice(&paths[next][1..]);
    }
    // a closed fan ends where it began
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    let mut seen = ring.clone();
    seen.sort_unstable();
    seen.dedup();
    (seen.len() == ring.len() && ring.len() >= 3).then_some(ring)
}

/// Dissolve vertices one after the other (`dissolve_one`), then drop the points no face uses.
pub fn dissolve_verts<P: Clone>(points: &[P], rings: &[Vec<u32>], sel: &[u32]) -> Edit<P> {
    let mut r = rings.to_vec();
    for &v in sel {
        dissolve_one(&mut r, v);
    }
    (!r.is_empty()).then(|| compact(points, r))
}

/// The vertices of edges / faces, sorted, each once.
pub fn verts_of_edges(sel: &[[u32; 2]]) -> Vec<u32> {
    let mut v: Vec<u32> = sel.iter().flatten().copied().collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn verts_of_faces(rings: &[Vec<u32>], sel: &[usize]) -> Vec<u32> {
    let mut v: Vec<u32> = sel.iter().filter_map(|&f| rings.get(f)).flatten().copied().collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The edges / faces whose every vertex is in `verts` (Blender's selection carried to another mode).
pub fn edges_within(rings: &[Vec<u32>], verts: &[u32]) -> Vec<[u32; 2]> {
    edges(rings).into_iter().filter(|e| e.iter().all(|v| verts.contains(v))).collect()
}

pub fn faces_within(rings: &[Vec<u32>], verts: &[u32]) -> Vec<usize> {
    (0..rings.len()).filter(|&f| rings[f].iter().all(|v| verts.contains(v))).collect()
}

/// The points in game space: a draped point at `draped[i]` (its meshed height), 0 without one.
pub fn positions(points: &[Point], draped: &[f32]) -> Vec<Vec3> {
    points.iter().enumerate().map(|(i, &([x, z], y))| Vec3::new(x, y.unwrap_or_else(|| draped.get(i).copied().unwrap_or(0.0)), z)).collect()
}

/// `points` with each selected one moved by `f` (applied to its `positions` place `at`). A draped point stays draped
/// unless `pin` (the change has a vertical part), then it takes the new height; a pinned one keeps being pinned.
pub fn transform(points: &[Point], at: &[Vec3], sel: &[u32], pin: bool, f: impl Fn(Vec3) -> Vec3) -> Vec<Point> {
    let mut out = points.to_vec();
    for &i in sel {
        let (Some(q), Some(&p)) = (out.get_mut(i as usize), at.get(i as usize)) else { continue };
        let to = f(p);
        q.0 = [to.x, to.z];
        if q.1.is_some() || pin {
            q.1 = Some(to.y);
        }
    }
    out
}

/// Pixel distance from `p` to the segment `a`-`b`.
pub fn seg_px(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (ab, ap) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let len2 = ab.0 * ab.0 + ab.1 * ab.1;
    let t = if len2 < 1e-6 { 0.0 } else { ((ap.0 * ab.0 + ap.1 * ab.1) / len2).clamp(0.0, 1.0) };
    (p.0 - (a.0 + ab.0 * t)).hypot(p.1 - (a.1 + ab.1 * t))
}

/// The ray's distance to triangle `t` (either side), Möller–Trumbore.
pub fn ray_tri(o: Vec3, d: Vec3, t: [Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = o - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let dist = e2.dot(q) / det;
    ((0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && dist > 0.0).then_some(dist)
}

/// The nearest face the ray hits, each ring cut into triangles by `fill::triangulate` on its plan: (face, distance).
pub fn pick_face(rings: &[Vec<u32>], at: &[Vec3], ray: (Vec3, Vec3)) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (f, r) in rings.iter().enumerate() {
        let corners: Vec<Vec3> = r.iter().filter_map(|&v| at.get(v as usize).copied()).collect();
        if corners.len() != r.len() {
            continue;
        }
        let plan: Vec<[f32; 2]> = corners.iter().map(|c| [c.x, c.z]).collect();
        for t in super::fill::triangulate(&plan) {
            if let Some(d) = ray_tri(ray.0, ray.1, t.map(|i| corners[i])).filter(|&d| best.is_none_or(|b| d < b.1)) {
                best = Some((f, d));
            }
        }
    }
    best
}

/// A new point at `t` along `a`-`b` (#791 phase 3): pinned at the interpolated height when both ends are pinned, else
/// draped [design choice, the story's rule for a new vertex].
pub fn edge_point(a: &Point, b: &Point, t: f32) -> Point {
    let xz = [a.0[0] + (b.0[0] - a.0[0]) * t, a.0[1] + (b.0[1] - a.0[1]) * t];
    (xz, a.1.zip(b.1).map(|(ya, yb)| ya + (yb - ya) * t))
}

/// Put `p` (a new last point) on edge `e`, into every ring that has the edge, so the faces on both sides share it (no
/// T-junction crack). Its index.
pub fn insert_on_edge<P>(points: &mut Vec<P>, rings: &mut [Vec<u32>], e: [u32; 2], p: P) -> u32 {
    let v = points.len() as u32;
    points.push(p);
    for r in rings.iter_mut() {
        let n = r.len();
        if let Some(k) = (0..n).find(|&k| {
            let (a, b) = (r[k], r[(k + 1) % n]);
            [a.min(b), a.max(b)] == e
        }) {
            r.insert(k + 1, v);
        }
    }
    v
}

/// The sign of the turn p -> q -> r, 0 within a tolerance of the lengths (a point on a line is on it).
fn turn(p: [f32; 2], q: [f32; 2], r: [f32; 2]) -> i8 {
    let (u, w) = ([q[0] - p[0], q[1] - p[1]], [r[0] - p[0], r[1] - p[1]]);
    let c = u[0] * w[1] - u[1] * w[0];
    let tol = 1e-5 * u[0].hypot(u[1]) * w[0].hypot(w[1]);
    if c > tol {
        1
    } else if c < -tol {
        -1
    } else {
        0
    }
}

/// Whether `p` lies inside the polygon (even-odd).
fn inside(poly: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut odd = false;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// Split face `f` along the chord `a`-`b`: `f` keeps the corners from `a` to `b`, the rest becomes a new last face. False
/// (nothing changed) when `a` and `b` are not two corners of `f` that are not neighbours, or the chord leaves the face on
/// the plan (crosses a side, or runs outside a concave corner).
pub fn split(points: &[Point], rings: &mut Vec<Vec<u32>>, f: usize, a: u32, b: u32) -> bool {
    let Some(r) = rings.get(f) else { return false };
    let n = r.len();
    let (Some(i), Some(j)) = (r.iter().position(|&x| x == a), r.iter().position(|&x| x == b)) else { return false };
    if i == j || (i + 1) % n == j || (j + 1) % n == i {
        return false;
    }
    let plan = |v: u32| points.get(v as usize).map_or([0.0; 2], |p| p.0);
    let (pa, pb) = (plan(a), plan(b));
    let crosses = (0..n).any(|k| {
        let (u, w) = (r[k], r[(k + 1) % n]);
        if [u, w].iter().any(|x| *x == a || *x == b) {
            return false;
        }
        let (pu, pw) = (plan(u), plan(w));
        turn(pa, pb, pu) * turn(pa, pb, pw) < 0 && turn(pu, pw, pa) * turn(pu, pw, pb) < 0
    });
    let poly: Vec<[f32; 2]> = r.iter().map(|&v| plan(v)).collect();
    if crosses || !inside(&poly, [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5]) {
        return false;
    }
    let (lo, hi) = (i.min(j), i.max(j));
    let one: Vec<u32> = r[lo..=hi].to_vec();
    let other: Vec<u32> = r[hi..].iter().chain(&r[..=lo]).copied().collect();
    rings[f] = one;
    rings.push(other);
    true
}

/// A knife click: an existing vertex, or a point on edge `e` at `t` from its low corner to its high one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cut {
    Vert(u32),
    Edge([u32; 2], f32),
}

impl Cut {
    /// Whether ring `r` has it (the vertex as a corner, the edge as a side).
    pub fn on(&self, r: &[u32]) -> bool {
        match self {
            Cut::Vert(v) => r.contains(v),
            Cut::Edge(e, _) => ring_edges(r).any(|x| x == *e),
        }
    }

    /// Its place, from the points' places `at`.
    pub fn at(&self, at: &[Vec3]) -> Vec3 {
        let p = |v: u32| at.get(v as usize).copied().unwrap_or_default();
        match *self {
            Cut::Vert(v) => p(v),
            Cut::Edge([a, b], t) => p(a).lerp(p(b), t),
        }
    }
}

/// A knife's result: the new points (the edge cuts appended) and rings, the chain as point indices, and how many faces
/// it split off.
#[derive(Debug)]
pub struct Knifed {
    pub points: Vec<Point>,
    pub rings: Vec<Vec<u32>>,
    pub chain: Vec<u32>,
    pub split: usize,
}

/// The knife: every edge cut becomes a point on its edge (in both faces that share it), then the chain joins each click
/// to the next across one face, splitting it, as Blender's knife. The clicks must all lie on one face, and every chord
/// must stay inside it; `None` when no face takes the whole chain. A chord along an existing edge splits nothing. Two
/// cuts on one edge: the second is skipped (its edge was split by the first).
pub fn knife(points: &[Point], rings: &[Vec<u32>], cuts: &[Cut]) -> Option<Knifed> {
    let faces: Vec<usize> = (0..rings.len()).filter(|&f| cuts.iter().all(|c| c.on(&rings[f]))).collect();
    faces.into_iter().find_map(|f| knife_face(points, rings, f, cuts))
}

fn knife_face(points: &[Point], rings: &[Vec<u32>], f: usize, cuts: &[Cut]) -> Option<Knifed> {
    let (mut pts, mut rs) = (points.to_vec(), rings.to_vec());
    let mut chain: Vec<u32> = Vec::new();
    for c in cuts {
        let v = match *c {
            Cut::Vert(v) => v,
            Cut::Edge(e, t) => {
                if !rs.iter().any(|r| ring_edges(r).any(|x| x == e)) {
                    continue;
                }
                let p = edge_point(&pts[e[0] as usize], &pts[e[1] as usize], t);
                insert_on_edge(&mut pts, &mut rs, e, p)
            }
        };
        if chain.last() != Some(&v) {
            chain.push(v);
        }
    }
    // the face and the faces split off it so far: each chord cuts one of them
    let mut fam = vec![f];
    for w in chain.windows(2) {
        let e = [w[0].min(w[1]), w[0].max(w[1])];
        if fam.iter().any(|&g| ring_edges(&rs[g]).any(|x| x == e)) {
            continue;
        }
        let cand: Vec<usize> = fam.iter().copied().filter(|&g| rs[g].contains(&w[0]) && rs[g].contains(&w[1])).collect();
        if !cand.into_iter().any(|g| split(&pts, &mut rs, g, w[0], w[1])) {
            return None;
        }
        fam.push(rs.len() - 1);
    }
    Some(Knifed { points: pts, rings: rs, chain, split: fam.len() - 1 })
}

/// Subdivide: a midpoint on each edge of `sel` that exists (in both faces that share it). The new points and rings, and
/// the halves of the edges.
pub fn subdivide(points: &[Point], rings: &[Vec<u32>], sel: &[[u32; 2]]) -> (Vec<Point>, Vec<Vec<u32>>, Vec<[u32; 2]>) {
    let (mut pts, mut rs, mut halves) = (points.to_vec(), rings.to_vec(), Vec::new());
    for &e in sel {
        if !rs.iter().any(|r| ring_edges(r).any(|x| x == e)) {
            continue;
        }
        let p = edge_point(&pts[e[0] as usize], &pts[e[1] as usize], 0.5);
        let v = insert_on_edge(&mut pts, &mut rs, e, p);
        halves.extend([[e[0], v], [e[1], v]].map(|[a, b]| [a.min(b), a.max(b)]));
    }
    (pts, rs, halves)
}

/// The share `t` (0..1) of segment `a`-`b` at its point nearest the ray (`o`, `d`).
pub fn ray_seg_t((o, d): (Vec3, Vec3), a: Vec3, b: Vec3) -> f32 {
    let (v, w) = (b - a, o - a);
    let (dd, dv, vv, dw, vw) = (d.dot(d), d.dot(v), v.dot(v), d.dot(w), v.dot(w));
    let den = dd * vv - dv * dv;
    let t = if den.abs() < 1e-9 * dd * vv.max(1e-9) { vw / vv.max(1e-9) } else { (dd * vw - dv * dw) / den };
    t.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 x 3 grid of points (0..9, row by row, 10 m apart) as four quads round the middle point 4.
    fn grid() -> (Vec<u32>, Vec<Vec<u32>>) {
        ((0..9).collect(), vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![3, 4, 7, 6], vec![4, 5, 8, 7]])
    }

    #[test]
    fn an_outline_is_one_face_and_packs_back_to_none() {
        assert_eq!(rings(4, &[]), vec![vec![0, 1, 2, 3]]);
        assert!(pack(4, rings(4, &[])).is_empty());
        let two = vec![vec![0, 1, 2], vec![0, 2, 3]];
        assert_eq!(pack(4, two.clone()), two);
        // a single face in another order is not the outline
        assert_eq!(pack(3, vec![vec![0, 2, 1]]), vec![vec![0, 2, 1]]);
    }

    #[test]
    fn edges_are_unique_and_undirected() {
        let (_, r) = grid();
        let e = edges(&r);
        assert_eq!(e.len(), 12);
        assert!(e.contains(&[1, 4]) && e.contains(&[4, 7]));
        assert_eq!(e.iter().filter(|x| **x == [3, 4]).count(), 1);
    }

    #[test]
    fn delete_removes_the_faces_that_use_the_selection_and_their_loose_points() {
        let (p, r) = grid();
        // a corner vertex: its one quad goes, the other three stay; point 0 is gone, the rest renumbered down by one
        let (p2, r2) = delete_verts(&p, &r, &[0]).unwrap();
        assert_eq!(r2.len(), 3);
        assert_eq!(p2, (1..9).collect::<Vec<_>>());
        assert_eq!(r2[0], vec![0, 1, 4, 3]);
        // the middle vertex takes every face: nothing would be left
        assert!(delete_verts(&p, &r, &[4]).is_none());
        // an inner edge takes its two faces
        let (p3, r3) = delete_edges(&p, &r, &[[1, 4]]).unwrap();
        assert_eq!((p3.len(), r3.len()), (6, 2));
        // faces by index
        let (p4, r4) = delete_faces(&p, &r, &[0, 3]).unwrap();
        assert_eq!(r4.len(), 2);
        assert_eq!(p4, vec![1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn dissolving_an_inner_vertex_merges_its_fan_into_one_face() {
        let (p, r) = grid();
        let (p2, r2) = dissolve_verts(&p, &r, &[4]).unwrap();
        assert_eq!(r2.len(), 1);
        assert_eq!(p2, vec![0, 1, 2, 3, 5, 6, 7, 8]);
        // the outer ring of the grid, once round, in the faces' winding
        let ring: Vec<u32> = r2[0].iter().map(|&i| p2[i as usize]).collect();
        assert_eq!(ring.len(), 8);
        let k = ring.iter().position(|&v| v == 0).unwrap();
        let from0: Vec<u32> = (0..8).map(|s| ring[(k + s) % 8]).collect();
        assert_eq!(from0, vec![0, 1, 2, 5, 8, 7, 6, 3]);
    }

    #[test]
    fn dissolving_a_border_vertex_joins_its_faces_or_shortens_one_ring() {
        let (p, r) = grid();
        // point 1 sits on the border between quads 0 and 1: they become one hexagon-less-one
        let (p2, r2) = dissolve_verts(&p, &r, &[1]).unwrap();
        assert_eq!((p2.len(), r2.len()), (8, 3));
        let merged: Vec<u32> = r2[0].iter().map(|&i| p2[i as usize]).collect();
        assert_eq!(merged.len(), 5);
        assert!(!merged.contains(&1) && merged.contains(&0) && merged.contains(&2) && merged.contains(&4));
        // a lone outline corner: the polygon loses it and stays the outline
        let sq = rings(4, &[]);
        let (p3, r3) = dissolve_verts(&[0, 1, 2, 3], &sq, &[2]).unwrap();
        assert_eq!(p3, vec![0, 1, 3]);
        assert!(pack(3, r3).is_empty());
        // a triangle cannot lose a corner
        assert!(dissolve_verts(&[0, 1, 2], &rings(3, &[]), &[0]).is_none());
    }

    #[test]
    fn selection_carries_between_modes() {
        let (_, r) = grid();
        assert_eq!(edges_within(&r, &[0, 1, 4]), vec![[0, 1], [1, 4]]);
        assert_eq!(faces_within(&r, &[0, 1, 3, 4, 5]), vec![0]);
        assert_eq!(verts_of_faces(&r, &[0]), vec![0, 1, 3, 4]);
        assert_eq!(verts_of_edges(&[[1, 4], [0, 1]]), vec![0, 1, 4]);
    }

    #[test]
    fn transform_keeps_draped_points_draped_unless_pinned() {
        let pts: Vec<Point> = vec![([0.0, 0.0], None), ([10.0, 0.0], Some(5.0)), ([0.0, 10.0], None)];
        let at = positions(&pts, &[1.0, 99.0, 2.0]);
        assert_eq!(at[0], Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(at[1], Vec3::new(10.0, 5.0, 0.0));
        let moved = transform(&pts, &at, &[0, 1], false, |p| p + Vec3::new(1.0, 0.0, 2.0));
        assert_eq!(moved[0], ([1.0, 2.0], None));
        assert_eq!(moved[1], ([11.0, 2.0], Some(5.0)));
        assert_eq!(moved[2], pts[2]);
        let raised = transform(&pts, &at, &[0], true, |p| p + Vec3::Y * 3.0);
        assert_eq!(raised[0], ([0.0, 0.0], Some(4.0)));
    }

    /// The grid's points as ground points, 10 m apart, pinned at y = the point's index.
    fn grid_pts() -> Vec<Point> {
        (0..9).map(|i| ([(i % 3) as f32 * 10.0, (i / 3) as f32 * 10.0], Some(i as f32))).collect()
    }

    #[test]
    fn a_new_point_is_pinned_between_pinned_ends_else_draped() {
        let (a, b) = (([0.0, 0.0], Some(2.0)), ([10.0, 20.0], Some(6.0)));
        assert_eq!(edge_point(&a, &b, 0.25), ([2.5, 5.0], Some(3.0)));
        assert_eq!(edge_point(&a, &([10.0, 0.0], None), 0.5), ([5.0, 0.0], None));
    }

    #[test]
    fn a_point_on_a_shared_edge_goes_into_both_faces() {
        let (_, mut r) = grid();
        let mut p: Vec<u32> = (0..9).collect();
        // edge 1-4 sits between quads 0 (0 1 4 3) and 1 (1 2 5 4)
        let v = insert_on_edge(&mut p, &mut r, [1, 4], 99);
        assert_eq!((v, p.len()), (9, 10));
        assert_eq!(r[0], vec![0, 1, 9, 4, 3]);
        assert_eq!(r[1], vec![1, 2, 5, 4, 9]);
        assert_eq!(r[2], vec![3, 4, 7, 6]);
        // subdivide does the same for each selected edge and names the halves
        let (pts, r2, halves) = subdivide(&grid_pts(), &grid().1, &[[1, 4], [0, 1]]);
        assert_eq!(pts.len(), 11);
        assert_eq!(pts[9], ([10.0, 5.0], Some(2.5)));
        assert_eq!(r2[0], vec![0, 10, 1, 9, 4, 3]);
        assert_eq!(halves, vec![[1, 9], [4, 9], [0, 10], [1, 10]]);
    }

    #[test]
    fn the_knife_splits_one_face_and_keeps_its_neighbours_whole() {
        let (_, r) = grid();
        // across quad 0 (0 1 4 3) from the middle of edge 0-1 to the middle of edge 3-4
        let k = knife(&grid_pts(), &r, &[Cut::Edge([0, 1], 0.5), Cut::Edge([3, 4], 0.5)]).unwrap();
        assert_eq!((k.points.len(), k.rings.len(), k.split), (11, 5, 1));
        assert_eq!(k.chain, vec![9, 10]);
        assert_eq!(k.rings[0], vec![9, 1, 4, 10]);
        assert_eq!(k.rings[4], vec![10, 3, 0, 9]);
        // quad 2 (3 4 7 6) shares edge 3-4: it takes the new point too
        assert_eq!(k.rings[2], vec![3, 10, 4, 7, 6]);
        assert_eq!(k.points[10], ([5.0, 10.0], Some(3.5)));
        // a chain of three in one face: two chords, two new faces
        let k = knife(&grid_pts(), &r, &[Cut::Edge([0, 1], 0.5), Cut::Vert(4), Cut::Edge([0, 3], 0.5)]).unwrap();
        assert_eq!((k.rings.len(), k.split), (6, 2));
        // clicks on two faces that share no face: refused
        assert!(knife(&grid_pts(), &r, &[Cut::Vert(0), Cut::Vert(8)]).is_none());
    }

    #[test]
    fn connect_joins_two_corners_of_a_face() {
        let (_, r) = grid();
        // J on 0 and 4: quad 0 becomes two triangles
        let k = knife(&grid_pts(), &r, &[Cut::Vert(0), Cut::Vert(4)]).unwrap();
        assert_eq!(k.split, 1);
        assert_eq!((k.rings[0].clone(), k.rings[4].clone()), (vec![0, 1, 4], vec![4, 3, 0]));
        // neighbours are an edge already: nothing to split
        assert_eq!(knife(&grid_pts(), &r, &[Cut::Vert(0), Cut::Vert(1)]).unwrap().split, 0);
    }

    #[test]
    fn a_chord_outside_a_concave_face_is_refused() {
        // an L: the chord 1-3 runs through the notch at 4 (outside), 0-4 stays inside
        let pts: Vec<Point> = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [10.0, 10.0], [10.0, 20.0], [0.0, 20.0]].map(|p| (p, None)).to_vec();
        let mut r = rings(6, &[]);
        assert!(!split(&pts, &mut r, 0, 1, 4));
        assert!(knife(&pts, &r, &[Cut::Vert(1), Cut::Vert(4)]).is_none());
        assert!(split(&pts, &mut r, 0, 0, 3));
        assert_eq!(r, vec![vec![0, 1, 2, 3], vec![3, 4, 5, 0]]);
    }

    #[test]
    fn picking_maths() {
        assert!((ray_seg_t((Vec3::new(3.0, 5.0, 1.0), -Vec3::Y), Vec3::ZERO, Vec3::X * 10.0) - 0.3).abs() < 1e-5);
        assert_eq!(ray_seg_t((Vec3::new(-3.0, 5.0, 0.0), -Vec3::Y), Vec3::ZERO, Vec3::X * 10.0), 0.0);
        assert!((seg_px((5.0, 3.0), (0.0, 0.0), (10.0, 0.0)) - 3.0).abs() < 1e-5);
        assert!((seg_px((-4.0, 3.0), (0.0, 0.0), (10.0, 0.0)) - 5.0).abs() < 1e-5);
        let tri = [Vec3::ZERO, Vec3::X * 10.0, Vec3::Z * 10.0];
        assert_eq!(ray_tri(Vec3::new(2.0, 5.0, 2.0), -Vec3::Y, tri), Some(5.0));
        assert_eq!(ray_tri(Vec3::new(8.0, 5.0, 8.0), -Vec3::Y, tri), None);
        // the grid's quads, flat at y 0: a ray down at (15, 15) hits face 3
        let (_, r) = grid();
        let at: Vec<Vec3> = (0..9).map(|i| Vec3::new((i % 3) as f32 * 10.0, 0.0, (i / 3) as f32 * 10.0)).collect();
        assert_eq!(pick_face(&r, &at, (Vec3::new(15.0, 20.0, 15.0), -Vec3::Y)).map(|h| h.0), Some(3));
        assert_eq!(pick_face(&r, &at, (Vec3::new(15.0, 20.0, 5.0), -Vec3::Y)).map(|h| h.0), Some(1));
        assert!(pick_face(&r, &at, (Vec3::new(35.0, 20.0, 5.0), -Vec3::Y)).is_none());
    }
}
