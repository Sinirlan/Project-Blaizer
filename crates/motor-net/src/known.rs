//! The allowed installs (#864, design choice): per track and car slot the fingerprint hashes of the game data whose
//! times count as official, `assets/net/known-installs.txt` (made by motor-sim's `fingerprints` example from the 1998
//! install and patch 3.0). Patches change only text, looks and sounds in the hashed files (re-notes/23-netcode.md),
//! so all of a slot's hashes drive alike: the server maps each to the slot's first one (`canonical`) where a game's
//! `Fingerprint` comes in, and every comparison after that (sessions, strict rooms, the weekly pin) treats them as one.

use std::sync::OnceLock;

use crate::proto::{Fingerprint, CAR_MAX, TRACK_MAX};

const TABLE: &str = include_str!("../../../assets/net/known-installs.txt");

/// Per slot, its known hashes, the canonical one first.
pub struct Known {
    pub tracks: [Vec<u32>; TRACK_MAX as usize],
    pub cars: [Vec<u32>; CAR_MAX as usize],
}

impl Known {
    /// The table's text: `Track N HASH LABEL...` / `Car N HASH LABEL...` lines, `#` comments. A bad line is an error with its
    /// number.
    pub fn parse(text: &str) -> Result<Known, String> {
        let mut k = Known { tracks: Default::default(), cars: Default::default() };
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |why: &str| format!("known-installs line {}: {why}", i + 1);
            let mut w = line.split_whitespace();
            let slots = match w.next().map(str::to_ascii_lowercase).as_deref() {
                Some("track") => &mut k.tracks[..],
                Some("car") => &mut k.cars[..],
                _ => return Err(at("not Track or Car")),
            };
            let n = w.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=slots.len()).contains(n)).ok_or_else(|| at("bad slot number"))?;
            let h = w.next().filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok()).filter(|&h| h != 0).ok_or_else(|| at("bad hash"))?;
            if slots[n - 1].contains(&h) {
                return Err(at("hash listed twice"));
            }
            slots[n - 1].push(h);
        }
        Ok(k)
    }

    /// The shipped table.
    pub fn get() -> &'static Known {
        static K: OnceLock<Known> = OnceLock::new();
        K.get_or_init(|| Known::parse(TABLE).unwrap_or_else(|e| panic!("{e}")))
    }

    fn canon(slot: &[u32], h: u32) -> u32 {
        if slot.contains(&h) { slot[0] } else { h }
    }

    /// `fp` with every known hash replaced by its slot's canonical one (unknown hashes, 0 and the tuning stay).
    pub fn canonical(&self, fp: &Fingerprint) -> Fingerprint {
        let mut out = *fp;
        for (h, slot) in out.tracks.iter_mut().zip(&self.tracks) {
            *h = Known::canon(slot, *h);
        }
        for (h, slot) in out.cars.iter_mut().zip(&self.cars) {
            *h = Known::canon(slot, *h);
        }
        out
    }

    /// A game with tuning `tune` and, per slot, its `i`-th hash (the last one for a slot with fewer): `0` = the canonical
    /// (1998) install, `usize::MAX` = the last listed (patch 3.0). For tests and tools.
    pub fn install(&self, tune: u32, i: usize) -> Fingerprint {
        let mut fp = Fingerprint { tune, ..Fingerprint::default() };
        for (h, s) in fp.tracks.iter_mut().zip(&self.tracks).chain(fp.cars.iter_mut().zip(&self.cars)) {
            *h = s.get(i).or(s.last()).copied().unwrap_or(0);
        }
        fp
    }

    /// Track `n` (1-based) has hash `h` of an allowed install.
    pub fn track(&self, n: u8, h: u32) -> bool {
        h != 0 && usize::from(n).checked_sub(1).and_then(|i| self.tracks.get(i)).is_some_and(|s| s.contains(&h))
    }

    pub fn car(&self, n: u8, h: u32) -> bool {
        h != 0 && usize::from(n).checked_sub(1).and_then(|i| self.cars.get(i)).is_some_and(|s| s.contains(&h))
    }
}

/// `Known::get().canonical(fp)`.
pub fn canonical(fp: &Fingerprint) -> Fingerprint {
    Known::get().canonical(fp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_table_parses_and_covers_every_slot() {
        let k = Known::get();
        assert!(k.tracks.iter().chain(&k.cars).all(|s| !s.is_empty()), "every track and car has an allowed install");
    }

    #[test]
    fn a_known_hash_maps_to_its_slot_s_first() {
        let k = Known::parse("Track 1 0000000a 1998\nTrack 1 0000000b 3.0\nCar 6 0000000c 1998\nCar 6 0000000d 3.0\n").unwrap();
        let fp = |t1: u32, c6: u32| {
            let mut f = Fingerprint { tune: 5, tracks: [9; 8], cars: [9; 14] };
            (f.tracks[0], f.cars[5]) = (t1, c6);
            f
        };
        assert_eq!(k.canonical(&fp(0xb, 0xd)), fp(0xa, 0xc));
        assert_eq!(k.canonical(&fp(0xa, 0xc)), fp(0xa, 0xc));
        assert_eq!(k.canonical(&fp(0xe, 0)), fp(0xe, 0), "unknown and absent stay");
        assert!(k.track(1, 0xb) && !k.track(1, 0xe) && !k.track(2, 0xa) && !k.track(0, 0xa) && !k.track(9, 0xa));
        assert!(k.car(6, 0xd) && !k.car(6, 0) && !k.car(15, 0xd));
    }

    #[test]
    fn bad_lines_are_errors() {
        for bad in ["Lap 1 0000000a", "Track 9 0000000a", "Track 1 00000000", "Track 1 abc", "Car 1 0000000a\nCar 1 0000000a"] {
            assert!(Known::parse(bad).is_err(), "{bad}");
        }
    }
}
