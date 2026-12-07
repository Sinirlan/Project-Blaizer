//! REMASTER World Editor: the scree handles of a cliff (#726, 12-world-fill 12.22). The selected cliff shows a marker at
//! the scree's top of each point, on a stem from the wall's foot; dragged up or down it sets that point's talus (and turns
//! "Talus per point" on). A handle kind of its own: it is not in `handles` / `sel_handles`, so the gizmo, the vertex
//! selection, Duplicate and the camera framing never see it.

use super::mesh::{dot, DOT_SEL_K};
use super::*;
use crate::procgen::fill::{CliffLook, ScreeMark, CLIFF_TALUS_MAX};

/// the marker and its stem: gravel tan [design choice]; the held one brighter and bigger
const SCREE: [f32; 4] = [0.86, 0.66, 0.38, 1.0];
const HELD: [f32; 4] = [1.0, 0.92, 0.68, 1.0];
const HELD_K: f32 = DOT_SEL_K * 1.4;

/// A held scree handle.
#[derive(Clone, Copy)]
pub(super) struct ScreeDrag {
    piece: usize,
    point: usize,
    press: (f32, f32),
    /// the handle at the grab: the drag runs along the vertical through it
    pivot: Vec3,
    /// the foot and wall height at the grab (`ScreeMark`; a re-mesh during the drag moves the foot a little)
    foot: f32,
    wall: f32,
    /// the mouse ray's place on that vertical, and the point's talus, at the grab
    start: f32,
    talus: f32,
    /// the cursor has travelled past `DRAG_PX`
    moved: bool,
    /// the undo step is taken (at the first change)
    committed: bool,
}

/// Talus to the panel's two decimals, within its range.
fn rounded(t: f32) -> f32 {
    ((t * 100.0).round() / 100.0).clamp(0.0, CLIFF_TALUS_MAX)
}

impl WorldEdit {
    /// The selected cliff with its marks, while it shows and they still fit its points.
    fn scree_target(&self) -> Option<(usize, &CliffLook, &[ScreeMark])> {
        let s = self.sel?;
        let p = self.file.pieces.get(s).filter(|p| !self.is_hidden(s, p))?;
        let Shape::Cliff { points, look, .. } = &p.shape else { return None };
        let (_, marks) = self.cliff_scree.iter().find(|(i, m)| *i == s && m.len() == points.len())?;
        Some((s, look, marks))
    }

    /// The selected cliff's scree handles (game space), one per point; none for any other selection. The height follows
    /// the file's talus at once, the place under it the last re-mesh.
    pub fn scree_handles(&self) -> Vec<Vec3> {
        let Some((_, look, marks)) = self.scree_target() else { return Vec::new() };
        marks.iter().enumerate().map(|(i, m)| Vec3::new(m.top[0], m.foot + look.talus_of(i) * m.wall, m.top[2])).collect()
    }

    /// LMB on scree handle `i`: hold it. Nothing changes until the cursor travels (a click is no undo step). A ray
    /// straight down the handle's vertical grabs nothing.
    pub fn scree_press(&mut self, i: usize, cursor: (f32, f32), ray: (Vec3, Vec3)) {
        let Some(pivot) = self.scree_handles().get(i).copied() else { return };
        let Some((piece, look, marks)) = self.scree_target() else { return };
        let Some(start) = fill_gizmo::axis_param(pivot, Vec3::Y, ray) else { return };
        let (talus, foot, wall) = (look.talus_of(i), marks[i].foot, marks[i].wall);
        self.clear_vertex();
        self.hot = None;
        self.scree_drag = Some(ScreeDrag { piece, point: i, press: cursor, pivot, foot, wall, start, talus, moved: false, committed: false });
    }

    pub fn scree_dragging(&self) -> bool {
        self.scree_drag.is_some()
    }

    /// The mouse moved with a scree handle held: the point's talus is the grabbed one plus the height travelled, as a
    /// share of the wall. The first change takes the undo step and gives every point a talus of its own.
    pub fn scree_move(&mut self, cursor: (f32, f32), ray: (Vec3, Vec3)) {
        let Some(d) = &mut self.scree_drag else { return };
        if !d.moved && (cursor.0 - d.press.0).hypot(cursor.1 - d.press.1) < DRAG_PX {
            return;
        }
        d.moved = true;
        let d = *d;
        let Some(t) = fill_gizmo::axis_param(d.pivot, Vec3::Y, ray) else { return };
        let talus = rounded(d.talus + (t - d.start) / d.wall);
        if !d.committed {
            if talus == rounded(d.talus) {
                return;
            }
            self.commit();
            if let Some(held) = &mut self.scree_drag {
                held.committed = true;
            }
        }
        let Some(Shape::Cliff { points, look, .. }) = self.file.pieces.get_mut(d.piece).map(|p| &mut p.shape) else { return };
        if look.talus_at.is_empty() {
            look.talus_at = vec![look.talus; points.len()];
        }
        if let Some(v) = look.talus_at.get_mut(d.point) {
            *v = talus;
            self.dirty_mesh = true;
        }
    }

