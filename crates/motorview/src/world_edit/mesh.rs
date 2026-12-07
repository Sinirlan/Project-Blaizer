//! REMASTER World Editor: the Edit Mesh mode of a ground piece (#791 phase 2, 12-world-fill 12.23). Tab on a selected
//! ground enters it: vertex, edge or face selection (1 / 2 / 3), all / none (A / Alt+A), grab (G, then Z for the height),
//! delete (X / Delete) and dissolve (Ctrl+X), the knife (K), connect (J) and subdivide (phase 3), and the transform
//! gizmo on the selection. Topology maths in
//! `procgen::groundmesh`; the keys (`Ctx::Mesh`) and the mouse are routed by `viewer.rs`.

use super::*;
use crate::procgen::groundmesh as gm;

/// What a click selects in Edit Mesh.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MeshMode {
    #[default]
    Vertex,
    Edge,
    Face,
}

impl MeshMode {
    pub const ALL: [MeshMode; 3] = [MeshMode::Vertex, MeshMode::Edge, MeshMode::Face];

    pub fn name(self) -> &'static str {
        match self {
            MeshMode::Vertex => "vertex",
            MeshMode::Edge => "edge",
            MeshMode::Face => "face",
        }
    }
}

/// An Edit Mesh command: a key of `Ctx::Mesh` or a button of the piece card's "Edit mesh" section.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MeshCmd {
    /// enter or leave (Tab)
    Toggle,
    /// the selection mode (enters Edit Mesh when it is off)
    Mode(MeshMode),
    All,
    None,
    /// G: the selection follows the mouse on the horizontal plane through its centre
    Grab,
    /// Z while grabbing: the mouse moves the height instead (and back)
    Height,
    /// Enter while grabbing: keep the move (LMB does the same)
    Confirm,
    Delete,
    /// Ctrl+X: the selected vertices leave their faces
    Dissolve,
    /// K: the knife (clicks on vertices and edges of one face, Enter cuts, Esc cancels)
    Knife,
    /// J: an edge between the two selected vertices, splitting their face
    Connect,
    /// a midpoint on each selected edge
    Subdivide,
    /// Shift+Tab: the world-edge magnet on or off (#791 phase 4)
    Magnet,
}

/// Edit Mesh state: the ground piece it works on, the mode and its selection (indices into the piece's points, its
/// edges as (low, high) point pairs, its faces in `groundmesh::rings` order), and a grab in progress.
#[derive(Default)]
pub struct MeshEdit {
    pub piece: usize,
    pub mode: MeshMode,
    pub verts: Vec<u32>,
    pub edges: Vec<[u32; 2]>,
    pub faces: Vec<usize>,
    grab: Option<MeshGrab>,
    /// the knife's clicks so far (`Some` while K is on), and the click the cursor would make
    knife: Option<Vec<gm::Cut>>,
    hover: Option<gm::Cut>,
}

/// A G grab: the piece and the selected points' places when it started, their centre, the constraint, and the mouse ray at
/// the start (the move is the change since then).
struct MeshGrab {
    base: Piece,
    at: Vec<Vec3>,
    sel: Vec<u32>,
    pivot: Vec3,
    height: bool,
    ray0: (Vec3, Vec3),
}

/// The edges of a mesh not selected, and its vertex and face dots (Blender's dark dots)
const MESH_EDGE: [f32; 4] = [0.85, 0.9, 0.95, 0.8];
const MESH_DOT: [f32; 4] = [0.06, 0.06, 0.08, 1.0];
/// half-size of a dot, half-width of a selected edge's band, as shares of the eye distance (constant on screen) [design
/// choice: solid, so a selection reads on grass; a one-pixel line is averaged away by the shot's downscale]
const DOT_K: f32 = 0.0035;
pub(super) const DOT_SEL_K: f32 = 0.006;
const BAND_K: f32 = 0.0012;
/// the knife's clicks, its chain and the cut the cursor would add (Blender's knife: green points, a red line)
const KNIFE_DOT: [f32; 4] = [0.3, 1.0, 0.35, 1.0];
const KNIFE_LINE: [f32; 4] = [1.0, 0.25, 0.2, 1.0];

/// A solid square facing `eye`, centre `p`, half-size `r` (both windings: the x-ray pass draws either side).
pub(super) fn dot(g: &mut Gizmos, p: Vec3, eye: Vec3, r: f32, c: [f32; 4]) {
    let d = (p - eye).normalize_or(Vec3::Z);
    let right = d.cross(Vec3::Y).normalize_or(Vec3::X) * r;
    let up = right.cross(d).normalize_or(Vec3::Y) * r;
    let q = [p - right - up, p + right - up, p + right + up, p - right + up];
    for (a, b, k) in [(0, 1, 2), (0, 2, 3), (0, 2, 1), (0, 3, 2)] {
        g.tri(q[a], q[b], q[k], c);
    }
}

/// A solid band along `a`-`b` facing `eye`, half-width `k` x the eye distance at each end.
pub(super) fn band(g: &mut Gizmos, a: Vec3, b: Vec3, eye: Vec3, k: f32, c: [f32; 4]) {
    let side = |p: Vec3| (b - a).cross(p - eye).normalize_or_zero() * p.distance(eye) * k;
    let q = [a - side(a), b - side(b), b + side(b), a + side(a)];
    for (i, j, m) in [(0, 1, 2), (0, 2, 3), (0, 2, 1), (0, 3, 2)] {
        g.tri(q[i], q[j], q[m], c);
    }
}

/// A ground's points, its faces as rings, and each point's place (`WorldEdit::mesh_geo`).
type Geo = (Vec<gm::Point>, Vec<Vec<u32>>, Vec<Vec3>);

/// The mouse ray's hit on the horizontal plane at height `y`.
pub(super) fn plane_hit(y: f32, (o, d): (Vec3, Vec3)) -> Option<Vec3> {
    let t = (y - o.y) / d.y;
    (d.y.abs() > 1e-4 && t > 0.0).then(|| o + d * t)
}

/// Selection list `list` after a click: the hit replaces it, with Shift is added (or taken out again), a miss clears it
/// (with Shift it keeps it).
fn click<T: PartialEq>(list: &mut Vec<T>, hit: Option<T>, shift: bool) {
    match hit {
        Some(x) if shift => match list.iter().position(|y| *y == x) {
            Some(k) => {
                list.remove(k);
            }
            None => list.push(x),
        },
        Some(x) => *list = vec![x],
        None if !shift => list.clear(),
        None => {}
    }
}

