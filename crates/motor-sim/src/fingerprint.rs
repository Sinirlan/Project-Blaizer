//! What a game races with, as hashes (#7 phase 6c, design choice): a network race is simulated by every game for its own
//! car, so two games with other track files, other car files or other physics tuning would race each other without
//! knowing. Each game hashes its files and its changed tunables once; the server compares them between the players of a
//! session (`motor_net::proto::Fingerprint` carries them, this module only computes). Self-reported: a diagnosis for
//! honest players, no protection against a cheat.
//!
//! - **track N**: `Game/TrackN.trk`, the files it names (`CollisionName`, `MaterialsName`, `SplineName`) and
//!   `Data/Material.mat`, the same inputs `World::load` and `load_centreline` read. 0 = the `.trk` is not in the install.
//! - **car N**: `Game/carNN.car` and its `CollisionName` hull. 0 = the install does not have the car (patch 3.0 adds 11-14).
//! - **tune**: the sorted `crate::module::NAME value` lines of the physics tunables that differ from their defaults
//!   (`tune.cfg`, the Constants page). Never 0.
//!
//! A hash is 64-bit FNV-1a (`motor_data::Fnv`) folded to 32 bits, with the file names mixed in so a file moved between two
//! slots changes it.

use std::path::Path;

use motor_data::{fs, Fnv};

/// Tracks 1..=8 and cars 1..=14, the numbering of the game (`motor_net::proto::TRACK_MAX` / `CAR_MAX`).
pub const TRACKS: usize = 8;
pub const CARS: usize = 14;

/// The hashes of one install. All of it is 0 for no install at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hashes {
    pub tune: u32,
    /// tracks 1..=8; 0 = not in the install
    pub tracks: [u32; TRACKS],
    /// cars 1..=14; 0 = not in the install
    pub cars: [u32; CARS],
}

/// The files of `sim` whose tunables are physics: the car, the body solver, the world and props, and the session's
/// respawn rules, and the fill's static solids (#674). The AI, the cameras, the network cars themselves and the HUD helpers do not change what a car does.
const PHYSICS_FILES: [&str; 6] = ["car.rs", "body.rs", "world.rs", "props.rs", "solids.rs", "session.rs"];

/// Tunables of a physics file that only the AI reads (`session.rs` holds the AI's difficulty rows too).
fn ai_only(name: &str) -> bool {
    name.starts_with("BEGINNER_") || name.starts_with("AI_")
}

/// Whether a tunable of this crate belongs in the tuning hash: `file` is `Meta::file` (workspace relative, `\` on Windows).
fn counts(file: &str, name: &str) -> bool {
    let file = file.replace('\\', "/");
    let Some(rest) = file.strip_prefix("crates/motor-sim/src/") else { return false };
    PHYSICS_FILES.contains(&rest) && !ai_only(name)
}

/// The tuning as text: one `key value` line per changed physics tunable, sorted.
pub fn tune_lines() -> Vec<String> {
    let mut lines: Vec<String> = motor_tune::TUNABLES
        .iter()
        .filter(|t| t.modified() && counts(t.meta().file, t.meta().name))
        .map(|t| format!("{} {}", t.meta().key(), motor_tune::fmt(t.value(), t.num())))
        .collect();
    lines.sort();
    lines
}

/// The tuning hash (`tune_lines`; unchanged tuning has one too).
pub fn tune_hash() -> u32 {
    let mut h = Fnv::default();
    for l in tune_lines() {
        h.update(l.as_bytes());
        h.update(b"\n");
    }
    fold(h)
}

/// 64 bits to 32, never 0 (0 means "absent" to the protocol).
fn fold(h: Fnv) -> u32 {
    let v = h.finish();
    ((v ^ (v >> 32)) as u32).max(1)
}

/// One file into the hash with its name; a file that is missing (a track naming a file the install lacks) counts as a
/// different value from an empty one.
fn mix(h: &mut Fnv, root: &Path, rel: &str) {
    h.update(rel.to_ascii_lowercase().as_bytes());
    match fs::read(root, rel) {
        Ok(b) => {
            h.update(&[1]);
            h.update(&(b.len() as u64).to_le_bytes());
            h.update(&b);
        }
        Err(_) => h.update(&[0]),
    }
}

/// The first value of key `k` of a parsed game config.
fn first(c: &motor_data::cfg::Config, k: &str) -> Option<String> {
    c.get(k).and_then(|e| e.values.first().cloned())
}

/// One input of a track or car hash, in hashing order (`inputs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// a file, as the install names it (mixed with its name; a missing file is a value of its own)
    File(String),
    /// the config has no `key` naming a file (`CollisionName`, ...)
    NoKey(&'static str),
}

/// What the hash of a track or car (`Kind`) reads; `None` when its config is not in the install. The snapshot tool
/// (`examples/fingerprints.rs`) uses it to say which file two installs differ in.
pub fn inputs(root: &Path, kind: Kind, n: u32) -> Option<Vec<Input>> {
    let (name, keys): (String, &[&'static str]) = match kind {
        Kind::Track => (format!("Game/Track{n}.trk"), &["CollisionName", "MaterialsName", "SplineName"]),
        Kind::Car => (format!("Game/car{n:02}.car"), &["CollisionName"]),
    };
    let cfg = fs::config(root, &name).ok()?;
    let mut out = vec![Input::File(name)];
    out.extend(keys.iter().map(|&k| first(&cfg, k).map_or(Input::NoKey(k), Input::File)));
    if kind == Kind::Track {
        out.push(Input::File("Data/Material.mat".into()));
    }
    Some(out)
}

/// A track or a car.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Track,
    Car,
}

