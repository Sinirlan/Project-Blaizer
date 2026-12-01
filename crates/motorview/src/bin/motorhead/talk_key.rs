//! Push to talk (#569): a pad or wheel button holds the key combination that a voice chat running beside the game
//! (Discord) listens for, since Discord cannot bind a gamepad. The player records the combination in the Controls
//! page; while the bound button is held, `TalkKey` holds it: the modifiers go down first, then the key, and they
//! come up in reverse. Linux: a uinput virtual keyboard (`/dev/uinput`, the user needs write access). Windows:
//! `SendInput` with scan codes. [design choice: the original has no voice chat.]
//!
//! The keys come back to the game window as ordinary key events (the compositor delivers them to the focused
//! window), so `TalkKey::masks` tells the key handler to ignore them while the combination is held.

use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

use crate::controls::Code;

/// The most keys one combination holds (three modifiers and a key).
pub const MAX_KEYS: usize = 4;
/// How long the key events of a released combination are still ignored: they are delivered a little late.
const TAIL: Duration = Duration::from_millis(300);

/// Every key the combination may use: the key, its Linux evdev code and its set-1 scan code (`0xE0xx` = extended).
/// DirectInput's key numbers are the scan codes, so the DirectInput names of `controls::KEYS` name them all.
const MAP: &[(KeyCode, u16, u16)] = {
    use KeyCode::*;
    &[
        (Escape, 1, 0x01), (Digit1, 2, 0x02), (Digit2, 3, 0x03), (Digit3, 4, 0x04), (Digit4, 5, 0x05), (Digit5, 6, 0x06),
        (Digit6, 7, 0x07), (Digit7, 8, 0x08), (Digit8, 9, 0x09), (Digit9, 10, 0x0A), (Digit0, 11, 0x0B), (Minus, 12, 0x0C),
        (Equal, 13, 0x0D), (Backspace, 14, 0x0E), (Tab, 15, 0x0F), (KeyQ, 16, 0x10), (KeyW, 17, 0x11), (KeyE, 18, 0x12),
        (KeyR, 19, 0x13), (KeyT, 20, 0x14), (KeyY, 21, 0x15), (KeyU, 22, 0x16), (KeyI, 23, 0x17), (KeyO, 24, 0x18),
        (KeyP, 25, 0x19), (BracketLeft, 26, 0x1A), (BracketRight, 27, 0x1B), (Enter, 28, 0x1C), (ControlLeft, 29, 0x1D),
        (KeyA, 30, 0x1E), (KeyS, 31, 0x1F), (KeyD, 32, 0x20), (KeyF, 33, 0x21), (KeyG, 34, 0x22), (KeyH, 35, 0x23),
        (KeyJ, 36, 0x24), (KeyK, 37, 0x25), (KeyL, 38, 0x26), (Semicolon, 39, 0x27), (Quote, 40, 0x28), (Backquote, 41, 0x29),
        (ShiftLeft, 42, 0x2A), (Backslash, 43, 0x2B), (KeyZ, 44, 0x2C), (KeyX, 45, 0x2D), (KeyC, 46, 0x2E), (KeyV, 47, 0x2F),
        (KeyB, 48, 0x30), (KeyN, 49, 0x31), (KeyM, 50, 0x32), (Comma, 51, 0x33), (Period, 52, 0x34), (Slash, 53, 0x35),
        (ShiftRight, 54, 0x36), (NumpadMultiply, 55, 0x37), (AltLeft, 56, 0x38), (Space, 57, 0x39), (CapsLock, 58, 0x3A),
        (F1, 59, 0x3B), (F2, 60, 0x3C), (F3, 61, 0x3D), (F4, 62, 0x3E), (F5, 63, 0x3F), (F6, 64, 0x40), (F7, 65, 0x41),
        (F8, 66, 0x42), (F9, 67, 0x43), (F10, 68, 0x44), (NumLock, 69, 0x45), (ScrollLock, 70, 0x46), (Numpad7, 71, 0x47),
        (Numpad8, 72, 0x48), (Numpad9, 73, 0x49), (NumpadSubtract, 74, 0x4A), (Numpad4, 75, 0x4B), (Numpad5, 76, 0x4C),
        (Numpad6, 77, 0x4D), (NumpadAdd, 78, 0x4E), (Numpad1, 79, 0x4F), (Numpad2, 80, 0x50), (Numpad3, 81, 0x51),
        (Numpad0, 82, 0x52), (NumpadDecimal, 83, 0x53), (IntlBackslash, 86, 0x56), (F11, 87, 0x57), (F12, 88, 0x58),
        (F13, 183, 0x64), (F14, 184, 0x65), (F15, 185, 0x66), (F16, 186, 0x67), (F17, 187, 0x68), (F18, 188, 0x69),
        (F19, 189, 0x6A), (F20, 190, 0x6B), (F21, 191, 0x6C), (F22, 192, 0x6D), (F23, 193, 0x6E), (F24, 194, 0x76),
        (KanaMode, 93, 0x70), (Convert, 92, 0x79), (NonConvert, 94, 0x7B), (IntlYen, 124, 0x7D), (NumpadEqual, 117, 0x59),
        (NumpadComma, 121, 0x7E), (NumpadEnter, 96, 0xE01C), (ControlRight, 97, 0xE01D), (NumpadDivide, 98, 0xE035),
        (PrintScreen, 99, 0xE037), (AltRight, 100, 0xE038), (Home, 102, 0xE047), (ArrowUp, 103, 0xE048), (PageUp, 104, 0xE049),
        (ArrowLeft, 105, 0xE04B), (ArrowRight, 106, 0xE04D), (End, 107, 0xE04F), (ArrowDown, 108, 0xE050),
        (PageDown, 109, 0xE051), (Insert, 110, 0xE052), (Delete, 111, 0xE053), (SuperLeft, 125, 0xE05B),
        (SuperRight, 126, 0xE05C), (ContextMenu, 127, 0xE05D),
    ]
};