/// `base` (a ground piece) with the points `sel` changed by `delta` about `pivot`; `at` = the points' places at the start.
pub(super) fn mesh_moved(base: &Piece, at: &[Vec3], sel: &[u32], delta: Delta, pivot: Vec3) -> Piece {
    let mut p = base.clone();
    let Shape::Ground { points, .. } = &mut p.shape else { return p };
    *points = match delta {
        Delta::Move(d) => gm::transform(points, at, sel, d.y.abs() > 1e-4, |q| q + d),
        Delta::Rotate(r) => gm::transform(points, at, sel, (r * Vec3::Y).distance(Vec3::Y) > 1e-4, |q| pivot + r * (q - pivot)),
        Delta::Scale { dir, factor, .. } => {
            let f = factor.clamp(0.05, 20.0);
            gm::transform(points, at, sel, dir.y.abs() > 1e-4, |q| q + dir * dir.dot(q - pivot) * (f - 1.0))
        }
    };
    p
}

impl WorldEdit {
    /// The Edit Mesh state while it applies: the piece it was entered on is still selected and still a ground.
    pub(super) fn mesh_live(&self) -> Option<&MeshEdit> {
        self.mesh.as_ref().filter(|m| self.sel == Some(m.piece) && matches!(self.file.pieces.get(m.piece).map(|p| &p.shape), Some(Shape::Ground { .. })))
    }

    /// Edit Mesh is on (the editor is open and a ground is in it): its keys (`Ctx::Mesh`) and clicks apply.
    pub fn mesh_active(&self) -> bool {
        self.open && self.mesh_live().is_some()
    }

    pub fn mesh_mode(&self) -> Option<MeshMode> {
        self.mesh_live().map(|m| m.mode)
    }

    pub fn mesh_grabbing(&self) -> bool {
        self.mesh_live().is_some_and(|m| m.grab.is_some())
    }

    /// A G grab on the ground plane is in progress (the magnet may snap it, #791 phase 4).
    pub(super) fn mesh_plane_grab(&self) -> bool {
        self.mesh_live().is_some_and(|m| m.grab.as_ref().is_some_and(|g| !g.height))
    }

    /// Edit Mesh on ground piece `s` with the points `verts` selected (a From-edge strip's outer row, #791 phase 4).
    pub(super) fn mesh_open(&mut self, s: usize, verts: Vec<u32>) {
        self.mesh = Some(MeshEdit { piece: s, verts, ..Default::default() });
        (self.sel_handle, self.drag, self.hot, self.pdrag) = (None, None, None, None);
    }

    /// The knife (K) is on: clicks place cuts, the cursor shows the next one (`mesh_hover`).
    pub fn mesh_knifing(&self) -> bool {
        self.mesh_live().is_some_and(|m| m.knife.is_some())
    }

    /// Ground piece `s`: its points, its faces as rings, and each point's place (a draped one at its meshed height, else
    /// at the working height until the mesh has caught up).
    fn mesh_geo(&self, s: usize) -> Option<Geo> {
        let Shape::Ground { points, faces } = &self.file.pieces.get(s)?.shape else { return None };
        let draped = self.crest_of(s).map_or_else(|| vec![self.work_y; points.len()], <[f32]>::to_vec);
        Some((points.clone(), gm::rings(points.len(), faces), gm::positions(points, &draped)))
    }

