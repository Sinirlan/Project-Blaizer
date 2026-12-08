//! #864: the allowed installs' table (`assets/net/known-installs.txt`, `motor_net::known`) holds what this crate's
//! `fingerprint` makes of the installs it came from: a change to the hash or to the files it reads must regenerate it
//! (`cargo run --release -p motor-sim --example fingerprints`). Checked with `installed_game/` and, when the variable
//! `MOTORHEAD_EXTRA_INSTALLS` names them (folders split like `PATH`), the other installs on this machine.

use motor_net::known::Known;
use motor_sim::fingerprint::compute;
use std::path::PathBuf;

#[test]
fn the_local_installs_are_in_the_table() {
    let k = Known::get();
    let mut roots = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../installed_game")];
    roots.extend(std::env::var_os("MOTORHEAD_EXTRA_INSTALLS").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default());
    for root in roots.iter().filter(|r| r.join("Game").is_dir()) {
        let h = compute(root);
        for (i, &t) in h.tracks.iter().enumerate().filter(|(_, t)| **t != 0) {
            assert!(k.track(i as u8 + 1, t), "{}: track {} {t:08x} is not in the table", root.display(), i + 1);
        }
        for (i, &c) in h.cars.iter().enumerate().filter(|(_, c)| **c != 0) {
            assert!(k.car(i as u8 + 1, c), "{}: car {} {c:08x} is not in the table", root.display(), i + 1);
        }
    }
}