/// Control, Shift, Alt and the Windows / Meta key, either side: the keys a combination is held with.
pub fn is_modifier(k: KeyCode) -> bool {
    matches!(
        k,
        KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight
    )
}

/// The key can be sent (it has a scan code), and is not Escape, which cancels the capture.
pub fn usable(k: KeyCode) -> bool {
    k != KeyCode::Escape && MAP.iter().any(|m| m.0 == k)
}

/// A combination the emitter accepts: one to `MAX_KEYS` usable keys, no repeats.
pub fn valid(keys: &[KeyCode]) -> bool {
    !keys.is_empty() && keys.len() <= MAX_KEYS && keys.iter().all(|&k| usable(k)) && keys.iter().enumerate().all(|(i, k)| !keys[..i].contains(k))
}

/// The combination in the settings file: DirectInput key names joined by `+` (`LeftControl+LeftShift+M`).
pub fn name(keys: &[KeyCode]) -> String {
    keys.iter().map(|&k| Code::Key(k).name()).collect::<Vec<_>>().join("+")
}

/// A combination from the settings file; empty when any part is unknown or the whole is not `valid`.
pub fn parse(s: &str) -> Vec<KeyCode> {
    let keys: Vec<KeyCode> = s.split('+').filter_map(|p| match Code::parse(p.trim()) {
        Some(Code::Key(k)) => Some(k),
        _ => None,
    }).collect();
    if keys.len() == s.split('+').count() && valid(&keys) {
        keys
    } else {
        Vec::new()
    }
}