    /// The points the selection takes along (a selected edge's or face's corners), each once.
    pub(super) fn mesh_sel_verts(&self) -> Vec<u32> {
        let Some(m) = self.mesh_live() else { return Vec::new() };
        let Some((pts, rings, _)) = self.mesh_geo(m.piece) else { return Vec::new() };
        let mut v = match m.mode {
            MeshMode::Vertex => m.verts.clone(),
            MeshMode::Edge => gm::verts_of_edges(&m.edges),
            MeshMode::Face => gm::verts_of_faces(&rings, &m.faces),
        };
        v.retain(|&i| (i as usize) < pts.len());
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The gizmo on the selection, pivot at its centre (none without a selection or in Handles mode).
    pub(super) fn mesh_gizmo_target(&self) -> Option<GizmoTarget> {
        let m = self.mesh_live()?;
        let sel = self.mesh_sel_verts();
        let (_, _, at) = self.mesh_geo(m.piece)?;
        let en = fill_gizmo::enabled(&self.file.pieces[m.piece], self.mode);
        if sel.is_empty() || !en.contains(&true) || m.knife.is_some() {
            return None;
        }
        let pivot = sel.iter().map(|&i| at[i as usize]).sum::<Vec3>() / sel.len() as f32;
        Some(GizmoTarget { pivot, enabled: en, axes: fill_gizmo::AXES, vertex: None })
    }

    /// What a gizmo drag in Edit Mesh moves: the selected points and every point's place at the grab.
    pub(super) fn mesh_drag_sel(&self) -> Option<(Vec<u32>, Vec<Vec3>)> {
        let m = self.mesh_live()?;
        Some((self.mesh_sel_verts(), self.mesh_geo(m.piece)?.2))
    }

    /// Tab: Edit Mesh on the selected ground, or off again. False when neither applies (Tab is the free camera then).
    pub fn mesh_toggle(&mut self) -> bool {
        if self.mesh_live().is_some() {
            self.mesh_leave();
            return true;
        }
        let ground = self.sel.filter(|&s| matches!(self.file.pieces.get(s).map(|p| &p.shape), Some(Shape::Ground { .. })));
        let Some(s) = ground.filter(|_| self.drawing.is_none() && self.open) else { return false };
        self.mesh = Some(MeshEdit { piece: s, ..Default::default() });
        (self.sel_handle, self.drag, self.hot, self.pdrag) = (None, None, None, None);
        self.note = "Edit Mesh: 1 / 2 / 3 vertex, edge, face; Tab leaves".into();
        true
    }

    /// Leave Edit Mesh (a grab in progress is cancelled).
    pub fn mesh_leave(&mut self) {
        self.mesh_cancel();
        (self.mesh, self.hot) = (None, None);
    }

    /// RMB / Esc while grabbing: the points go back, and the grab's undo step is dropped. False when nothing was grabbed.
    pub fn mesh_cancel(&mut self) -> bool {
        let Some(g) = self.mesh.as_mut().and_then(|m| m.grab.take()) else { return false };
        let s = self.mesh.as_ref().map_or(usize::MAX, |m| m.piece);
        if let Some(slot) = self.file.pieces.get_mut(s) {
            *slot = g.base;
        }
        self.undo.pop();
        self.dirty_mesh = true;
        self.note = "grab cancelled".into();
        true
    }

    /// Esc: the knife's clicks are dropped, else a grab is cancelled. False when neither was on.
    pub fn mesh_escape(&mut self) -> bool {
        if let Some(m) = self.mesh.as_mut().filter(|_| self.open).filter(|m| m.knife.is_some() && self.sel == Some(m.piece)) {
            (m.knife, m.hover) = (None, None);
            self.note = "knife cancelled".into();
            return true;
        }
        self.mesh_cancel()
    }

    /// The mouse ray (game space) as the cursor moves: a grab follows it, and the next G starts from it.
    pub fn mesh_mouse(&mut self, ray: (Vec3, Vec3)) {
        self.mesh_ray = Some(ray);
        let Some((s, g)) = self.mesh.as_ref().and_then(|m| m.grab.as_ref().map(|g| (m.piece, g))) else { return };
        let d = if g.height {
            let (Some(t0), Some(t1)) = (fill_gizmo::axis_param(g.pivot, Vec3::Y, g.ray0), fill_gizmo::axis_param(g.pivot, Vec3::Y, ray)) else { return };
            Vec3::Y * (t1 - t0)
        } else {
            let (Some(a), Some(b)) = (plane_hit(g.pivot.y, g.ray0), plane_hit(g.pivot.y, ray)) else { return };
            (b - a).with_y(0.0)
        };
        let mut piece = mesh_moved(&g.base, &g.at, &g.sel, Delta::Move(d), g.pivot);
        // #791 phase 4, the magnet: the selected point nearest the target lands on it, pinned; the others move alike
        // and keep their heights (Blender's snap base "closest")
        if let (false, Some((q, y))) = (g.height, self.snap_point()) {
            let base = g.sel.iter().copied().min_by(|&a, &b| {
                let dist = |i: u32| (g.at[i as usize] + d).with_y(0.0).distance_squared(q.with_y(0.0));
                dist(a).total_cmp(&dist(b))
            });
            if let Some(b) = base {
                let d = d + (q - (g.at[b as usize] + d)).with_y(0.0);
                piece = mesh_moved(&g.base, &g.at, &g.sel, Delta::Move(d), g.pivot);
                if let Shape::Ground { points, .. } = &mut piece.shape {
                    points[b as usize].1 = Some(y);
                }
            }
        }
        if let Some(slot) = self.file.pieces.get_mut(s) {
            *slot = piece;
            self.dirty_mesh = true;
        }
    }

    /// LMB in Edit Mesh: keep a grab, else select what is under the cursor by the mode (vertices and edges by screen
    /// distance, faces by the ray); Shift adds to the selection or takes the element out again.
    pub fn mesh_press(&mut self, project: &dyn Fn(Vec3) -> Option<(f32, f32)>, cursor: (f32, f32), ray: (Vec3, Vec3), shift: bool) {
        if self.mesh_grabbing() {
            self.mesh_cmd(MeshCmd::Confirm);
            return;
        }
        if self.mesh_knifing() {
            let hit = self.knife_pick(project, cursor, ray);
            self.knife_click(hit);
            return;
        }
        let Some((s, mode)) = self.mesh_live().map(|m| (m.piece, m.mode)) else { return };
        let Some((_, rings, at)) = self.mesh_geo(s) else { return };
        let dist = |q: (f32, f32)| (q.0 - cursor.0).hypot(q.1 - cursor.1);
        let near = |a: &(usize, f32), b: &(usize, f32)| a.1.total_cmp(&b.1);
        let Some(m) = self.mesh.as_mut() else { return };
        match mode {
            MeshMode::Vertex => {
                let hit = at.iter().enumerate().filter_map(|(i, &p)| project(p).map(|q| (i, dist(q)))).filter(|h| h.1 <= PICK_PX).min_by(near);
                click(&mut m.verts, hit.map(|h| h.0 as u32), shift);
            }
            MeshMode::Edge => {
                let es = gm::edges(&rings);
                let px = |e: &[u32; 2]| Some(gm::seg_px(cursor, project(at[e[0] as usize])?, project(at[e[1] as usize])?));
                let hit = es.iter().enumerate().filter_map(|(k, e)| px(e).map(|d| (k, d))).filter(|h| h.1 <= PICK_PX).min_by(near);
                click(&mut m.edges, hit.map(|h| es[h.0]), shift);
            }
            MeshMode::Face => click(&mut m.faces, gm::pick_face(&rings, &at, ray).map(|h| h.0), shift),
        }
    }

    /// What a knife click at the cursor lands on: a vertex within `PICK_PX`, else the nearest edge within it, at the point
    /// nearest the mouse ray.
    fn knife_pick(&self, project: &dyn Fn(Vec3) -> Option<(f32, f32)>, cursor: (f32, f32), ray: (Vec3, Vec3)) -> Option<gm::Cut> {
        let (_, rings, at) = self.mesh_geo(self.mesh_live()?.piece)?;
        let dist = |q: (f32, f32)| (q.0 - cursor.0).hypot(q.1 - cursor.1);
        let near = |a: &(usize, f32), b: &(usize, f32)| a.1.total_cmp(&b.1);
        let v = at.iter().enumerate().filter_map(|(i, &p)| project(p).map(|q| (i, dist(q)))).filter(|h| h.1 <= PICK_PX).min_by(near);
        if let Some((i, _)) = v {
            return Some(gm::Cut::Vert(i as u32));
        }
        let es = gm::edges(&rings);
        let px = |e: &[u32; 2]| Some(gm::seg_px(cursor, project(at[e[0] as usize])?, project(at[e[1] as usize])?));
        let (k, _) = es.iter().enumerate().filter_map(|(k, e)| px(e).map(|d| (k, d))).filter(|h| h.1 <= PICK_PX).min_by(near)?;
        let e = es[k];
        // never on a corner itself: that is the vertex's click
        Some(gm::Cut::Edge(e, gm::ray_seg_t(ray, at[e[0] as usize], at[e[1] as usize]).clamp(0.001, 0.999)))
    }

    /// The knife's result with `cuts`, `None` when no face takes them all (`groundmesh::knife`).
    fn knife_try(&self, cuts: &[gm::Cut]) -> Option<gm::Knifed> {
        let (pts, rings, _) = self.mesh_geo(self.mesh_live()?.piece)?;
        gm::knife(&pts, &rings, cuts)
    }

    /// The knife's clicks with `hit` added, when it may go there: on the vertices and edges of one face, one cut per edge.
    fn knife_with(&self, hit: gm::Cut) -> Result<Vec<gm::Cut>, &'static str> {
        let mut cuts = self.mesh_live().and_then(|m| m.knife.clone()).unwrap_or_default();
        if cuts.last() == Some(&hit) {
            return Err("");
        }
        if let gm::Cut::Edge(e, _) = hit {
            if cuts.iter().any(|c| matches!(c, gm::Cut::Edge(x, _) if *x == e)) {
                return Err("one knife cut per edge");
            }
        }
        cuts.push(hit);
        match self.knife_try(&cuts) {
            Some(_) => Ok(cuts),
            None => Err("the knife cuts one face: click its vertices and edges, the cut staying inside it"),
        }
    }

