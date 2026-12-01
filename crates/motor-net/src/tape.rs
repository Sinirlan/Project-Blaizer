//! A recorded network race (#412, our design): the car states the server relayed, kept per car, for the game to turn
//! into a Ghost-mode `.MDE` (the server has no game data: no track or car names, no car colours).
//!
//! The original's lobby command `/record 'demoname'` (re-notes/08 §8.9, `0x4768ac`) recorded on the owner's
//! machine; ours records on the server, so every car is its owner's own states, not one game's view of them.
//!
//! **Format** (`MHNT`, little-endian, `wire` strings):
//! `MHNT` · version u8 (2) · race u32 · track u8 · laps u8 · weather u8 (`weather::Weather`; version 2, #638) · name
//! (`RECORD_NAME_CHARS`) · cars u8, then per car (the index is the grid slot) player u16 · name (`NAME_CHARS`) ·
//! colour [3] · car u8 · states u32 · that many 70-byte `StateBody`s (the owner's race clock is inside each).
//! A version 1 tape (before #638) has no weather byte and reads as dry.
//!
//! **What is kept** (`TapeRec`): a car's state from the "3" on (race clock -6000 ms, where `.MDE` recordings start),
//! and only one every `TAPE_GAP_MS` of that car's clock: about 15 per second of the 30 a game sends, plenty for the
//! 62.5 ms `.MDE` records. 8 cars take about 8.5 KB per second; `max_bytes` stops the recording, the race goes on.
//!
//! **A best lap of the weekly challenge** (#578, `daily::ghost::LapTape`) is a tape too: one car, `laps` 1, `race` = the
//! lap time in ms, `name` = `official` or `unofficial`, the clocks from 0 at the lap's start. The race archive and the
//! game's Ghost list read it as any other.

use crate::proto::{PlayerId, StateBody, MAX_PLAYERS, NAME_CHARS, RECORD_NAME_CHARS, STATE_BYTES};
use crate::weather::Weather;
use crate::wire::{clean, Bad, Reader, Res, Writer};
use std::io::{Read, Seek, SeekFrom};

pub const MAGIC: [u8; 4] = *b"MHNT";
/// The version written; `head` reads 1 (no weather, dry) and 2.
pub const VERSION: u8 = 2;
/// A car's states are kept at least this far apart on its own clock (ms).
pub const TAPE_GAP_MS: f64 = 50.0;
/// The first race clock kept: the "3" of the countdown, 6 s before GO (`motor_sim::demo::GO_MS`).
pub const FROM_MS: f64 = -6000.0;

/// One car of the race.
#[derive(Debug, Clone, PartialEq)]
pub struct TapeCar {
    pub player: PlayerId,
    pub name: String,
    pub colour: [u8; 3],
    /// `GameN/carNN.car` number
    pub car: u8,
    /// in the order of their clocks
    pub states: Vec<[u8; STATE_BYTES]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tape {
    /// the session's race number (`Session::started`); also the id `TapeReady` names
    pub race: u32,
    /// `TrackN.trk` number
    pub track: u8,
    pub laps: u8,
    /// the race's weather (version 2, #638)
    pub weather: Weather,
    /// what the owner called it (`/record NAME`), may be empty
    pub name: String,
    /// by grid slot
    pub cars: Vec<TapeCar>,
}

/// The head up to the car count: magic, version, race, track, laps, the weather (version 2), the name.
fn head(r: &mut Reader) -> Res<(u32, u8, u8, Weather, String)> {
    if r.array::<4>()? != MAGIC {
        return Err(Bad);
    }
    let version = r.u8()?;
    if !(1..=VERSION).contains(&version) {
        return Err(Bad);
    }
    let (race, track, laps) = (r.u32()?, r.u8()?, r.u8()?);
    let weather = if version >= 2 { Weather::from_u8(r.u8()?)? } else { Weather::Dry };
    Ok((race, track, laps, weather, r.str(RECORD_NAME_CHARS)?))
}

impl Tape {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.bytes(&MAGIC).u8(VERSION).u32(self.race).u8(self.track).u8(self.laps).u8(self.weather as u8).str(&self.name, RECORD_NAME_CHARS);
        let n = self.cars.len().min(MAX_PLAYERS);
        w.u8(n as u8);
        for c in &self.cars[..n] {
            w.u16(c.player).str(&c.name, NAME_CHARS).bytes(&c.colour).u8(c.car).u32(c.states.len() as u32);
            for s in &c.states {
                w.bytes(s);
            }
        }
        w.buf
    }