/// The combination as shown on a key cap (`CTRL + SHIFT + M`).
pub fn label(keys: &[KeyCode]) -> String {
    use KeyCode::*;
    keys.iter()
        .map(|&k| match k {
            ControlLeft => "CTRL".to_string(),
            ControlRight => "R-CTRL".into(),
            ShiftLeft => "SHIFT".into(),
            ShiftRight => "R-SHIFT".into(),
            AltLeft => "ALT".into(),
            AltRight => "R-ALT".into(),
            SuperLeft => "WIN".into(),
            SuperRight => "R-WIN".into(),
            Backspace => "BACKSPACE".into(),
            ArrowUp => "UP".into(),
            ArrowDown => "DOWN".into(),
            ArrowLeft => "LEFT".into(),
            ArrowRight => "RIGHT".into(),
            k => Code::Key(k).name().to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// A key held down by the player while the combination is captured: modifiers in the order pressed, then the key
/// (a non-modifier ends the capture with it), or the modifiers alone once one of them is let go.
#[derive(Default, Debug)]
pub struct Recorder {
    mods: Vec<KeyCode>,
}

impl Recorder {
    /// A key went down: the finished combination, or `None` while only modifiers are down.
    pub fn down(&mut self, k: KeyCode) -> Option<Vec<KeyCode>> {
        if is_modifier(k) {
            if !self.mods.contains(&k) && self.mods.len() < MAX_KEYS - 1 {
                self.mods.push(k);
            }
            return None;
        }
        // a key that cannot be sent is not taken, and the modifiers wait for another
        if !usable(k) {
            return None;
        }
        let mut keys = std::mem::take(&mut self.mods);
        keys.push(k);
        Some(keys).filter(|k| valid(k))
    }

    /// A key went up: the modifiers pressed so far when one of them is let go before any other key.
    pub fn up(&mut self, k: KeyCode) -> Option<Vec<KeyCode>> {
        if self.mods.contains(&k) {
            return Some(std::mem::take(&mut self.mods)).filter(|m| valid(m));
        }
        None
    }

    pub fn clear(&mut self) {
        self.mods.clear();
    }
}

/// The virtual keyboard and the combination it holds.
pub struct TalkKey {
    keys: Vec<KeyCode>,
    down: bool,
    changed: Instant,
    dev: sys::Device,
}

impl TalkKey {
    /// Make the keyboard for this combination (Linux: the device needs a moment before the desktop uses it).
    pub fn open(keys: &[KeyCode]) -> Result<TalkKey, String> {
        if !valid(keys) {
            return Err("that key combination cannot be sent".into());
        }
        let dev = sys::Device::open(&scans(keys))?;
        Ok(TalkKey { keys: keys.to_vec(), down: false, changed: Instant::now().checked_sub(TAIL * 2).unwrap_or_else(Instant::now), dev })
    }

    pub fn keys(&self) -> &[KeyCode] {
        &self.keys
    }

    /// Hold or let go of the combination (nothing is sent when it is already so).
    pub fn set(&mut self, down: bool) {
        if down == self.down {
            return;
        }
        self.down = down;
        self.changed = Instant::now();
        self.dev.send(&scans(&self.keys), down);
    }

    /// The desktop returns the combination's keys to the game: ignore them while it is held and just after.
    pub fn masks(&self, k: KeyCode) -> bool {
        self.keys.contains(&k) && (self.down || self.changed.elapsed() < TAIL)
    }
}

impl Drop for TalkKey {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// The platform's codes of the keys: evdev on Linux, set-1 scan codes on Windows.
fn scans(keys: &[KeyCode]) -> Vec<u16> {
    keys.iter().filter_map(|k| MAP.iter().find(|m| m.0 == *k)).map(|m| if cfg!(windows) { m.2 } else { m.1 }).collect()
}

#[cfg(target_os = "linux")]
mod sys {
    use std::io;

    // linux/uinput.h: _IOW('U', 100, int), _IOW('U', 101, int), _IOW('U', 3, struct uinput_setup), _IO('U', 1), _IO('U', 2)
    const UI_SET_EVBIT: u64 = 0x4004_5564;
    const UI_SET_KEYBIT: u64 = 0x4004_5565;
    const UI_DEV_SETUP: u64 = 0x405C_5503;
    const UI_DEV_CREATE: u64 = 0x5501;
    const UI_DEV_DESTROY: u64 = 0x5502;
    const EV_SYN: u16 = 0;
    const EV_KEY: u16 = 1;
    const BUS_VIRTUAL: u16 = 0x06;

    /// A uinput keyboard that can send only the combination's keys (and the standard block, which makes the
    /// desktop treat it as a keyboard).
    pub struct Device {
        fd: libc::c_int,
    }

    impl Device {
        pub fn open(codes: &[u16]) -> Result<Device, String> {
            let fd = unsafe { libc::open(c"/dev/uinput".as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) };
            if fd < 0 {
                let e = io::Error::last_os_error();
                return Err(match e.kind() {
                    io::ErrorKind::PermissionDenied => "no write access to /dev/uinput".into(),
                    io::ErrorKind::NotFound => "/dev/uinput is missing (load the uinput kernel module)".into(),
                    _ => format!("/dev/uinput: {e}"),
                });
            }
            let dev = Device { fd };
            let ioctl = |req: u64, arg: libc::c_int| unsafe { libc::ioctl(fd, req as _, arg) };
            let mut ok = ioctl(UI_SET_EVBIT, EV_KEY as _) >= 0;
            for code in (1u16..=88).chain(codes.iter().copied()) {
                ok &= ioctl(UI_SET_KEYBIT, code as _) >= 0;
            }
            let mut setup: libc::uinput_setup = unsafe { std::mem::zeroed() };
            setup.id.bustype = BUS_VIRTUAL;
            setup.id.vendor = 0x1209;
            setup.id.product = 0x4d48;
            for (d, s) in setup.name.iter_mut().zip(b"Motorhead push to talk") {
                *d = *s as libc::c_char;
            }
            ok &= unsafe { libc::ioctl(fd, UI_DEV_SETUP as _, &setup) } >= 0;
            ok &= unsafe { libc::ioctl(fd, UI_DEV_CREATE as _) } >= 0;
            if !ok {
                return Err(format!("cannot create the virtual keyboard: {}", io::Error::last_os_error()));
            }
            Ok(dev)
        }

        /// Press the keys in order, or release them in reverse, with one report.
        pub fn send(&self, codes: &[u16], down: bool) {
            let ev = |type_: u16, code: u16, value: i32| libc::input_event { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_, code, value };
            let mut buf: Vec<libc::input_event> = Vec::with_capacity(codes.len() + 1);
            if down {
                buf.extend(codes.iter().map(|&c| ev(EV_KEY, c, 1)));
            } else {
                buf.extend(codes.iter().rev().map(|&c| ev(EV_KEY, c, 0)));
            }
            buf.push(ev(EV_SYN, 0, 0));
            let n = std::mem::size_of_val(buf.as_slice());
            if unsafe { libc::write(self.fd, buf.as_ptr().cast(), n) } < 0 {
                log::warn!(target: "input", "push to talk: {}", io::Error::last_os_error());
            }
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            unsafe {
                libc::ioctl(self.fd, UI_DEV_DESTROY as _);
                libc::close(self.fd);
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE};

    /// Nothing to set up: `SendInput` types into whatever window has the focus.
    pub struct Device;

    impl Device {
        pub fn open(_: &[u16]) -> Result<Device, String> {
            Ok(Device)
        }

        /// Press the keys in order, or release them in reverse, as scan codes (`0xE0xx` = extended keys).
        pub fn send(&self, codes: &[u16], down: bool) {
            let key = |c: u16| {
                let flags = KEYEVENTF_SCANCODE | if c & 0xFF00 == 0xE000 { KEYEVENTF_EXTENDEDKEY } else { 0 } | if down { 0 } else { KEYEVENTF_KEYUP };
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: c & 0xFF, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
            };
            let inputs: Vec<INPUT> = if down { codes.iter().map(|&c| key(c)).collect() } else { codes.iter().rev().map(|&c| key(c)).collect() };
            let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
            if sent != inputs.len() as u32 {
                log::warn!(target: "input", "push to talk: SendInput sent {sent} of {}", inputs.len());
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod sys {
    pub struct Device;

    impl Device {
        pub fn open(_: &[u16]) -> Result<Device, String> {
            Err("push to talk works on Linux and Windows only".into())
        }

        pub fn send(&self, _: &[u16], _: bool) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    #[test]
    fn combos_round_trip() {
        let c = vec![ControlLeft, ShiftLeft, KeyM];
        assert_eq!(name(&c), "LeftControl+LeftShift+M");
        assert_eq!(parse(&name(&c)), c);
        assert_eq!(parse("F13"), vec![F13]);
        assert_eq!(label(&c), "CTRL + SHIFT + M");
        // an unknown part, a repeat, Escape, an empty string and too many keys give nothing
        for bad in ["", "LeftControl+Nope", "M+M", "Escape", "A+B+C+D+E", "+"] {
            assert!(parse(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn every_key_name_parses() {
        for &(k, ..) in MAP {
            if k != Escape {
                assert_eq!(parse(&name(&[k])), vec![k], "{k:?}");
            }
        }
    }

    #[test]
    fn recorder_collects_modifiers_then_the_key() {
        let mut r = Recorder::default();
        assert_eq!(r.down(ControlLeft), None);
        assert_eq!(r.down(ShiftLeft), None);
        assert_eq!(r.down(KeyM), Some(vec![ControlLeft, ShiftLeft, KeyM]));
        // a lone modifier: recorded when it comes up
        assert_eq!(r.down(ControlLeft), None);
        assert_eq!(r.up(ControlLeft), Some(vec![ControlLeft]));
        // two modifiers: the first let go ends it with both
        assert_eq!(r.down(AltLeft), None);
        assert_eq!(r.down(ControlLeft), None);
        assert_eq!(r.up(AltLeft), Some(vec![AltLeft, ControlLeft]));
        // a key with no modifier; a key that cannot be sent is not taken
        assert_eq!(r.down(F8), Some(vec![F8]));
        assert_eq!(r.down(Fn), None);
        assert_eq!(r.up(KeyA), None);
    }

    #[test]
    fn modifiers_are_sent_first() {
        let codes = scans(&[ControlRight, KeyM]);
        assert_eq!(codes, if cfg!(windows) { vec![0xE01D, 0x32] } else { vec![97, 50] });
        assert!(MAP.iter().all(|m| m.1 < 256 && (m.2 < 0x80 || m.2 >> 8 == 0xE0)));
    }
}

#[cfg(test)]
mod hardware {
    use super::*;

    /// Needs /dev/uinput: holds Ctrl+Shift+F13 for four seconds (`cargo test -- --ignored hold_combo`).
    #[test]
    #[ignore]
    fn hold_combo() {
        let mut t = TalkKey::open(&[KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::F13]).expect("open");
        std::thread::sleep(Duration::from_secs(2));
        t.set(true);
        assert!(t.masks(KeyCode::F13));
        std::thread::sleep(Duration::from_secs(4));
        t.set(false);
        assert!(t.masks(KeyCode::F13), "the tail");
        std::thread::sleep(Duration::from_millis(500));
        assert!(!t.masks(KeyCode::F13));
    }
}