    /// A knife click: the cut joins the chain if it may (`knife_with`).
    fn knife_click(&mut self, hit: Option<gm::Cut>) {
        let Some(hit) = hit else {
            self.note = "the knife clicks on a vertex or an edge".into();
            return;
        };
        match self.knife_with(hit) {
            Ok(cuts) => {
                let n = cuts.len();
                if let Some(m) = self.mesh.as_mut() {
                    (m.knife, m.hover) = (Some(cuts), None);
                }
                self.note = format!("knife: {n} cut{}, Enter cuts", if n == 1 { "" } else { "s" });
            }
            Err(why) if !why.is_empty() => self.note = why.into(),
            Err(_) => {}
        }
    }

    /// The cursor moved in Edit Mesh: while the knife is on, the click it would make (shown when it may go there).
    pub fn mesh_hover(&mut self, project: &dyn Fn(Vec3) -> Option<(f32, f32)>, cursor: (f32, f32), ray: (Vec3, Vec3)) {
        if !self.mesh_knifing() {
            return;
        }
        let hit = self.knife_pick(project, cursor, ray).filter(|&h| self.knife_with(h).is_ok());
        if let Some(m) = self.mesh.as_mut() {
            m.hover = hit;
        }
    }

    /// Enter with the knife on: the cut is made (one undo step) and its chain selected; the knife is off again.
    fn knife_apply(&mut self) {
        let Some(cuts) = self.mesh.as_mut().and_then(|m| {
            m.hover = None;
            m.knife.take()
        }) else {
            return;
        };
        if cuts.is_empty() {
            self.note = "knife: nothing clicked".into();
            return;
        }
        let Some(k) = self.knife_try(&cuts) else {
            self.note = "the knife cut does not fit one face".into();
            return;
        };
        let added = k.points.len() - self.mesh_geo(self.mesh_live().map_or(usize::MAX, |m| m.piece)).map_or(0, |g| g.0.len());
        self.mesh_write(k.points, k.rings, &k.chain);
        self.note = format!("knife: {added} new point{}, {} face{} split off", if added == 1 { "" } else { "s" }, k.split, if k.split == 1 { "" } else { "s" });
    }

    /// One undo step: the piece in Edit Mesh takes `points` and `rings`; `verts` are selected (with the edges and faces
    /// they span).
    fn mesh_write(&mut self, points: Vec<gm::Point>, rings: Vec<Vec<u32>>, verts: &[u32]) {
        let Some(s) = self.mesh_live().map(|m| m.piece) else { return };
        self.commit();
        let n = points.len();
        let (e, f) = (gm::edges_within(&rings, verts), gm::faces_within(&rings, verts));
        if let Shape::Ground { points: p, faces } = &mut self.file.pieces[s].shape {
            (*p, *faces) = (points, gm::pack(n, rings));
        }
        if let Some(m) = self.mesh.as_mut() {
            (m.verts, m.edges, m.faces) = (verts.to_vec(), e, f);
        }
    }

    /// Knife clicks given as text (`--world-knife` shots): `v4` a vertex, `e1-2` the middle of edge 1-2, `e1-2@0.3` a share
    /// along it from its first point, separated by spaces or commas; a last word `cut` makes the cut. Each is clicked as
    /// with the mouse.
    pub fn mesh_knife_text(&mut self, text: &str) -> Result<(), String> {
        self.mesh_cmd(MeshCmd::Knife);
        if !self.mesh_knifing() {
            return Err(format!("--world-knife: {}", self.note));
        }
        for w in text.split([' ', ',']).filter(|w| !w.is_empty()) {
            let bad = || format!("--world-knife: '{w}' is not v<N>, e<A>-<B>[@T] or cut");
            let hit = if w == "cut" {
                self.mesh_cmd(MeshCmd::Confirm);
                continue;
            } else if let Some(v) = w.strip_prefix('v') {
                gm::Cut::Vert(v.parse().map_err(|_| bad())?)
            } else if let Some(e) = w.strip_prefix('e') {
                let (ab, t) = e.split_once('@').map_or((e, "0.5"), |(ab, t)| (ab, t));
                let (a, b) = ab.split_once('-').ok_or_else(bad)?;
                let (a, b, t): (u32, u32, f32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?, t.parse().map_err(|_| bad())?);
                gm::Cut::Edge([a.min(b), a.max(b)], if a <= b { t } else { 1.0 - t })
            } else {
                return Err(bad());
            };
            self.note.clear();
            self.knife_click(Some(hit));
            if !self.note.starts_with("knife:") {
                return Err(format!("--world-knife: '{w}': {}", self.note));
            }
        }
        Ok(())
    }

    /// The first vertex, edge or face (by the mode) selected alone (`--world-mesh` shots).
    pub fn mesh_select_first(&mut self) {
        let Some((_, rings, _)) = self.mesh_live().and_then(|m| self.mesh_geo(m.piece)) else { return };
        if let Some(m) = self.mesh.as_mut() {
            (m.verts, m.edges, m.faces) = (vec![0], gm::edges(&rings).into_iter().take(1).collect(), vec![0]);
        }
    }