    /// The scree handles: a marker per point on a stem from the wall's foot; the held one stays on the vertical it was
    /// grabbed on and says its talus.
    pub(super) fn scree_gizmos(&self, g: &mut Gizmos, eye: Vec3) {
        let Some((_, look, marks)) = self.scree_target() else { return };
        for (i, (h, m)) in self.scree_handles().into_iter().zip(marks).enumerate() {
            let held = self.scree_drag.filter(|d| d.point == i);
            let (at, foot, k, c) = match held {
                Some(d) => (Vec3::new(d.pivot.x, d.foot + look.talus_of(i) * d.wall, d.pivot.z), d.foot, HELD_K, HELD),
                None => (h, m.foot, DOT_SEL_K, SCREE),
            };
            g.line(at.with_y(foot), at, c, true);
            dot(g, at, eye, at.distance(eye) * k, c);
            if held.is_some() {
                g.label(at, format!("talus {:.2}", look.talus_of(i)), c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cliff of three points with injected marks (no install): a 20 m wall over a foot at y 0.
    fn editor(words: &str) -> WorldEdit {
        let (file, w) = fill::from_text(&format!("Piece cliff Texture A Point 0 0 20 Point 30 0 20 Point 60 0 20 Height 20{words}\n"));
        assert!(w.is_empty(), "{w:?}");
        let marks = (0..3).map(|i| ScreeMark { top: [30.0 * i as f32, 6.0, -3.0], foot: 0.0, wall: 20.0 }).collect();
        WorldEdit { file, sel: Some(0), cliff_scree: vec![(0, marks)], mode: Mode::Move, ..Default::default() }
    }

    /// A level ray towards +Z that passes the handle's vertical at height `y`.
    fn side(x: f32, y: f32) -> (Vec3, Vec3) {
        (Vec3::new(x, y, -100.0), Vec3::Z)
    }

    fn look(e: &WorldEdit) -> &CliffLook {
        let Shape::Cliff { look, .. } = &e.file.pieces[0].shape else { panic!() };
        look
    }

    #[test]
    fn a_scree_drag_sets_only_its_points_talus_and_undoes() {
        let mut e = editor(" Talus 0.3");
        assert_eq!(e.scree_handles()[1], Vec3::new(30.0, 6.0, -3.0));
        let (n, pivot) = (handles(&e.file.pieces[0], 0.0).len(), e.gizmo_target().unwrap().pivot);
        e.scree_press(1, (100.0, 100.0), side(30.0, 6.0));
        assert!(e.scree_dragging() && e.dragging());
        // under the drag threshold: nothing yet
        e.scree_move((101.0, 101.0), side(30.0, 9.0));
        assert!(!e.can_undo() && look(&e).talus_at.is_empty());
        // 2 m up on a 20 m wall: a tenth more
        e.scree_move((100.0, 80.0), side(30.0, 8.0));
        assert_eq!(look(&e).talus_at, vec![0.3, 0.4, 0.3]);
        assert_eq!(e.scree_handles()[1].y, 8.0);
        // clamped at both ends, one undo step for the whole drag
        e.scree_move((100.0, 0.0), side(30.0, 90.0));
        assert_eq!(look(&e).talus_at, vec![0.3, CLIFF_TALUS_MAX, 0.3]);
        e.scree_move((100.0, 900.0), side(30.0, -90.0));
        assert_eq!(look(&e).talus_at, vec![0.3, 0.0, 0.3]);
        e.gizmo_release();
        assert!(!e.scree_dragging());
        // the point handles and the gizmo do not know about it
        assert_eq!(handles(&e.file.pieces[0], 0.0).len(), n);
        assert_eq!(e.gizmo_target().unwrap().pivot, pivot);
        assert_eq!(e.undo.len(), 1);
        e.file = e.undo.pop().unwrap();
        assert!(look(&e).talus_at.is_empty());
    }

    #[test]
    fn a_scree_click_changes_nothing_and_other_values_stay() {
        let mut e = editor(" Talus 0.1 0.2 0.3");
        e.scree_press(2, (100.0, 100.0), side(60.0, 6.0));
        // sideways past the threshold, the same height
        e.scree_move((140.0, 100.0), side(60.0, 6.0));
        e.gizmo_release();
        assert!(!e.can_undo() && !e.dirty_mesh);
        e.scree_press(0, (100.0, 100.0), side(0.0, 2.0));
        e.scree_move((100.0, 60.0), side(0.0, 3.0));
        assert_eq!(look(&e).talus_at, vec![0.15, 0.2, 0.3]);
    }

    #[test]
    fn only_a_selected_cliff_with_fitting_marks_has_scree_handles() {
        let e = editor("");
        assert_eq!(e.scree_handles().len(), 3);
        assert!(WorldEdit { sel: None, ..editor("") }.scree_handles().is_empty());
        assert!(WorldEdit { cliff_scree: vec![(0, Vec::new())], ..e }.scree_handles().is_empty());
        // a ray straight down grabs nothing
        let mut e = editor("");
        e.scree_press(0, (0.0, 0.0), (Vec3::new(0.0, 50.0, -3.0), Vec3::NEG_Y));
        assert!(!e.scree_dragging());
    }
}
