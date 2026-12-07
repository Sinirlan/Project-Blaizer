//! motorview — viewer and driving test for Motorhead tracks and cars (user-supplied install). A thin program: the app is
//! `motorview::viewer` (#793), which holds the usage text and the key list; the options are in `docs/commands.md`.

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("motorview {}", motor_version::DISPLAY);
        return;
    }
    motorview::log_to_terminal();
    motorview::viewer::run(std::env::args().collect(), motorview::viewer::Profile::Dev);
}