    /// Run an Edit Mesh command (keys and the piece card's buttons).
    pub fn mesh_cmd(&mut self, c: MeshCmd) {
        if c == MeshCmd::Magnet {
            self.toggle_magnet();
            return;
        }
        if c == MeshCmd::Toggle {
            if !self.mesh_toggle() {
                self.note = "select a ground piece to edit its mesh".into();
            }
            return;
        }
        if let MeshCmd::Mode(_) = c {
            if self.mesh_live().is_none() && !self.mesh_toggle() {
                self.note = "select a ground piece to edit its mesh".into();
                return;
            }
        }
        let Some(s) = self.mesh_live().map(|m| m.piece) else { return };
        let Some((pts, rings, at)) = self.mesh_geo(s) else { return };
        let grabbing = self.mesh_grabbing();
        // the knife takes the clicks until Enter or Esc; a mode switch drops it
        if self.mesh_knifing() && !matches!(c, MeshCmd::Confirm | MeshCmd::Knife | MeshCmd::Mode(_)) {
            self.note = "knife: Enter cuts, Esc cancels".into();
            return;
        }
        match c {
            MeshCmd::Toggle | MeshCmd::Magnet => {}
            MeshCmd::Knife if grabbing => {}
            MeshCmd::Knife => {
                if let Some(m) = self.mesh.as_mut().filter(|m| m.knife.is_none()) {
                    m.knife = Some(Vec::new());
                    self.note = "knife: click vertices and edges of one face, Enter cuts, Esc cancels".into();
                }
            }
            MeshCmd::Connect | MeshCmd::Subdivide if grabbing => {}
            MeshCmd::Connect => {
                let v = self.mesh_sel_verts();
                let [a, b] = v[..] else {
                    self.note = "J connects two selected vertices".into();
                    return;
                };
                let k = self.knife_try(&[gm::Cut::Vert(a), gm::Cut::Vert(b)]);
                match k {
                    None => self.note = "J joins two vertices of one face, the new edge staying inside it".into(),
                    Some(k) if k.split == 0 => self.note = "those vertices are joined by an edge already".into(),
                    Some(k) => {
                        self.mesh_write(k.points, k.rings, &[a, b]);
                        self.note = "connected: the face is split in two".into();
                    }
                }
            }
            MeshCmd::Subdivide => {
                let sel = match self.mesh_live().map(|m| m.mode) {
                    Some(MeshMode::Edge) => self.mesh_live().map(|m| m.edges.clone()).unwrap_or_default(),
                    _ => gm::edges_within(&rings, &self.mesh_sel_verts()),
                };
                if sel.is_empty() {
                    self.note = "select edges to subdivide".into();
                    return;
                }
                let (np, nr, halves) = gm::subdivide(&pts, &rings, &sel);
                let verts = gm::verts_of_edges(&halves);
                self.mesh_write(np, nr, &verts);
                if let Some(m) = self.mesh.as_mut() {
                    m.edges = halves;
                }
                self.note = format!("subdivided {} edge{}", sel.len(), if sel.len() == 1 { "" } else { "s" });
            }
            MeshCmd::Confirm if self.mesh_knifing() => self.knife_apply(),
            MeshCmd::Mode(md) => {
                if let Some(m) = self.mesh.as_mut() {
                    (m.knife, m.hover) = (None, None);
                }
                // Blender's carry-over: the selected vertices stay, edges and faces whose corners are all selected
                let v = self.mesh_sel_verts();
                if let Some(m) = self.mesh.as_mut() {
                    (m.edges, m.faces) = (gm::edges_within(&rings, &v), gm::faces_within(&rings, &v));
                    (m.verts, m.mode) = (v, md);
                }
            }
            MeshCmd::All | MeshCmd::None => {
                let all = c == MeshCmd::All;
                if let Some(m) = self.mesh.as_mut() {
                    m.verts = if all { (0..pts.len() as u32).collect() } else { Vec::new() };
                    m.edges = if all { gm::edges(&rings) } else { Vec::new() };
                    m.faces = if all { (0..rings.len()).collect() } else { Vec::new() };
                }
            }
            MeshCmd::Grab if grabbing => {}
            MeshCmd::Grab => {
                let sel = self.mesh_sel_verts();
                let Some(ray0) = self.mesh_ray.filter(|_| !sel.is_empty()) else {
                    self.note = "select something to grab".into();
                    return;
                };
                let pivot = sel.iter().map(|&i| at[i as usize]).sum::<Vec3>() / sel.len() as f32;
                let base = self.file.pieces[s].clone();
                self.commit();
                if let Some(m) = self.mesh.as_mut() {
                    m.grab = Some(MeshGrab { base, at, sel, pivot, height: false, ray0 });
                }
                self.note = "grab: move the mouse; Z height, LMB / Enter keeps, RMB / Esc cancels".into();
            }
            MeshCmd::Height => {
                let Some(g) = self.mesh.as_mut().and_then(|m| m.grab.as_mut()) else {
                    self.note = "Z sets the height while grabbing (G first)".into();
                    return;
                };
                g.height ^= true;
                if let Some(r) = self.mesh_ray {
                    self.mesh_mouse(r);
                }
            }
            MeshCmd::Confirm => {
                let n = self.mesh.as_mut().and_then(|m| m.grab.take()).map(|g| g.sel.len());
                if let Some(n) = n {
                    self.note = format!("moved {n} point{}", if n == 1 { "" } else { "s" });
                }
            }
            MeshCmd::Delete | MeshCmd::Dissolve => {
                if grabbing {
                    return;
                }
                let Some(m) = self.mesh_live() else { return };
                let (mode, verts, edges, faces) = (m.mode, m.verts.clone(), m.edges.clone(), m.faces.clone());
                let empty = match mode {
                    MeshMode::Vertex => verts.is_empty(),
                    MeshMode::Edge => edges.is_empty(),
                    MeshMode::Face => faces.is_empty(),
                };
                if empty {
                    self.note = "nothing selected".into();
                    return;
                }
                let out = match (c, mode) {
                    (MeshCmd::Dissolve, MeshMode::Vertex) => gm::dissolve_verts(&pts, &rings, &verts),
                    (MeshCmd::Dissolve, _) => {
                        self.note = "dissolve works on vertices: 1 for vertex select".into();
                        return;
                    }
                    (_, MeshMode::Vertex) => gm::delete_verts(&pts, &rings, &verts),
                    (_, MeshMode::Edge) => gm::delete_edges(&pts, &rings, &edges),
                    (_, MeshMode::Face) => gm::delete_faces(&pts, &rings, &faces),
                };
                let Some((np, nr)) = out else {
                    self.note = "that would leave no face: Delete outside Edit Mesh removes the whole piece".into();
                    return;
                };
                self.commit();
                let n = np.len();
                if let Shape::Ground { points, faces } = &mut self.file.pieces[s].shape {
                    (*points, *faces) = (np, gm::pack(n, nr));
                }
                if let Some(m) = self.mesh.as_mut() {
                    (m.verts, m.edges, m.faces) = Default::default();
                }
                self.note = format!("{} {}: {} points, {} faces left", if c == MeshCmd::Dissolve { "dissolved" } else { "deleted" }, mode.name(), n, self.mesh_face_count(s));
            }
        }
    }

    fn mesh_face_count(&self, s: usize) -> usize {
        self.mesh_geo(s).map_or(0, |g| g.1.len())
    }

    /// Undo / redo / reload changed the file under the mode: the selection's indices may be stale, a grab is over.
    pub(super) fn mesh_file_changed(&mut self) {
        if let Some(m) = self.mesh.as_mut() {
            (m.verts, m.edges, m.faces, m.grab, m.knife, m.hover) = Default::default();
        }
    }

