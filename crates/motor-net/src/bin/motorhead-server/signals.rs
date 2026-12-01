//! Ctrl-C, SIGTERM and closing the console ask the program to stop, so that the players get their goodbye
//! (`ServerHandle::stop` tells every connection that the server is closing) instead of a connection that just ends:
//! the game shows "the server shut down" at once, not after ten seconds of silence.
//!
//! A few system calls instead of a dependency (`motor-net` has none): `signal` on Unix, `SetConsoleCtrlHandler` on
//! Windows. The handlers only set a flag; the main loop looks at it.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// 0 = nothing was asked, else which signal came first (an index of `NAMES`).
static STOP: AtomicU8 = AtomicU8::new(0);
/// The shutdown is over. (Windows: a closing console window ends the process when its handler returns, so the
/// handler waits for this.)
static DONE: AtomicBool = AtomicBool::new(false);

const NAMES: [&str; 9] = ["", "interrupt (SIGINT)", "SIGTERM", "SIGHUP (the terminal went away)", "Ctrl-C", "Ctrl-Break", "the console window was closed", "logoff", "system shutdown"];

/// Start listening. Call once, before the server starts.
pub fn install() {
    sys::install();
}

/// What asked the program to stop, once something has.
pub fn requested() -> Option<&'static str> {
    match STOP.load(Ordering::Relaxed) {
        0 => None,
        n => Some(NAMES[usize::from(n)]),
    }
}

/// The program has said its goodbyes and is about to end.
pub fn finished() {
    DONE.store(true, Ordering::Relaxed);
}

#[cfg(unix)]
mod sys {
    use std::os::raw::c_int;
    use std::sync::atomic::Ordering;

    extern "C" {
        fn signal(signum: c_int, handler: usize) -> usize;
        fn _exit(status: c_int) -> !;
    }

    // the same numbers on Linux (x86, ARM), macOS and FreeBSD
    const SIGHUP: c_int = 1;
    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;
    const SIGTTIN: c_int = 21;
    const SIG_IGN: usize = 1;

    extern "C" fn on_signal(sig: c_int) {
        let code = match sig {
            SIGINT => 1,
            SIGTERM => 2,
            _ => 3,
        };
        // A second one while the first is still being served: the program is stuck, end it now (`_exit`, because
        // `exit` is not safe to call from a signal handler).
        if super::STOP.swap(code, Ordering::Relaxed) != 0 {
            unsafe { _exit(130) }
        }
    }

    pub fn install() {
        // SAFETY: `signal` with a handler that only does an atomic swap, and `_exit` after it, is what the C library
        // allows a handler to do.
        unsafe {
            for sig in [SIGINT, SIGTERM, SIGHUP] {
                let before = signal(sig, on_signal as *const () as usize);
                // a signal somebody ignored on purpose (`nohup`, a job in the background) stays ignored
                if before == SIG_IGN && sig != SIGTERM {
                    signal(sig, SIG_IGN);
                }
            }
            // A server started in the background of a terminal and left to read the console would be stopped by the
            // terminal: let that read fail instead. The server then runs without a console.
            signal(SIGTTIN, SIG_IGN);
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    /// Runs on a thread of its own. 0 Ctrl-C, 1 Ctrl-Break, 2 the console window closed, 5 logoff, 6 shutdown.
    unsafe extern "system" fn on_ctrl(kind: u32) -> i32 {
        let code = match kind {
            0 => 4,
            1 => 5,
            2 => 6,
            5 => 7,
            6 => 8,
            _ => return 0,
        };
        if super::STOP.swap(code, Ordering::Relaxed) != 0 && kind < 2 {
            // Ctrl-C again: the program is stuck, end it
            std::process::exit(130);
        }
        if kind >= 2 {
            // the system ends the process when this returns, and allows it about five seconds: wait for the goodbye
            for _ in 0..45 {
                if super::DONE.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        1
    }

    pub fn install() {
        // SAFETY: the handler is a plain function that lives as long as the program.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    pub fn install() {}
}
