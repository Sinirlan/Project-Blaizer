//! The weekly challenge's best-lap ghosts (#578 phase 4, our design; nothing of it is in the original): the server keeps
//! each player's lap of the week as a tape and drives two ghost cars from them in every run, LEADER and MY BEST. No I/O:
//! what changes on disk comes out as `TapeWrite`s, which the server's `daily_writer` thread writes.
//!
//! - **Recording** (`Recorder`, one per run): the states of the run's lap in progress as they come, their clocks made
//!   relative to the lap's start. A lap that ends stays *pending* until the first state at or past its line comes (kept
//!   as its last state, so the ghost crosses the line) or the run ends: the `Lap` message and the states travel on
//!   different channels and either may come first, and the room takes only newer states, so a state of the next lap
//!   means nothing of the old one is still to come. Then it is thinned to one state every `tape::TAPE_GAP_MS` (and its
//!   last): the same tape whichever came first. The out lap and void laps give no tape.
//! - **Keeping** (`Tapes`): per player and week the lap that counts in THIS WEEK (`standings::week`: the best official
//!   lap, else the best unofficial one), in `DailyDir/tapes/YYYY-Www-HASH.MHNT` (`LapTape`, a `tape::Tape` of one car,
//!   so the race archive and the game's Ghost list read it as it is). `DailyTapeMb` caps the folder: past weeks' records
//!   go first (oldest week first, slowest first), then this week's slowest laps; this week's top 3 never [design choice].
//!   A week that is final keeps only its top 3 official laps, as a record.
//! - **Feeding** (`Feed`): a run's ghosts start at the line with each of its timed laps (`Daily` picks them as the lap
//!   starts); the relay sends a tape state when the run's clock reaches the lap's start plus the state's own clock, on
//!   slots `proto::LEADER_SLOT` and `MY_BEST_SLOT`, only to that run's player. After the tape's end nothing more comes:
//!   the game hides the ghost until the next lap (phase 5).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::calendar::Week;
use super::room::shift_clock;
use super::store::{KeyHash, TapeWrite, TAPES_DIR};
use crate::proto::STATE_BYTES;
use crate::tape::{Tape, TapeCar, TAPE_GAP_MS};
use crate::weather::Weather;
use crate::wire::{Bad, Res};

pub type State = [u8; STATE_BYTES];

/// The most states a lap's recording holds as they come: 10 minutes at 60 a second. A longer lap is not taped.
pub const LAP_STATES_MAX: usize = 36_000;
/// `Tape::name` of a lap tape: whether the lap is official.
const OFFICIAL: &str = "official";
const UNOFFICIAL: &str = "unofficial";
const EXT: &str = ".MHNT";

/// The race clock of a state (the f64 at bytes 0..8).
pub fn clock_of(s: &State) -> f64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&s[..8]);
    f64::from_le_bytes(b)
}

/// A player's lap of the week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LapTape {
    pub week: Week,
    pub hash: KeyHash,
    pub ms: u32,
    pub official: bool,
    /// the player's name and colour when it was driven
    pub name: String,
    pub colour: [u8; 3],
    pub track: u8,
    pub car: u8,
    /// #638: the week's, so the lap plays back as it was driven
    pub weather: Weather,
    /// clocks from 0 at the lap's start, in order
    pub states: Arc<[State]>,
}

impl LapTape {
    /// Its file in `DailyDir`: `tapes/2026-W47-HASH.MHNT`.
    pub fn file(week: Week, hash: &KeyHash) -> String {
        format!("{TAPES_DIR}/{week}-{hash}{EXT}")
    }

    /// A file name in `tapes/` as its week and player.
    pub fn parse_file(name: &str) -> Option<(Week, KeyHash)> {
        let (week, hash) = name.strip_suffix(EXT)?.rsplit_once('-')?;
        Some((Week::parse(week)?, KeyHash::parse(hash)?))
    }

    /// As a recording (see `tape`'s notes).
    pub fn tape(&self) -> Tape {
        let car = TapeCar { player: 0, name: self.name.clone(), colour: self.colour, car: self.car, states: self.states.to_vec() };
        Tape { race: self.ms, track: self.track, laps: 1, weather: self.weather, name: if self.official { OFFICIAL } else { UNOFFICIAL }.into(), cars: vec![car] }
    }