    pub fn decode(b: &[u8]) -> Res<Tape> {
        let mut r = Reader::new(b);
        let (race, track, laps, weather, name) = head(&mut r)?;
        let n = usize::from(r.u8()?);
        if n > MAX_PLAYERS {
            return Err(Bad);
        }
        let mut cars = Vec::with_capacity(n);
        for _ in 0..n {
            let (player, name, colour, car) = (r.u16()?, r.str(NAME_CHARS)?, r.array()?, r.u8()?);
            let count = r.u32()? as usize;
            // never more than the bytes that are left can hold
            if count > r.left() / STATE_BYTES {
                return Err(Bad);
            }
            let states = (0..count).map(|_| r.array()).collect::<Res<Vec<_>>>()?;
            cars.push(TapeCar { player, name, colour, car, states });
        }
        r.end()?;
        Ok(Tape { race, track, laps, weather, name, cars })
    }

    /// The encoded size, without encoding.
    pub fn bytes(&self) -> usize {
        // magic, version, race, track, laps, weather, the name (a u16 length and its bytes as `Writer::str` writes
        // them), the count
        let head = 4 + 1 + 4 + 3 + 2 + clean(&self.name, RECORD_NAME_CHARS).len() + 1;
        head + self.cars.iter().take(MAX_PLAYERS).map(|c| 2 + 2 + clean(&c.name, NAME_CHARS).len() + 3 + 1 + 4 + c.states.len() * STATE_BYTES).sum::<usize>()
    }
}

/// What a tape says of itself, without its states: what the server's race archive lists (#563).
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub race: u32,
    pub track: u8,
    pub laps: u8,
    pub weather: Weather,
    pub name: String,
    /// by grid slot: the player's name, the `carNN.car` number, the states kept
    pub cars: Vec<(String, u8, u32)>,
}

/// The head of a tape and of each car is at most this long (the strings at 4 bytes a character).
const HEAD_MAX: usize = 4 + 1 + 4 + 1 + 1 + 1 + 2 + RECORD_NAME_CHARS * 4 + 1;
const CAR_HEAD_MAX: usize = 2 + 2 + NAME_CHARS * 4 + 3 + 1 + 4;

/// Up to `n` bytes from `at` on (fewer at the end).
fn chunk(f: &mut (impl Read + Seek), at: u64, n: usize) -> Res<Vec<u8>> {
    f.seek(SeekFrom::Start(at)).map_err(|_| Bad)?;
    let mut b = Vec::with_capacity(n);
    f.take(n as u64).read_to_end(&mut b).map_err(|_| Bad)?;
    Ok(b)
}

impl Info {
    /// The head of the tape in `f` (`len` bytes long), the states skipped: a few small reads, whatever the size.
    /// It checks what `Tape::decode` checks, but not the states themselves.
    pub fn read(f: &mut (impl Read + Seek), len: u64) -> Res<Info> {
        let head = chunk(f, 0, HEAD_MAX)?;
        let mut r = Reader::new(&head);
        let (race, track, laps, weather, name) = self::head(&mut r)?;
        let n = usize::from(r.u8()?);
        if n > MAX_PLAYERS {
            return Err(Bad);
        }
        let mut at = (head.len() - r.left()) as u64;
        let mut cars = Vec::with_capacity(n);
        for _ in 0..n {
            let b = chunk(f, at, CAR_HEAD_MAX)?;
            let mut r = Reader::new(&b);
            let (_player, name, _colour, car) = (r.u16()?, r.str(NAME_CHARS)?, r.array::<3>()?, r.u8()?);
            let count = r.u32()?;
            at += (b.len() - r.left()) as u64 + u64::from(count) * STATE_BYTES as u64;
            if at > len {
                return Err(Bad);
            }
            cars.push((name, car, count));
        }
        if at != len {
            return Err(Bad);
        }
        Ok(Info { race, track, laps, weather, name, cars })
    }
}

