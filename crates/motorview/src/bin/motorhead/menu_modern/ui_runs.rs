//! REMASTER #571 (phase 4, #297): cached vertex runs. A Glass helper that reads no clock appends the same vertices,
//! glow sources and click regions for the same arguments every frame; `cached` keeps what one call appended and
//! appends it again on the next call with the same key, so neither its meshes nor `Batch::mesh`'s de-indexing run
//! again. The immediate-mode code stays as it is: a run is a call wrapped in `cached` with every argument in its key
//! [design choice: whole layers mix animated and still shapes, so they are not cached].
//!
//! Rules for a cached call: its key holds every value it reads (the batch's own state, `Batch::state_key`, and
//! whether click regions are recorded are added here), it reads no clock, and it leaves the batch's clip as it found
//! it. A mesh may be split into a cached part and a live part when the cached shapes come first: `Batch::mesh` appends
//! vertices and glow in the mesh's order, so the bytes stay the same. `--ui-check` proves it per frame.

use super::menu_hits;
use super::Glass;
use motorview::ui::{Batch, UiVertex};
use motorview::ui_vector::{GenCache, Weigh};
use std::cell::RefCell;

/// UI vertices one generation of the run cache holds (64 bytes each): a Glass frame's cached runs are a few 100 k.
const RUN_GEN_VERTS: usize = 1 << 21;

/// A run's key: the helper's name and every argument, as `u32`s (compared whole, never by hash alone).
pub(crate) struct RunKey(Vec<u32>);

impl RunKey {
    pub(crate) fn new(name: &str) -> RunKey {
        RunKey(Vec::with_capacity(32)).s(name)
    }
    pub(crate) fn f(mut self, v: f32) -> RunKey {
        self.0.push(v.to_bits());
        self
    }
    pub(crate) fn u(mut self, v: usize) -> RunKey {
        self.0.push(v as u32);
        self.0.push((v as u64 >> 32) as u32);
        self
    }
    pub(crate) fn b(mut self, v: bool) -> RunKey {
        self.0.push(u32::from(v));
        self
    }
    pub(crate) fn s(mut self, v: &str) -> RunKey {
        self.0.push(v.len() as u32);
        self.0.extend(v.bytes().map(u32::from));
        self
    }
    pub(crate) fn p(self, v: [f32; 2]) -> RunKey {
        self.f(v[0]).f(v[1])
    }
    pub(crate) fn rgba(self, v: [f32; 4]) -> RunKey {
        self.f(v[0]).f(v[1]).f(v[2]).f(v[3])
    }
    pub(crate) fn glass(self, d: Glass) -> RunKey {
        self.f(d.s).f(d.cw).f(d.px).f(d.ox)
    }
}

struct Run {
    verts: Vec<UiVertex>,
    glow: Vec<UiVertex>,
    hits: Vec<menu_hits::Hit>,
}

impl Weigh for Run {
    fn weight(&self) -> usize {
        1 + self.verts.len() + self.glow.len()
    }
}

struct Runs {
    on: bool,
    cache: GenCache<Run>,
}

thread_local! {
    static RUNS: RefCell<Runs> = RefCell::new(Runs { on: true, cache: GenCache::new(RUN_GEN_VERTS) });
}

/// Turn cached runs on or off for this thread (the UI check); on by default.
pub(crate) fn set_enabled(on: bool) {
    RUNS.with(|r| r.borrow_mut().on = on);
}

/// Append what `draw` appends to `b`, from the cache when a call with the same key was drawn before.
pub(crate) fn cached(b: &mut Batch, key: RunKey, draw: impl FnOnce(&mut Batch)) {
    if !RUNS.with(|r| r.borrow().on) {
        return draw(b);
    }
    let mut key = key.0;
    key.extend(b.state_key());
    key.push(u32::from(menu_hits::recording()));
    let hit = RUNS.with(|r| {
        let mut r = r.borrow_mut();
        let Some(run) = r.cache.get(&key) else { return false };
        b.verts.extend_from_slice(&run.verts);
        b.glow.extend_from_slice(&run.glow);
        menu_hits::replay(&run.hits);
        true
    });
    if hit {
        return;
    }
    let (v0, g0, h0, state) = (b.verts.len(), b.glow.len(), menu_hits::mark(), b.state_key());
    draw(b);
    // a run that changes the batch's state would leave it changed only on a miss
    debug_assert_eq!(state, b.state_key(), "a cached run must leave the batch's state as it found it");
    let run = Run { verts: b.verts[v0..].to_vec(), glow: b.glow[g0..].to_vec(), hits: menu_hits::since(h0) };
    RUNS.with(|r| r.borrow_mut().cache.insert(key.into(), run));
}