    pub fn encode(&self) -> Vec<u8> {
        self.tape().encode()
    }

    pub fn decode(week: Week, hash: KeyHash, b: &[u8]) -> Res<LapTape> {
        let mut t = Tape::decode(b)?;
        let official = match t.name.as_str() {
            OFFICIAL => true,
            UNOFFICIAL => false,
            _ => return Err(Bad),
        };
        if t.laps != 1 || t.cars.len() != 1 {
            return Err(Bad);
        }
        let car = t.cars.remove(0);
        Ok(LapTape { week, hash, ms: t.race, official, name: car.name, colour: car.colour, track: t.track, car: car.car, weather: t.weather, states: car.states.into() })
    }

    /// Whether `Tape::name` (`tape::Info::name`) says official.
    pub fn official_name(name: &str) -> Option<bool> {
        match name {
            OFFICIAL => Some(true),
            UNOFFICIAL => Some(false),
            _ => None,
        }
    }
}

/// A lap the recorder finished: attempt `n`, its time and its states (clocks from 0 at its start).
#[derive(Debug, Clone, PartialEq)]
pub struct Taped {
    pub n: u8,
    pub ms: u32,
    pub states: Vec<State>,
}

/// One lap's states as they come.
#[derive(Debug, Clone)]
struct Lap {
    /// the race clock it started at
    from: f64,
    /// clocks relative to `from`
    states: Vec<State>,
    /// it went over `LAP_STATES_MAX`: no tape
    full: bool,
}

impl Lap {
    fn new(from: f64) -> Lap {
        Lap { from, states: Vec::new(), full: false }
    }

    /// Keep `body` (at race clock `clock`) if it is in the lap.
    fn keep(&mut self, body: &State, clock: f64) {
        if clock < self.from || self.full {
            return;
        }
        if self.states.len() >= LAP_STATES_MAX {
            self.full = true;
            return;
        }
        self.states.push(shift_clock(body, -(self.from as i64)));
    }
}

/// One state every `TAPE_GAP_MS` of `states` (in clock order), and the last.
fn thin(states: Vec<State>) -> Vec<State> {
    let n = states.len();
    let mut last: Option<f64> = None;
    let mut out = Vec::with_capacity(n * 2 / 3 + 1);
    for (i, s) in states.into_iter().enumerate() {
        let c = clock_of(&s);
        if i + 1 == n || last.is_none_or(|l| c >= l + TAPE_GAP_MS) {
            out.push(s);
            last = Some(c);
        }
    }
    out
}

/// A finished lap waiting for its first state at or past the line.
#[derive(Debug, Clone)]
struct Pending {
    n: u8,
    ms: u32,
    /// the race clock of the line
    end: f64,
    lap: Lap,
}

/// A run's lap recording (see the module notes).
#[derive(Debug, Clone)]
pub struct Recorder {
    cur: Lap,
    pending: Option<Pending>,
    done: Vec<Taped>,
}

impl Default for Recorder {
    /// From GO on: the out lap is recorded too (and dropped at its end), so the states of attempt 1 that come before the
    /// out lap's `Lap` message are not lost.
    fn default() -> Recorder {
        Recorder { cur: Lap::new(0.0), pending: None, done: Vec::new() }
    }
}

impl Recorder {
    /// A state the room took (newer than every one before), at race clock `clock`.
    pub fn state(&mut self, body: &State, clock: f64) {
        if let Some(p) = self.pending.as_mut() {
            p.lap.keep(body, clock);
            if clock >= p.end {
                self.finish();
            }
        }
        self.cur.keep(body, clock);
    }