    /// The piece in Edit Mesh drawn for the frame: every edge, the vertices (vertex mode) or face dots (face mode), the
    /// selection in yellow over the rest. False when the piece is not in Edit Mesh (the caller draws it as usual).
    pub(super) fn mesh_gizmos(&self, g: &mut Gizmos, i: usize, eye: Vec3) -> bool {
        let Some(m) = self.mesh_live().filter(|m| m.piece == i) else { return false };
        let Some((_, rings, at)) = self.mesh_geo(i) else { return false };
        let sel_v = self.mesh_sel_verts();
        let lit_edges = match m.mode {
            MeshMode::Vertex | MeshMode::Face => gm::edges_within(&rings, &sel_v),
            MeshMode::Edge => m.edges.clone(),
        };
        for e in gm::edges(&rings) {
            let (a, b) = (at[e[0] as usize], at[e[1] as usize]);
            if lit_edges.contains(&e) {
                band(g, a, b, eye, BAND_K, SELECTED);
            } else {
                g.line(a, b, MESH_EDGE, true);
            }
        }
        let mut dots = |p: Vec3, on: bool| {
            let k = if on { DOT_SEL_K } else { DOT_K };
            dot(g, p, eye, p.distance(eye) * k, if on { SELECTED } else { MESH_DOT });
        };
        match m.mode {
            MeshMode::Vertex => {
                for (k, &p) in at.iter().enumerate() {
                    dots(p, m.verts.contains(&(k as u32)));
                }
            }
            MeshMode::Edge => {}
            MeshMode::Face => {
                for (f, r) in rings.iter().enumerate() {
                    dots(r.iter().map(|&v| at[v as usize]).sum::<Vec3>() / r.len().max(1) as f32, m.faces.contains(&f));
                }
            }
        }
        // the knife: its chain so far, then the cut the cursor would add
        if let Some(cuts) = &m.knife {
            let pts: Vec<Vec3> = cuts.iter().chain(&m.hover).map(|c| c.at(&at)).collect();
            for (k, w) in pts.windows(2).enumerate() {
                let c = if k + 1 < cuts.len() { KNIFE_LINE } else { [KNIFE_LINE[0], KNIFE_LINE[1], KNIFE_LINE[2], 0.6] };
                band(g, w[0], w[1], eye, BAND_K, c);
            }
            for &p in &pts {
                dot(g, p, eye, p.distance(eye) * DOT_SEL_K, KNIFE_DOT);
            }
        }
        // at the middle, not on a vertex: the label would cover its dot
        if !at.is_empty() {
            g.label(at.iter().sum::<Vec3>() / at.len() as f32, format!("#{i} ground · edit mesh: {}", m.mode.name()), SELECTED);
        }
        true
    }

    /// The status bar's hint in Edit Mesh (`glass_ui::hint` markup).
    pub(super) fn mesh_hint(&self) -> Option<String> {
        let m = self.mesh_live()?;
        if let Some(cuts) = &m.knife {
            return Some(format!("*KNIFE* {} cut{} [LMB] cut on a vertex or edge of one face [Enter] cut [Esc] cancel", cuts.len(), if cuts.len() == 1 { "" } else { "s" }));
        }
        Some(match &m.grab {
            Some(g) if g.height => "*GRAB HEIGHT* move the mouse up / down [Z] back to the ground plane [LMB][Enter] keep [RMB][Esc] cancel".to_string(),
            Some(_) => format!("*GRAB*{} move the mouse [Z] height [Ctrl] magnet [LMB][Enter] keep [RMB][Esc] cancel", if self.magnet { " *MAGNET*" } else { "" }),
            None => format!("*EDIT MESH {}* [1][2][3] mode [Shift] add [A][Alt+A] all / none [G] grab [X] delete [Ctrl+X] dissolve [K] knife [J] connect [Shift+Tab] magnet [Tab] leave [RMB] fly", m.mode.name().to_uppercase()),
        })
    }

