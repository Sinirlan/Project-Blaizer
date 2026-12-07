//! motorworld — the Motorhead World Editor for players and modders (#793): the viewer's host (`motorview::viewer`) with the
//! World profile, opened on a track's Remaster world fill. Saves `remaster/fill/trackNN.fill` in the install, which the
//! game reads at the next track load. A thin program like `motorview`; usage: `motorworld --help`.

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("motorworld {}", motor_version::DISPLAY);
        return;
    }
    motorview::log_to_terminal();
    motorview::viewer::run(std::env::args().collect(), motorview::viewer::Profile::World);
}