    /// The lap in progress ended at race clock `end_ms`; `attempt` is the attempt it was (its number, its time and whether
    /// it counts), `None` for the out lap. A lap that counts is taped once a state at or past the line is in.
    pub fn lap_end(&mut self, end_ms: u32, attempt: Option<(u8, u32, bool)>) {
        // the lap before never saw a state past its line: done as it is
        self.finish();
        let end = f64::from(end_ms);
        let lap = std::mem::replace(&mut self.cur, Lap::new(end));
        let mut ended = Lap { from: lap.from, states: Vec::new(), full: lap.full };
        let mut past = false;
        for s in &lap.states {
            let clock = lap.from + clock_of(s);
            if clock < end {
                ended.states.push(*s);
            } else {
                // states taken already that lie past the line start the next lap; the first also ends this one
                if !past {
                    ended.states.push(*s);
                    past = true;
                }
                self.cur.keep(&shift_clock(s, lap.from as i64), clock);
            }
        }
        if let Some((n, ms, true)) = attempt.filter(|_| !ended.full) {
            self.pending = Some(Pending { n, ms, end, lap: ended });
            if past {
                self.finish();
            }
        }
    }

    /// The run ended: a lap waiting is taped as it is.
    pub fn flush(&mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        if let Some(p) = self.pending.take().filter(|p| !p.lap.states.is_empty() && !p.lap.full) {
            self.done.push(Taped { n: p.n, ms: p.ms, states: thin(p.lap.states) });
        }
    }

    /// The laps taped since the last call.
    pub fn take(&mut self) -> Vec<Taped> {
        std::mem::take(&mut self.done)
    }
}

/// A ghost of a run's lap in progress.
#[derive(Debug, Clone)]
pub struct Feed {
    pub tape: Arc<LapTape>,
    /// the run's race clock at the lap's start
    from: f64,
    /// the next tape state not yet due
    next: usize,
}

impl Feed {
    /// `tape` from the start of the run's lap at its race time `from_ms`.
    pub fn new(tape: Arc<LapTape>, from_ms: u32) -> Feed {
        Feed { tape, from: f64::from(from_ms), next: 0 }
    }

    /// The newest tape state due at the run's race clock `clock` and newer than `last` (the clock of the last state of
    /// this ghost the run was sent, which moves on), on the run's clock. A ghost that starts again at a new lap goes on
    /// from where the old one was, so the clocks only grow.
    pub fn due(&mut self, clock: f64, last: &mut f64) -> Option<State> {
        let mut pick = None;
        while let Some(s) = self.tape.states.get(self.next) {
            let at = self.from + clock_of(s);
            if at > clock {
                break;
            }
            self.next += 1;
            if at > *last {
                pick = Some(*s);
            }
        }
        let out = shift_clock(&pick?, self.from as i64);
        *last = clock_of(&out);
        Some(out)
    }

    /// Every state of the tape was due.
    pub fn ended(&self) -> bool {
        self.next >= self.tape.states.len()
    }
}

/// A lap the server keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub ms: u32,
    pub official: bool,
    /// the file's size
    pub bytes: usize,
    /// the lap itself for the weeks the server keeps in memory (`store::WEEKS_KEPT`); `None` for an older week's record,
    /// which is only on disk
    pub tape: Option<Arc<LapTape>>,
}

impl Kept {
    /// Whether a lap of `ms` beats this one as the player's lap of the week (the THIS WEEK row): an official lap before
    /// an unofficial one, then the faster.
    pub fn beaten_by(&self, ms: u32, official: bool) -> bool {
        match (official, self.official) {
            (true, false) => true,
            (false, true) => false,
            _ => ms < self.ms,
        }
    }
}

/// The laps the server keeps, by week and player (see the module notes).
#[derive(Debug, Clone, Default)]
pub struct Tapes {
    kept: BTreeMap<(Week, KeyHash), Kept>,
    bytes: usize,
    /// `DailyTapeMb`, in bytes
    cap: usize,
    writes: Vec<TapeWrite>,
    /// lines for the server's log
    pub log: Vec<String>,
}

impl Tapes {
    pub fn new(cap: usize, loaded: impl IntoIterator<Item = (Week, KeyHash, Kept)>) -> Tapes {
        let kept: BTreeMap<(Week, KeyHash), Kept> = loaded.into_iter().map(|(w, h, k)| ((w, h), k)).collect();
        let bytes = kept.values().map(|k| k.bytes).sum();
        Tapes { kept, bytes, cap, writes: Vec::new(), log: Vec::new() }
    }

    pub fn get(&self, week: Week, hash: &KeyHash) -> Option<&Kept> {
        self.kept.get(&(week, *hash))
    }