    /// The piece card's "Edit mesh" section (a ground is selected): on / off, the mode, the selection buttons.
    pub(super) fn mesh_ui(&mut self, ui: &mut Ui) {
        use glass_ui::{ibtn, prow, seg, SegOpt};
        let mode = self.mesh_mode();
        let on = mode.is_some();
        let mut cmd = None;
        prow(ui, "Edit mesh", false, None, |ui| {
            let tip = if on { "leave Edit Mesh (Tab)" } else { "edit this ground's vertices, edges and faces (Tab)" };
            if ibtn(ui, ic::PEN_TOOL, on).on_hover_text(tip).clicked() {
                cmd = Some(MeshCmd::Toggle);
            }
        });
        prow(ui, "Select", false, None, |ui| {
            let opts = [SegOpt { icon: ic::CIRCLE_DOT, text: "Vertex" }, SegOpt { icon: ic::SPLINE, text: "Edge" }, SegOpt { icon: ic::SQUARE, text: "Face" }];
            let cur = mode.and_then(|m| MeshMode::ALL.iter().position(|x| *x == m)).unwrap_or(0);
            if let Some(k) = seg(ui, &opts, cur, None).filter(|&k| !on || k != cur) {
                cmd = Some(MeshCmd::Mode(MeshMode::ALL[k]));
            }
        });
        prow(ui, "", false, None, |ui| {
            ui.add_enabled_ui(on, |ui| {
                // right to left: the row's controls are laid out from the right edge
                let buttons = [
                    (ic::WAND, "dissolve the selected vertices: their faces close up without them (Ctrl+X)", MeshCmd::Dissolve),
                    (ic::TRASH, "delete the selection: vertices and edges take their faces with them (X / Delete)", MeshCmd::Delete),
                    (ic::MOVE, "grab: the selection follows the mouse, Z for the height (G)", MeshCmd::Grab),
                    (ic::CLOSE, "select none (Alt+A)", MeshCmd::None),
                    (ic::GRID, "select all (A)", MeshCmd::All),
                ];
                for (icon, tip, c) in buttons {
                    if ibtn(ui, icon, false).on_hover_text(tip).clicked() {
                        cmd = Some(c);
                    }
                }
            });
        });
        let knifing = self.mesh_knifing();
        prow(ui, "Cut", false, None, |ui| {
            ui.add_enabled_ui(on, |ui| {
                let buttons = [
                    (ic::LINK, "connect: an edge between the two selected vertices splits their face (J)", MeshCmd::Connect, false),
                    (ic::SUBDIVIDE, "subdivide: a midpoint on each selected edge, in the faces on both sides", MeshCmd::Subdivide, false),
                    match knifing {
                        false => (ic::SCISSORS, "knife: click vertices and edges of one face, Enter cuts, Esc cancels (K)", MeshCmd::Knife, false),
                        true => (ic::SCISSORS, "make the knife's cut (Enter); Esc cancels it", MeshCmd::Confirm, true),
                    },
                ];
                for (icon, tip, c, lit) in buttons {
                    if ibtn(ui, icon, lit).on_hover_text(tip).clicked() {
                        cmd = Some(c);
                    }
                }
            });
        });
        prow(ui, "Snap", self.magnet, None, |ui| {
            if ibtn(ui, ic::MAGNET, self.magnet).on_hover_text("magnet: points you grab (G) near the world edge snap onto it, 5 cm below it; Ctrl held flips it (Shift+Tab)").clicked() {
                cmd = Some(MeshCmd::Magnet);
            }
        });
        if let (Some(m), Some(s)) = (self.mesh_live(), self.sel) {
            if let Some((pts, rings, _)) = self.mesh_geo(s) {
                let text = match m.mode {
                    MeshMode::Vertex => format!("{} of {} vertices", m.verts.len(), pts.len()),
                    MeshMode::Edge => format!("{} of {} edges", m.edges.len(), gm::edges(&rings).len()),
                    MeshMode::Face => format!("{} of {} faces", m.faces.len(), rings.len()),
                };
                glass_ui::text_prow(ui, "Selected", &text);
            }
        }
        if let Some(c) = cmd {
            self.cmds.push(Cmd::Mesh(c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor with one ground piece: a 20 m square cut into two triangles (0 1 2, 0 2 3), points pinned at y 0.
    fn editor() -> WorldEdit {
        let (f, w) = fill::from_text("Piece ground Texture GRAS1 UvScale 8 Point 0 0 0 Point 20 0 0 Point 20 20 0 Point 0 20 0 Face 0 1 2 Face 0 2 3\n");
        assert!(w.is_empty(), "{w:?}");
        let mut e = WorldEdit { file: f, open: true, sel: Some(0), ..Default::default() };
        assert!(e.mesh_toggle());
        e
    }

    fn top_ray(x: f32, z: f32) -> (Vec3, Vec3) {
        (Vec3::new(x, 50.0, z), -Vec3::Y)
    }

    fn ground(e: &WorldEdit) -> (Vec<gm::Point>, Vec<Vec<u32>>) {
        let Shape::Ground { points, faces } = &e.file.pieces[0].shape else { panic!() };
        (points.clone(), faces.clone())
    }

    #[test]
    fn tab_enters_only_on_a_ground_and_leaves_again() {
        let mut e = editor();
        assert!(e.mesh_active());
        assert!(e.mesh_toggle());
        assert!(!e.mesh_active());
        // another selection or none: Tab is the free camera's again
        e.sel = None;
        assert!(!e.mesh_toggle());
        // selecting another piece ends the mode by itself
        e.sel = Some(0);
        assert!(e.mesh_toggle());
        e.sel = None;
        assert!(!e.mesh_active());
    }

    #[test]
    fn faces_pick_by_ray_and_modes_carry_the_selection() {
        let mut e = editor();
        let none = |_: Vec3| None;
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Face));
        e.mesh_press(&none, (0.0, 0.0), top_ray(15.0, 5.0), false);
        assert_eq!(e.mesh_live().unwrap().faces, vec![0]);
        e.mesh_press(&none, (0.0, 0.0), top_ray(5.0, 15.0), true);
        assert_eq!(e.mesh_live().unwrap().faces, vec![0, 1]);
        e.mesh_press(&none, (0.0, 0.0), top_ray(15.0, 5.0), true);
        assert_eq!(e.mesh_live().unwrap().faces, vec![1]);
        // face 1 = 0 2 3: in vertex mode those three stay selected, in edge mode its three edges
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Vertex));
        assert_eq!(e.mesh_live().unwrap().verts, vec![0, 2, 3]);
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Edge));
        assert_eq!(e.mesh_live().unwrap().edges.len(), 3);
        // a miss without Shift clears
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Face));
        e.mesh_press(&none, (0.0, 0.0), top_ray(50.0, 50.0), false);
        assert!(e.mesh_live().unwrap().faces.is_empty());
    }

    #[test]
    fn vertices_and_edges_pick_by_screen_distance() {
        let mut e = editor();
        // a top view: one pixel per metre
        let project = |p: Vec3| Some((p.x, p.z));
        e.mesh_press(&project, (19.0, 1.0), top_ray(0.0, 0.0), false);
        assert_eq!(e.mesh_live().unwrap().verts, vec![1]);
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Edge));
        // the diagonal 0-2 is the shared edge
        e.mesh_press(&project, (10.0, 11.0), top_ray(0.0, 0.0), false);
        assert_eq!(e.mesh_live().unwrap().edges, vec![[0, 2]]);
    }

    #[test]
    fn grab_moves_on_the_plane_then_the_height_and_cancel_puts_it_back() {
        let mut e = editor();
        e.mesh_cmd(MeshCmd::All);
        e.mesh_mouse(top_ray(10.0, 10.0));
        e.mesh_cmd(MeshCmd::Grab);
        assert!(e.can_undo());
        e.mesh_mouse(top_ray(13.0, 6.0));
        let (p, _) = ground(&e);
        assert_eq!(p[0], ([3.0, -4.0], Some(0.0)));
        // Z: from a side view, the mouse 5 m up raises every point by 5
        e.mesh_cmd(MeshCmd::Height);
        e.grab_side(5.0);
        let (p, _) = ground(&e);
        assert!(p.iter().all(|q| (q.1.unwrap() - 5.0).abs() < 1e-4), "{p:?}");
        assert!(e.mesh_cancel());
        let (p, _) = ground(&e);
        assert_eq!(p[2], ([20.0, 20.0], Some(0.0)));
        assert!(!e.can_undo());
        // a kept grab is one undo step
        e.mesh_mouse(top_ray(10.0, 10.0));
        e.mesh_cmd(MeshCmd::Grab);
        e.mesh_mouse(top_ray(11.0, 10.0));
        e.mesh_cmd(MeshCmd::Confirm);
        assert!(!e.mesh_grabbing());
        assert_eq!(e.undo.len(), 1);
    }

    impl WorldEdit {
        /// The grab's start ray turned into a side view at the pivot, then the mouse `dy` metres higher on it.
        fn grab_side(&mut self, dy: f32) {
            let g = self.mesh.as_mut().unwrap().grab.as_mut().unwrap();
            let eye = g.pivot + Vec3::new(0.0, 0.0, -40.0);
            g.ray0 = (eye, Vec3::Z);
            self.mesh_mouse((eye + Vec3::Y * dy, Vec3::Z));
        }
    }

    #[test]
    fn delete_and_dissolve_rewrite_the_ground() {
        let mut e = editor();
        // the shared diagonal: both faces would go
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Edge));
        e.mesh.as_mut().unwrap().edges = vec![[0, 2]];
        e.mesh_cmd(MeshCmd::Delete);
        assert_eq!(ground(&e).0.len(), 4);
        // face 0 goes: point 1 with it, the rest is one triangle, written as an outline
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Face));
        e.mesh.as_mut().unwrap().faces = vec![0];
        e.mesh_cmd(MeshCmd::Delete);
        let (p, f) = ground(&e);
        assert_eq!(p.len(), 3);
        assert!(f.is_empty());
        e.run_undo();
        // corner 1 has one face, a triangle: dissolving it takes that face away, the other triangle stays (an outline)
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Vertex));
        e.mesh.as_mut().unwrap().verts = vec![1];
        e.mesh_cmd(MeshCmd::Dissolve);
        let (p, f) = ground(&e);
        assert_eq!(p.len(), 3);
        assert!(f.is_empty(), "{f:?}");
        assert!(e.mesh_live().unwrap().verts.is_empty());
    }

    #[test]
    fn the_knife_cuts_on_enter_and_a_shared_edge_keeps_both_faces_closed() {
        let mut e = editor();
        let project = |p: Vec3| Some((p.x, p.z));
        e.mesh_cmd(MeshCmd::Knife);
        assert!(e.mesh_knifing() && e.mesh_gizmo_target().is_none());
        // the middle of the shared diagonal 0-2, then corner 1: a cut across triangle 0 1 2
        e.mesh_press(&project, (10.5, 9.5), top_ray(10.0, 10.0), false);
        e.mesh_press(&project, (19.0, 1.0), top_ray(20.0, 0.0), false);
        assert_eq!(e.mesh_live().unwrap().knife.as_ref().unwrap().len(), 2);
        // corner 3 is not on that triangle: refused, the chain stays
        e.mesh_press(&project, (1.0, 19.0), top_ray(0.0, 20.0), false);
        assert_eq!(e.mesh_live().unwrap().knife.as_ref().unwrap().len(), 2);
        assert!(e.note.contains("one face"), "{}", e.note);
        // no other command while the knife is on; the file is untouched until Enter
        e.mesh_cmd(MeshCmd::Delete);
        assert_eq!(ground(&e).0.len(), 4);
        e.mesh_cmd(MeshCmd::Confirm);
        assert!(!e.mesh_knifing());
        let (p, f) = ground(&e);
        assert_eq!(p.len(), 5);
        assert_eq!(p[4], ([10.0, 10.0], Some(0.0)));
        // triangle 0 1 2 is two triangles now, and 0 2 3 has the new point on its side: no crack
        assert_eq!(f.len(), 3);
        assert_eq!(f[1], vec![0, 4, 2, 3]);
        assert_eq!(e.undo.len(), 1);
        assert_eq!(e.mesh_live().unwrap().verts, vec![4, 1]);
        // Esc drops the clicks and changes nothing
        e.mesh_cmd(MeshCmd::Knife);
        e.mesh_press(&project, (19.0, 1.0), top_ray(20.0, 0.0), false);
        assert!(e.mesh_escape());
        assert!(!e.mesh_knifing());
        assert_eq!(e.undo.len(), 1);
    }

    #[test]
    fn connect_and_subdivide() {
        // a plain outline: one face of four points
        let (f, _) = fill::from_text("Piece ground Texture GRAS1 UvScale 8 Point 0 0 0 Point 20 0 0 Point 20 20 Point 0 20 0\n");
        let mut e = WorldEdit { file: f, open: true, sel: Some(0), ..Default::default() };
        assert!(e.mesh_toggle());
        e.mesh.as_mut().unwrap().verts = vec![0, 1];
        e.mesh_cmd(MeshCmd::Connect);
        assert!(e.note.contains("already"), "{}", e.note);
        e.mesh.as_mut().unwrap().verts = vec![1, 3];
        e.mesh_cmd(MeshCmd::Connect);
        assert_eq!(ground(&e).1, vec![vec![1, 2, 3], vec![3, 0, 1]]);
        // subdivide the new diagonal: its midpoint goes into both triangles, pinned (both ends are)
        e.mesh_cmd(MeshCmd::Mode(MeshMode::Edge));
        assert_eq!(e.mesh_live().unwrap().edges, vec![[1, 3]]);
        e.mesh_cmd(MeshCmd::Subdivide);
        let (p, f) = ground(&e);
        assert_eq!(p[4], ([10.0, 10.0], Some(0.0)));
        assert_eq!(f, vec![vec![1, 2, 3, 4], vec![3, 0, 1, 4]]);
        assert_eq!(e.mesh_live().unwrap().edges, vec![[1, 4], [3, 4]]);
        assert_eq!(e.undo.len(), 2);
    }

    #[test]
    fn knife_text_clicks_like_the_mouse() {
        let mut e = editor();
        e.mesh_knife_text("e2-0@0.25, v1").unwrap();
        let cuts = e.mesh_live().unwrap().knife.clone().unwrap();
        assert_eq!(cuts, vec![gm::Cut::Edge([0, 2], 0.75), gm::Cut::Vert(1)]);
        e.mesh_cmd(MeshCmd::Confirm);
        assert_eq!(ground(&e).1.len(), 3);
        assert!(e.mesh_knife_text("v3 v1 v9").is_err());
        assert!(e.mesh_knife_text("q").is_err());
    }

    impl WorldEdit {
        fn run_undo(&mut self) {
            if let Some(f) = self.undo.pop() {
                self.redo.push(std::mem::replace(&mut self.file, f));
            }
            self.mesh_file_changed();
        }
    }

    #[test]
    fn the_gizmo_moves_only_the_selection() {
        let mut e = editor();
        e.mode = Mode::Move;
        e.mesh.as_mut().unwrap().verts = vec![2, 3];
        let t = e.mesh_gizmo_target().unwrap();
        assert_eq!(t.pivot, Vec3::new(10.0, 0.0, 20.0));
        let (sel, at) = e.mesh_drag_sel().unwrap();
        let p = mesh_moved(&e.file.pieces[0], &at, &sel, Delta::Move(Vec3::new(0.0, 2.0, 5.0)), t.pivot);
        let Shape::Ground { points, .. } = &p.shape else { panic!() };
        assert_eq!(points[0], ([0.0, 0.0], Some(0.0)));
        assert_eq!(points[3], ([0.0, 25.0], Some(2.0)));
    }
}