/// The recording of the running race (the server's side).
#[derive(Debug, Clone)]
pub struct TapeRec {
    tape: Tape,
    /// each car's clock of its last kept state
    last: Vec<Option<f64>>,
    bytes: usize,
    max_bytes: usize,
    /// `max_bytes` was reached: nothing more is kept
    pub full: bool,
}

impl TapeRec {
    /// `cars` without states: the grid.
    pub fn new(race: u32, track: u8, laps: u8, weather: Weather, name: &str, cars: Vec<TapeCar>, max_bytes: usize) -> TapeRec {
        let tape = Tape { race, track, laps, weather, name: name.to_owned(), cars };
        let bytes = tape.bytes();
        TapeRec { last: vec![None; tape.cars.len()], tape, bytes, max_bytes, full: false }
    }

    /// A state the server took for car `slot` (a valid one, newer than the car's last). True when this one filled
    /// the recording (the caller says so once).
    pub fn push(&mut self, slot: usize, body: &[u8; STATE_BYTES]) -> bool {
        let clock = StateBody::from_bytes(body).clock_ms;
        let (Some(car), false) = (self.tape.cars.get_mut(slot), self.full) else { return false };
        if clock < FROM_MS || self.last[slot].is_some_and(|l| clock < l + TAPE_GAP_MS) {
            return false;
        }
        if self.bytes + STATE_BYTES > self.max_bytes {
            self.full = true;
            return true;
        }
        car.states.push(*body);
        self.last[slot] = Some(clock);
        self.bytes += STATE_BYTES;
        false
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn finish(self) -> Tape {
        self.tape
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::MDE_BYTES;

    fn state(clock_ms: f64, seed: u8) -> [u8; STATE_BYTES] {
        StateBody { clock_ms, block: [seed; MDE_BYTES], vel: [1.0, 2.0, 3.0], ang: [0.0; 3], respawns: 0, lap: 0, keys: 0, finished_ms: None }.to_bytes()
    }

    fn grid(n: u16) -> Vec<TapeCar> {
        (0..n).map(|i| TapeCar { player: 10 + i, name: format!("Żółw {i}"), colour: [i as u8, 2, 3], car: 1 + i as u8, states: Vec::new() }).collect()
    }

    #[test]
    fn a_tape_round_trips_and_knows_its_size() {
        let mut t = Tape { race: 7, track: 2, laps: 3, weather: Weather::Heavy, name: "𝕎".repeat(RECORD_NAME_CHARS), cars: grid(8) };
        for (i, c) in t.cars.iter_mut().enumerate() {
            c.states = (0..i * 3).map(|k| state(k as f64 * 66.0, k as u8)).collect();
        }
        let b = t.encode();
        assert_eq!(b.len(), t.bytes());
        assert_eq!(Tape::decode(&b), Ok(t.clone()));
        // cut anywhere, padded, or another magic: refused, never a panic
        for n in 0..b.len() {
            assert_eq!(Tape::decode(&b[..n]), Err(Bad));
        }
        assert_eq!(Tape::decode(&[&b[..], &[0]].concat()), Err(Bad));
        let mut bad = b.clone();
        bad[0] = b'X';
        assert_eq!(Tape::decode(&bad), Err(Bad));
        // a count larger than the bytes left is refused before anything is allocated for it
        let empty = Tape { race: 1, track: 1, laps: 1, weather: Weather::Dry, name: String::new(), cars: grid(1) }.encode();
        let mut huge = empty.clone();
        let at = huge.len() - 4;
        huge[at..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Tape::decode(&huge), Err(Bad));
    }

    /// #638: a version 1 tape (no weather byte) still reads, as dry, in a decode and in the head; a weather code out of
    /// range or a version from the future is refused.
    #[test]
    fn a_version_1_tape_reads_as_dry() {
        let mut t = Tape { race: 3, track: 2, laps: 3, weather: Weather::Heavy, name: "Friday".into(), cars: grid(2) };
        t.cars[1].states = vec![state(0.0, 1), state(66.0, 2)];
        let v2 = t.encode();
        // the same race as version 1 wrote it: the weather byte (after magic, version, race, track, laps) left out
        let mut v1 = v2.clone();
        v1[4] = 1;
        v1.remove(4 + 1 + 4 + 2);
        let dry = Tape { weather: Weather::Dry, ..t.clone() };
        assert_eq!(Tape::decode(&v1), Ok(dry.clone()));
        let info = Info::read(&mut std::io::Cursor::new(&v1), v1.len() as u64).unwrap();
        assert_eq!((info.weather, info.cars.len()), (Weather::Dry, 2));
        let mut bad = v2.clone();
        bad[4 + 1 + 4 + 2] = 3;
        assert_eq!(Tape::decode(&bad), Err(Bad));
        let mut future = v2;
        future[4] = VERSION + 1;
        assert_eq!(Tape::decode(&future), Err(Bad));
    }

    #[test]
    fn the_head_alone_says_what_a_whole_decode_does() {
        let mut t = Tape { race: 4, track: 8, laps: 5, weather: Weather::Light, name: "𝕎".repeat(RECORD_NAME_CHARS), cars: grid(8) };
        for (i, c) in t.cars.iter_mut().enumerate() {
            c.states = (0..i * 3).map(|k| state(k as f64 * 66.0, k as u8)).collect();
        }
        let b = t.encode();
        let info = |b: &[u8]| Info::read(&mut std::io::Cursor::new(b), b.len() as u64);
        let want = Info { race: 4, track: 8, laps: 5, weather: Weather::Light, name: t.name.clone(), cars: t.cars.iter().map(|c| (c.name.clone(), c.car, c.states.len() as u32)).collect() };
        assert_eq!(info(&b), Ok(want));
        // cut anywhere or padded: refused, never a panic
        for n in 0..b.len() {
            assert_eq!(info(&b[..n]), Err(Bad), "cut at {n}");
        }
        assert_eq!(info(&[&b[..], &[0]].concat()), Err(Bad));
        assert_eq!(info(b"not a tape at all"), Err(Bad));
    }

    #[test]
    fn the_recorder_keeps_from_the_three_one_state_per_gap() {
        let mut rec = TapeRec::new(1, 2, 3, Weather::Dry, "", grid(2), 1 << 20);
        // 30 Hz from the start of the fly-by: before -6000 ms nothing, then every second state (33 ms apart)
        for k in 0..600 {
            let clock = -13_000.0 + f64::from(k) * 33.3;
            rec.push(0, &state(clock, 1));
        }
        rec.push(5, &state(0.0, 1));
        let t = rec.finish();
        let clocks: Vec<f64> = t.cars[0].states.iter().map(|s| StateBody::from_bytes(s).clock_ms).collect();
        assert!(clocks[0] >= FROM_MS && clocks[0] < FROM_MS + 34.0, "{}", clocks[0]);
        assert!(clocks.windows(2).all(|w| w[1] - w[0] >= TAPE_GAP_MS && w[1] - w[0] < 2.0 * TAPE_GAP_MS));
        assert!(t.cars[1].states.is_empty());
    }

    #[test]
    fn the_recorder_stops_at_its_size() {
        let rec = TapeRec::new(1, 2, 3, Weather::Dry, "x", grid(1), 0);
        let max = rec.bytes() + 10 * STATE_BYTES;
        let mut rec = TapeRec { max_bytes: max, ..rec.clone() };
        let filled: Vec<bool> = (0..20).map(|k| rec.push(0, &state(f64::from(k) * 100.0, 0))).collect();
        assert_eq!(filled.iter().filter(|&&f| f).count(), 1);
        assert!(rec.full && rec.bytes() <= max);
        let t = rec.finish();
        assert_eq!(t.cars[0].states.len(), 10);
        assert_eq!(t.encode().len(), max);
    }
}