    /// The lap itself, when it is in memory.
    pub fn tape(&self, week: Week, hash: &KeyHash) -> Option<&Arc<LapTape>> {
        self.get(week, hash)?.tape.as_ref()
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The laps' files together, bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Every lap kept, by week and player.
    pub fn iter(&self) -> impl Iterator<Item = (Week, &KeyHash, &Kept)> {
        self.kept.iter().map(|((w, h), k)| (*w, h, k))
    }

    /// Keep `lap` as its player's lap of its week if it beats the one kept (`Kept::beaten_by`) and fits under the cap,
    /// making room as the module notes say; `protect` (this week's top 3) is never removed for it. Whether it is kept.
    pub fn offer(&mut self, lap: LapTape, protect: &[KeyHash]) -> bool {
        let key = (lap.week, lap.hash);
        if self.kept.get(&key).is_some_and(|k| !k.beaten_by(lap.ms, lap.official)) {
            return false;
        }
        let data: Arc<[u8]> = lap.encode().into();
        let old = self.kept.get(&key).map_or(0, |k| k.bytes);
        let over = (self.bytes - old + data.len()).saturating_sub(self.cap);
        let mut gone = Vec::new();
        if over > 0 {
            // past weeks first (oldest first), then the lap's own week; slowest first; never a later week's
            let mut victims: Vec<(Week, KeyHash, bool, u32, usize)> = self
                .kept
                .iter()
                .filter(|((w, h), _)| (*w, *h) != key && (*w < lap.week || (*w == lap.week && !protect.contains(h))))
                .map(|((w, h), k)| (*w, *h, k.official, k.ms, k.bytes))
                .collect();
            victims.sort_by_key(|&(w, _, official, ms, _)| (w, official, std::cmp::Reverse(ms)));
            let mut freed = 0;
            for (w, h, _, _, bytes) in victims {
                if freed >= over {
                    break;
                }
                freed += bytes;
                gone.push((w, h));
            }
            if freed < over {
                self.log.push(format!("weekly: {}'s lap of {} ({} ms) is not kept as a ghost: the best-lap tapes are at DailyTapeMb ({} MB)", lap.name, lap.week, lap.ms, self.cap >> 20));
                return false;
            }
            self.log.push(format!("weekly: {} best-lap tapes removed to stay under DailyTapeMb ({} MB)", gone.len(), self.cap >> 20));
        }
        for (w, h) in gone {
            self.remove(w, &h);
        }
        let (week, hash, ms, official) = (lap.week, lap.hash, lap.ms, lap.official);
        let old = self.kept.get(&key).map_or(0, |k| k.bytes);
        self.bytes = self.bytes - old + data.len();
        self.kept.insert(key, Kept { ms, official, bytes: data.len(), tape: Some(Arc::new(lap)) });
        self.queue(TapeWrite { file: LapTape::file(week, &hash), bytes: Some(data) });
        true
    }

    /// The player's lap of `week` is gone (a strike, the cap, a final week). Whether there was one.
    pub fn remove(&mut self, week: Week, hash: &KeyHash) -> bool {
        let Some(k) = self.kept.remove(&(week, *hash)) else { return false };
        self.bytes -= k.bytes;
        self.queue(TapeWrite { file: LapTape::file(week, hash), bytes: None });
        true
    }

    /// `week` is final: only the laps of `keep` (its top 3) stay, as a record. How many went.
    pub fn finalise(&mut self, week: Week, keep: &[KeyHash]) -> usize {
        let gone: Vec<KeyHash> = self.kept.keys().filter(|(w, h)| *w == week && !keep.contains(h)).map(|(_, h)| *h).collect();
        for h in &gone {
            self.remove(week, h);
        }
        gone.len()
    }

    /// The laps of the weeks before `first` stay on disk only.
    pub fn unload_before(&mut self, first: Week) {
        for (_, k) in self.kept.iter_mut().filter(|((w, _), _)| *w < first) {
            k.tape = None;
        }
    }

    fn queue(&mut self, w: TapeWrite) {
        self.writes.retain(|q| q.file != w.file);
        self.writes.push(w);
    }

    /// The files to write or remove since the last call (at most one per file, the newest).
    pub fn drain_writes(&mut self) -> Vec<TapeWrite> {
        std::mem::take(&mut self.writes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{StateBody, MDE_BYTES};

    fn state(clock_ms: f64, seed: u8) -> State {
        StateBody { clock_ms, block: [seed; MDE_BYTES], vel: [1.0, 2.0, 3.0], ang: [0.0; 3], respawns: 0, lap: 2, keys: 0, finished_ms: None }.to_bytes()
    }

    fn clocks(states: &[State]) -> Vec<f64> {
        states.iter().map(clock_of).collect()
    }

    fn week(n: u32) -> Week {
        Week::parse(&format!("2026-W{n:02}")).unwrap()
    }

    fn h(n: u8) -> KeyHash {
        KeyHash([n; 16])
    }

    fn lap(w: u32, player: u8, ms: u32, official: bool, n: usize) -> LapTape {
        let states: Vec<State> = (0..n).map(|k| state(k as f64 * 50.0, player)).collect();
        LapTape { week: week(w), hash: h(player), ms, official, name: format!("P{player}"), colour: [player, 2, 3], track: 4, car: 7, weather: Weather::Light, states: states.into() }
    }

    /// States every 33 ms from `from` to before `to` (race clock), into `rec`.
    fn drive(rec: &mut Recorder, from: f64, to: f64) {
        let mut c = from;
        while c < to {
            rec.state(&state(c, 0), c);
            c += 33.0;
        }
    }

    #[test]
    fn a_lap_tape_round_trips_as_a_recording() {
        let l = lap(47, 9, 83_456, false, 40);
        let b = l.encode();
        assert_eq!(LapTape::decode(l.week, l.hash, &b), Ok(l.clone()));
        let t = Tape::decode(&b).unwrap();
        assert_eq!((t.race, t.laps, t.track, t.name.as_str(), t.cars.len(), t.cars[0].car), (83_456, 1, 4, "unofficial", 1, 7));
        assert_eq!(t.weather, Weather::Light, "a recording of a wet week is wet (#638)");
        // a race's recording is not a lap tape
        let mut race = t.clone();
        race.laps = 3;
        assert_eq!(LapTape::decode(l.week, l.hash, &race.encode()), Err(Bad));
        race = Tape { name: "Gold".into(), ..t };
        assert_eq!(LapTape::decode(l.week, l.hash, &race.encode()), Err(Bad));
        let file = LapTape::file(l.week, &l.hash);
        assert_eq!(file, format!("tapes/2026-W47-{}.MHNT", "09".repeat(16)));
        assert_eq!(LapTape::parse_file(file.trim_start_matches("tapes/")), Some((l.week, l.hash)));
        for bad in ["2026-W47.MHNT", "2026-W47-xyz.MHNT", "2026-W47-0909.MHNT", "notes.txt"] {
            assert_eq!(LapTape::parse_file(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_recorder_thins_and_tapes_only_attempts_that_count() {
        let mut rec = Recorder::default();
        // the out lap to 60 s (not taped), attempt 1 to 140 s, attempt 2 void to 220 s, attempt 3 to 300 s
        drive(&mut rec, -5000.0, 60_000.0);
        rec.lap_end(60_000, None);
        drive(&mut rec, 60_000.0, 140_000.0);
        rec.lap_end(140_000, Some((1, 80_000, true)));
        assert!(rec.take().is_empty(), "pending until a state past the line");
        drive(&mut rec, 140_000.0, 220_000.0);
        let t = rec.take();
        assert_eq!((t.len(), t[0].n, t[0].ms), (1, 1, 80_000));
        let c = clocks(&t[0].states);
        assert!(c[0] >= 0.0 && c[0] < 33.0, "{}", c[0]);
        assert!(c.windows(2).all(|w| w[1] > w[0]));
        assert!(c[..c.len() - 1].windows(2).all(|w| w[1] - w[0] >= TAPE_GAP_MS && w[1] - w[0] < TAPE_GAP_MS + 33.0));
        // the last state is the first one past the line
        assert!(c[c.len() - 2] < 80_000.0 && c[c.len() - 1] >= 80_000.0 && c[c.len() - 1] < 80_033.0, "{:?}", &c[c.len() - 2..]);
        rec.lap_end(220_000, Some((2, 80_000, false)));
        drive(&mut rec, 220_000.0, 300_000.0);
        assert!(rec.take().is_empty(), "a void lap is not taped");
        // the run ends with the last lap's message: what came is taped
        rec.lap_end(300_000, Some((3, 80_000, true)));
        rec.flush();
        let t = rec.take();
        assert_eq!((t.len(), t[0].n), (1, 3));
        assert!(*clocks(&t[0].states).last().unwrap() < 80_000.0);
    }

    #[test]
    fn the_lap_message_and_the_states_may_come_in_either_order() {
        // the same states every 33 ms; each lap's message comes `late` states after its line
        let all: Vec<f64> = (0..).map(|k| f64::from(k) * 33.0).take_while(|c| *c < 135_000.0).collect();
        let run = |late: usize| {
            let past = |end: f64| all.iter().position(|c| *c >= end).unwrap() + late;
            let (out, first) = (past(50_000.0), past(130_000.0));
            let mut rec = Recorder::default();
            for (i, c) in all.iter().enumerate() {
                if i == out {
                    rec.lap_end(50_000, None);
                }
                if i == first {
                    rec.lap_end(130_000, Some((1, 80_000, true)));
                }
                rec.state(&state(*c, 0), *c);
            }
            rec.lap_end(135_000, Some((2, 5_000, true)));
            rec.flush();
            rec.take()
        };
        let (a, b) = (run(0), run(4));
        assert_eq!(a.len(), 2);
        assert_eq!(a, b);
        let c = clocks(&a[0].states);
        assert!(c[0] >= 0.0 && c[0] < 33.0 && *c.last().unwrap() >= 80_000.0, "{:?} .. {:?}", &c[..2], &c[c.len() - 2..]);
        // the next lap starts at its line
        assert!(clocks(&a[1].states)[0] < 33.0);
    }

    #[test]
    fn a_lap_too_long_is_not_taped() {
        let mut rec = Recorder::default();
        rec.lap_end(0, None);
        for k in 0..=LAP_STATES_MAX {
            let c = k as f64 * TAPE_GAP_MS;
            rec.state(&state(c, 0), c);
        }
        let end = (LAP_STATES_MAX as u32 + 2) * TAPE_GAP_MS as u32;
        rec.lap_end(end, Some((1, end, true)));
        rec.flush();
        assert!(rec.take().is_empty());
    }

    #[test]
    fn a_ghost_comes_on_the_runs_clock_and_starts_again_at_each_lap() {
        let tape = Arc::new(lap(47, 1, 1000, true, 20));
        // the run's lap started at 60 s of its clock
        let mut f = Feed::new(tape.clone(), 60_000);
        let mut last = f64::NEG_INFINITY;
        assert_eq!(f.due(59_999.0, &mut last), None);
        let s = f.due(60_000.0, &mut last).unwrap();
        assert_eq!((clock_of(&s), &s[8..]), (60_000.0, &tape.states[0][8..]));
        // a late beat sends only the newest due
        let s = f.due(60_120.0, &mut last).unwrap();
        assert_eq!(clock_of(&s), 60_100.0);
        assert_eq!(f.due(60_120.0, &mut last), None);
        while f.due(70_000.0, &mut last).is_some() {}
        assert!(f.ended());
        assert_eq!(last, 60_950.0);
        // the next lap: from its line, never older than what was sent
        let mut f = Feed::new(tape, 60_930);
        assert_eq!(f.due(60_940.0, &mut last), None, "60 930 is older than 60 950");
        assert_eq!(f.due(60_980.0, &mut last).map(|s| clock_of(&s)), Some(60_980.0));
    }

    #[test]
    fn the_lap_kept_is_the_week_rows() {
        let mut t = Tapes::new(1 << 30, []);
        assert!(t.offer(lap(47, 1, 80_000, false, 10), &[]));
        assert!(!t.offer(lap(47, 1, 80_000, false, 10), &[]), "an equal lap");
        assert!(!t.offer(lap(47, 1, 81_000, false, 10), &[]), "a slower one");
        assert!(t.offer(lap(47, 1, 85_000, true, 10), &[]), "an official one beats an unofficial one");
        assert!(!t.offer(lap(47, 1, 70_000, false, 10), &[]), "and an unofficial one never beats it");
        assert!(t.offer(lap(47, 1, 84_000, true, 10), &[]));
        assert!(t.offer(lap(48, 1, 90_000, true, 10), &[]), "another week is another lap");
        assert_eq!((t.len(), t.get(week(47), &h(1)).map(|k| (k.ms, k.official))), (2, Some((84_000, true))));
        let w = t.drain_writes();
        assert_eq!(w.len(), 2, "one per file, the newest");
        assert_eq!(LapTape::decode(week(47), h(1), w[0].bytes.as_ref().unwrap()).unwrap().ms, 84_000);
        assert_eq!(t.bytes(), w.iter().map(|x| x.bytes.as_ref().unwrap().len()).sum::<usize>());
        assert!(t.remove(week(48), &h(1)) && !t.remove(week(48), &h(1)));
        assert_eq!(t.drain_writes(), vec![TapeWrite { file: LapTape::file(week(48), &h(1)), bytes: None }]);
    }

    #[test]
    fn the_cap_drops_old_records_then_this_weeks_slowest() {
        // an unofficial lap's tape is 2 bytes longer (its name)
        let size = lap(47, 1, 1, true, 10).encode().len();
        assert_eq!(lap(47, 1, 1, false, 10).encode().len(), size + 2);
        let mut t = Tapes::new(5 * size + 2, []);
        // a record of W45 and W46, and this week's 3 (2 protected), then a 6th
        for (w, p, ms) in [(45, 1, 70_000), (46, 2, 70_000), (47, 3, 80_000), (47, 4, 81_000), (47, 5, 99_000)] {
            assert!(t.offer(lap(w, p, ms, true, 10), &[]));
        }
        t.drain_writes();
        let top = [h(3), h(4)];
        assert!(t.offer(lap(47, 6, 82_000, true, 10), &top));
        assert!(t.get(week(45), &h(1)).is_none() && t.get(week(46), &h(2)).is_some(), "the oldest record went");
        assert!(t.offer(lap(47, 7, 83_000, true, 10), &top));
        assert!(t.offer(lap(47, 8, 84_000, false, 10), &top));
        // W46 went, then the slowest of this week (99 s); the unofficial one goes before an official one
        assert_eq!(t.iter().map(|(w, h, _)| (w, h.0[0])).collect::<Vec<_>>(), [(week(47), 3), (week(47), 4), (week(47), 6), (week(47), 7), (week(47), 8)]);
        assert!(t.offer(lap(47, 9, 83_500, true, 10), &top));
        assert!(t.get(week(47), &h(8)).is_none());
        assert!(t.bytes() <= t.cap());
        // nothing can go: the new lap is not kept, nothing is removed
        let mut t = Tapes::new(size, []);
        assert!(t.offer(lap(47, 1, 80_000, true, 10), &[]));
        assert!(!t.offer(lap(47, 2, 70_000, true, 10), &[h(1)]));
        assert_eq!(t.len(), 1);
        assert!(t.log.iter().any(|l| l.contains("P2's lap of 2026-W47 (70000 ms) is not kept")), "{:?}", t.log);
        // a lap bigger than the one it replaces may still fit by itself
        assert!(t.offer(lap(47, 1, 79_000, true, 10), &[]));
    }

    #[test]
    fn a_final_week_keeps_its_top_three() {
        let mut t = Tapes::new(1 << 30, []);
        for p in 1..=5 {
            t.offer(lap(47, p, 80_000 + u32::from(p), true, 3), &[]);
        }
        t.offer(lap(48, 1, 1, true, 3), &[]);
        assert_eq!(t.finalise(week(47), &[h(1), h(2), h(4)]), 2);
        assert_eq!(t.iter().map(|(w, h, _)| (w, h.0[0])).collect::<Vec<_>>(), [(week(47), 1), (week(47), 2), (week(47), 4), (week(48), 1)]);
        t.unload_before(week(48));
        assert!(t.tape(week(47), &h(1)).is_none() && t.get(week(47), &h(1)).is_some() && t.tape(week(48), &h(1)).is_some());
    }
}