fn hash_of(root: &Path, kind: Kind, n: u32) -> u32 {
    let Some(inputs) = inputs(root, kind, n) else { return 0 };
    let mut h = Fnv::default();
    for i in &inputs {
        match i {
            Input::File(f) => mix(&mut h, root, f),
            Input::NoKey(_) => h.update(&[2]),
        }
    }
    fold(h)
}

/// The hash of track `n`; 0 when `Game/TrackN.trk` is not in the install.
pub fn track_hash(root: &Path, n: u32) -> u32 {
    hash_of(root, Kind::Track, n)
}

/// The hash of car `n`; 0 when `Game/carNN.car` is not in the install.
pub fn car_hash(root: &Path, n: u32) -> u32 {
    hash_of(root, Kind::Car, n)
}

/// Everything: reads the track and car files, so run it on a thread.
pub fn compute(root: &Path) -> Hashes {
    let mut out = Hashes { tune: tune_hash(), ..Hashes::default() };
    for (i, t) in out.tracks.iter_mut().enumerate() {
        *t = track_hash(root, i as u32 + 1);
    }
    for (i, c) in out.cars.iter_mut().enumerate() {
        *c = car_hash(root, i as u32 + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_physics_files_count() {
        assert!(counts("crates/motor-sim/src/car.rs", "SPRING"));
        assert!(counts("crates\\motor-sim\\src\\world.rs", "GRAVITY"));
        assert!(!counts("crates/motor-sim/src/ai.rs", "X"));
        assert!(!counts("crates/motor-sim/src/tvcam.rs", "X"));
        assert!(!counts("crates/motor-sim/src/netcar.rs", "NET_MAX_PREDICT"));
        assert!(!counts("crates/motor-sim/src/race.rs", "TURN_DEG"));
        assert!(!counts("crates/motor-sim/src/session.rs", "BEGINNER_CORNER_GRIP"));
        assert!(counts("crates/motor-sim/src/session.rs", "PHYSICS_HZ"));
        assert!(!counts("crates/motorview/src/drive.rs", "STEER"));
    }

    #[test]
    fn a_hash_is_never_zero() {
        assert_ne!(tune_hash(), 0);
        assert_ne!(fold(Fnv::default()), 0);
    }

    /// An install of two cars and a track, as `Game/` files; the hashes follow every file they read.
    #[test]
    fn a_hash_follows_its_files() {
        let dir = std::env::temp_dir().join(format!("motor-fp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Game")).unwrap();
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        let put = |rel: &str, text: &str| std::fs::write(dir.join(rel), text).unwrap();
        put("Game/Track1.trk", "CollisionName Game/t1.col\nMaterialsName Game/t1.srf\nSplineName Game/t1.mot\n");
        put("Game/t1.col", "hull one");
        put("Game/t1.srf", "Material Tarmac\n");
        put("Game/t1.mot", "spline");
        put("Data/Material.mat", "materials");
        put("Game/car01.car", "CollisionName Game/c1.col\nMass 1000\n");
        put("Game/c1.col", "car hull");

        let a = compute(&dir);
        assert_ne!(a.tracks[0], 0);
        assert_ne!(a.cars[0], 0);
        assert!(a.tracks[1..].iter().chain(&a.cars[1..]).all(|&h| h == 0), "tracks and cars the install lacks are 0");
        assert_eq!(a, compute(&dir), "the same files, the same hashes");

        // every input of a track changes its hash, and none changes a car's
        for f in ["Game/Track1.trk", "Game/t1.col", "Game/t1.srf", "Game/t1.mot", "Data/Material.mat"] {
            let old = std::fs::read(dir.join(f)).unwrap();
            let mut new = old.clone();
            new.push(b' ');
            std::fs::write(dir.join(f), &new).unwrap();
            let b = compute(&dir);
            assert_ne!(b.tracks[0], a.tracks[0], "{f}");
            assert_eq!(b.cars[0], a.cars[0], "{f}");
            std::fs::write(dir.join(f), old).unwrap();
        }
        // the car file and its hull change the car's hash only
        for f in ["Game/car01.car", "Game/c1.col"] {
            let old = std::fs::read(dir.join(f)).unwrap();
            let mut new = old.clone();
            new.push(b' ');
            std::fs::write(dir.join(f), &new).unwrap();
            let b = compute(&dir);
            assert_ne!(b.cars[0], a.cars[0], "{f}");
            assert_eq!(b.tracks[0], a.tracks[0], "{f}");
            std::fs::write(dir.join(f), old).unwrap();
        }
        // a file the track names that is missing is a difference too
        std::fs::remove_file(dir.join("Game/t1.mot")).unwrap();
        assert_ne!(compute(&dir).tracks[0], a.tracks[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The tuning hash of the real install's first car is stable across calls (the real files, when present).
    #[test]
    fn the_real_install_hashes_every_track_and_car_it_has() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let h = compute(&root);
        assert!(h.tracks.iter().all(|&t| t != 0), "{:?}", h.tracks);
        assert!(h.cars[..10].iter().all(|&c| c != 0), "{:?}", h.cars);
        let mut all: Vec<u32> = h.tracks.iter().chain(&h.cars).copied().filter(|&x| x != 0).collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "every track and car has a hash of its own");
    }
}
