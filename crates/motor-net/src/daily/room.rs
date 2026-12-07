//! The weekly challenge's room (#578 phase 2a, our design; the original's DirectPlay had no such mode): a state machine
//! without I/O like `session.rs`. The server feeds it the members' messages and the time; what it wants sent comes back
//! in `Out`, and what changes a player's attempts or results comes back as `Event`s for `Daily`, which keeps the books.
//!
//! - **Members** (up to `DailyMax`, each key once) chat and start **runs**. A run takes one of 8 **seats** (the grid
//!   slots of the game); further players wait in a **queue**, first come first served. `Daily` plans each run when its
//!   seat comes up (`Plan`: the week, the day it counts for, the attempts it has).
//! - **A run** is a private race on the normal path: `StartLoading` to its player alone (8 copies of the week's car;
//!   `player` 0 = an empty seat), `Loaded` -> `StartAt` -> driving. It has `1 + attempts` laps: lap 1 is the out lap
//!   from the standing start; each later lap is one attempt, used as soon as it starts (`Event::AttemptStarted`), so
//!   leaving mid-lap still costs it.
//! - **A lap's time** is the game's own (`Lap{k, ms}` at its race time `ms`), checked like `Session::finished` against
//!   the run's clock: a time outside `[clock - late_ms, clock + FINISH_SLACK_MS]` is moved into it and the lap (and the
//!   next one, which starts there) is void; a lap under `min_lap_ms` is void; a lap in which the car respawned is void
//!   (the `respawns` byte of its states changed). A void lap uses its attempt and the run goes on.
//! - **The relay** passes states between the runs of the same week (same track and car; design choice, the ticket said
//!   "same day"), with the race clock moved to the receiver's: runs start at different times, and the game places a
//!   remote car by its sender's clock against its own (`NetCar`), so the server adds `go_s - go_r` to the clock.
//! - **A run ends** when its last lap is done, its player quits (`EndRun`) or leaves, its game does not load in time
//!   (nothing used), no lap comes for `race_timeout_ms`, or `Daily` ends it at a new week. The other runs get `Out`.
//! - **Ghosts** (phase 4, `ghost`): each run records its laps (`Event::LapTaped` for one that counts), and `Daily` gives
//!   it a LEADER and a MY BEST ghost at the start of each timed lap (`set_ghost`), which the relay sends to that run's
//!   player alone on slots 8 and 9.

use std::collections::VecDeque;
use std::sync::Arc;

use super::calendar::{Day, Week};
use super::ghost::{Feed, LapTape, Recorder, Taped};
use super::store::KeyHash;
use crate::proto::*;
use crate::session::{Out, Timing, FINISH_SLACK_MS};
use crate::telemetry::{Book, CarWatch, Sample};
use crate::weather::Weather;
use crate::wire::clean;

/// The run's ends, its attempts and why one does not count are the protocol's (`RunOver`).
pub use crate::proto::{Attempt, RunEnd, Void};

/// Cars on the track at once: the game's grid slots.
pub const SEATS: usize = MAX_PLAYERS;
/// A run has at most this many attempts (its laps are one more, at most `LAPS_MAX`).
pub const MAX_RUN_ATTEMPTS: u32 = LAPS_MAX as u32 - 1;

/// Where a member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Idle,
    Queued,
    /// in a run, in this seat
    Seat(u8),
}

/// A player in the weekly room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: PlayerId,
    /// who the player is (`Daily::hash_key`)
    pub hash: KeyHash,
    pub name: String,
    pub colour: [u8; 3],
    /// what the game says it races with: its tuning decides whether a time is official
    pub fp: Fingerprint,
    pub horn: String,
    pub spot: Spot,
    /// #835: what the game says of its player for the race report (`ClientMsg::Profile`); none from a bot
    pub profile: Option<Profile>,
}

impl Member {
    pub fn new(id: PlayerId, hash: KeyHash, name: &str, colour: [u8; 3], fp: Fingerprint) -> Member {
        Member { id, hash, name: clean(name, NAME_CHARS), colour, fp, horn: String::new(), spot: Spot::Idle, profile: None }
    }

    pub fn with_horn(mut self, horn: &str) -> Member {
        self.horn = horn.to_owned();
        self
    }

    pub fn with_profile(mut self, profile: Option<Profile>) -> Member {
        self.profile = profile;
        self
    }
}

/// What a run is for, as `Daily` decides when its seat comes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// the week the run's laps count for, and its track, car and weather (#638)
    pub week: Week,
    pub track: u8,
    pub car: u8,
    pub weather: Weather,
    /// the day the laps count for (`Daily` moves it on when the run outlasts its day's grace)
    pub day: Day,
    /// the week's new attempts a day (the bank's refill while the run spends)
    pub per_day: u32,
    /// attempts the player has: at least 1
    pub attempts: u32,
    /// the game races with the default tuning (`Daily::official`)
    pub official: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunPhase {
    /// the game loads the track, since this server time
    Loading { since: u64 },
    /// GO is at `Run::go_ms`
    Countdown,
    Driving,
}

/// What a run came to (phase 3 sends it as `RunOver`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub why: RunEnd,
    pub week: Week,
    /// the run's laps (1 + its attempts) and how many were driven
    pub laps: u8,
    pub laps_done: u8,
    /// the attempts that ended, in order
    pub attempts: Vec<Attempt>,
}

/// A run in a seat.
#[derive(Debug, Clone)]
pub struct Run {
    pub player: PlayerId,
    pub hash: KeyHash,
    pub name: String,
    pub plan: Plan,
    /// 1 + attempts
    pub laps: u8,
    pub phase: RunPhase,
    /// server time of the run's GO (from the countdown on)
    pub go_ms: u64,
    pub laps_done: u8,
    /// the race time the last lap ended at, and whether it was moved (`Void::Clock`)
    last_lap_ms: u32,
    last_moved: bool,
    /// server time of GO or of the last lap: the lap timeout counts from here
    last_lap_at: u64,
    state: Option<[u8; STATE_BYTES]>,
    clock_ms: f64,
    /// the room's counter for its newest state
    seq: u32,
    /// which state of each other seat this run was last sent
    sent: [u32; SEATS],
    /// the respawn counter and lap of the newest state
    respawns: Option<(u8, u8)>,
    /// laps (bit = lap number) in which the car respawned
    void: u128,
    pub attempts: Vec<Attempt>,
    /// the laps as they are driven (phase 4)
    recorder: Recorder,
    /// the LEADER and MY BEST ghosts of the lap in progress (`GhostKind` order), what the player was told of them, and
    /// the clock of the last state of each the player was sent
    ghosts: [Option<Feed>; GHOSTS],
    ghost_rows: [Option<GhostRow>; GHOSTS],
    ghost_sent: [f64; GHOSTS],
    /// the car's own telemetry checks (#715; no pair checks: the weekly room's cars never touch)
    watch: Option<(CarWatch, Book)>,
    /// #788: the game said it builds its shaders while loading (`Compiling`): the server lets it be silent up to the load
    /// timeout
    pub compiling: bool,
}

impl Run {
    /// GO is set: states flow.
    pub fn started(&self) -> bool {
        !matches!(self.phase, RunPhase::Loading { .. })
    }

    fn void_laps(&mut self, a: u8, b: u8) {
        for lap in a.min(b)..=a.max(b).min(127) {
            self.void |= 1 << lap;
        }
    }

    /// The race time the lap in progress started at.
    pub fn lap_start_ms(&self) -> u32 {
        self.last_lap_ms
    }

    /// The ghosts the player was told of (`DailyGhosts`).
    pub fn ghost_rows(&self) -> Vec<GhostRow> {
        self.ghost_rows.iter().flatten().cloned().collect()
    }

    /// The ghost of `kind` now, if any.
    pub fn ghost(&self, kind: GhostKind) -> Option<&Arc<LapTape>> {
        self.ghosts[kind as usize].as_ref().map(|f| &f.tape)
    }

    fn lap_tape(&self, t: Taped, colour: [u8; 3]) -> LapTape {
        LapTape { week: self.plan.week, hash: self.hash, ms: t.ms, official: self.plan.official, name: self.name.clone(), colour, track: self.plan.track, car: self.plan.car, weather: self.plan.weather, states: t.states.into() }
    }
}

/// What `Daily` keeps track of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// an attempt started: one of the player's attempts is used, on the run's day
    AttemptStarted { hash: KeyHash, week: Week, day: Day, per_day: u32 },
    /// an attempt ended
    LapTimed { player: PlayerId, hash: KeyHash, week: Week, day: Day, attempt: Attempt, official: bool },
    /// attempt `n`, a lap that counts, was recorded whole (soon after its `LapTimed`, maybe after the next lap's: see
    /// `ghost`)
    LapTaped { player: PlayerId, n: u8, lap: LapTape },
    RunOver { player: PlayerId, hash: KeyHash, report: RunReport },
}

/// What changed for the members since `Daily::take_changes` (phase 3 tells them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    /// who is in the room or queued
    pub roster: bool,
    /// who is on the track
    pub seats: bool,
    /// a lap time or an attempt
    pub results: bool,
}

pub struct Room {
    timing: Timing,
    /// members at most (`DailyMax`)
    max: usize,
    /// in the order they came
    members: Vec<Member>,
    seats: [Option<Run>; SEATS],
    queue: VecDeque<PlayerId>,
    /// numbers the states taken, across runs: a new run in a seat never repeats an old number
    next_seq: u32,
    events: Vec<Event>,
    pub changes: Changes,
    /// lines for the server's log
    pub log: Vec<String>,
    /// runs are watched for suspicious car states (#715, `Telemetry`); a run takes it at its start
    pub telemetry: bool,
}

/// `1:23.456`.
pub(super) fn clock_text(ms: u32) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// `body` with its race clock (the f64 at bytes 0..8) moved by `by_ms`; the rest as it was.
pub fn shift_clock(body: &[u8; STATE_BYTES], by_ms: i64) -> [u8; STATE_BYTES] {
    let mut b = *body;
    let mut clock = [0u8; 8];
    clock.copy_from_slice(&b[..8]);
    let moved = f64::from_le_bytes(clock) + by_ms as f64;
    b[..8].copy_from_slice(&moved.to_le_bytes());
    b
}

impl Room {
    pub fn new(timing: Timing, max: usize) -> Room {
        Room { timing, max, members: Vec::new(), seats: Default::default(), queue: VecDeque::new(), next_seq: 1, events: Vec::new(), changes: Changes::default(), log: Vec::new(), telemetry: true }
    }

    pub fn members(&self) -> &[Member] {
        &self.members
    }

    pub fn member(&self, id: PlayerId) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    fn member_mut(&mut self, id: PlayerId) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.id == id)
    }

    /// #835: member `id`'s game told its profile anew (`ClientMsg::Profile`).
    pub fn set_profile(&mut self, id: PlayerId, profile: Profile) {
        if let Some(m) = self.member_mut(id) {
            m.profile = Some(profile);
        }
    }

    /// #788: `player`'s run is loading and its game said it builds its shaders: the load timeout, as
    /// `Session::compile_wait_ms`.
    pub fn compile_wait_ms(&self, player: PlayerId) -> Option<u64> {
        let waits = self.runs().any(|(_, r)| r.player == player && r.compiling && matches!(r.phase, RunPhase::Loading { .. }));
        waits.then_some(self.timing.load_timeout_ms)
    }

    /// The run in `seat`.
    pub fn seat(&self, seat: usize) -> Option<&Run> {
        self.seats.get(seat).and_then(Option::as_ref)
    }

    /// The runs, by seat.
    pub fn runs(&self) -> impl Iterator<Item = (usize, &Run)> {
        self.seats.iter().enumerate().filter_map(|(i, r)| r.as_ref().map(|r| (i, r)))
    }

    /// Who waits for a seat, first first.
    pub fn queue(&self) -> &VecDeque<PlayerId> {
        &self.queue
    }

    pub fn free_seat(&self) -> Option<usize> {
        self.seats.iter().position(Option::is_none)
    }

    /// What `Daily` has to keep track of since the last call.
    pub fn drain_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Why `m` cannot come in: the room is full, or the player is in it already (one run per key, so nobody spends
    /// the bank twice).
    pub fn refuses(&self, m: &Member) -> Option<Reason> {
        if self.members.iter().any(|o| o.hash == m.hash || o.id == m.id) {
            Some(Reason::NotNow)
        } else if self.members.len() >= self.max {
            Some(Reason::SessionFull)
        } else {
            None
        }
    }

    pub fn join(&mut self, m: Member) -> Result<(), Reason> {
        if let Some(why) = self.refuses(&m) {
            return Err(why);
        }
        self.members.push(Member { spot: Spot::Idle, ..m });
        self.changes.roster = true;
        Ok(())
    }

    /// The member is gone: its run ends (the attempt it was on stays used), its place in the queue too.
    pub fn leave(&mut self, player: PlayerId, out: &mut Out) {
        self.stop(player, RunEnd::Left, out);
        self.members.retain(|m| m.id != player);
        self.changes.roster = true;
    }

    /// An idle member waits for a seat (`Daily` checked the attempts).
    pub fn enqueue(&mut self, player: PlayerId) -> Result<(), Reason> {
        match self.member_mut(player) {
            Some(m) if m.spot == Spot::Idle => m.spot = Spot::Queued,
            _ => return Err(Reason::NotNow),
        }
        self.queue.push_back(player);
        self.changes.roster = true;
        Ok(())
    }

    /// The member's run ends, or its wait for one (`EndRun`).
    pub fn end_run(&mut self, player: PlayerId, out: &mut Out) {
        self.stop(player, RunEnd::Quit, out);
    }

    fn stop(&mut self, player: PlayerId, why: RunEnd, out: &mut Out) {
        match self.member(player).map(|m| m.spot) {
            Some(Spot::Seat(s)) => self.end(usize::from(s), why, out),
            Some(Spot::Queued) => self.unqueue(player),
            _ => {}
        }
    }

    /// The member waits no more.
    pub fn unqueue(&mut self, player: PlayerId) {
        self.queue.retain(|&p| p != player);
        if let Some(m) = self.member_mut(player).filter(|m| m.spot == Spot::Queued) {
            m.spot = Spot::Idle;
        }
        self.changes.roster = true;
    }

    /// The first in the queue gets a free seat and a run of `plan`: its game loads the week's track. False when there
    /// is no seat or nobody waiting.
    pub fn begin(&mut self, plan: Plan, now: u64, out: &mut Out) -> bool {
        let (Some(seat), Some(&player)) = (self.free_seat(), self.queue.front()) else { return false };
        self.queue.pop_front();
        let Some(m) = self.member_mut(player) else { return false };
        m.spot = Spot::Seat(seat as u8);
        let (hash, name) = (m.hash, m.name.clone());
        let laps = 1 + plan.attempts.clamp(1, MAX_RUN_ATTEMPTS) as u8;
        // the other runs of the week are on the grid already; an empty seat (or another week's run) is player 0
        let grid = (0..SEATS)
            .map(|i| {
                let driver = if i == seat { player } else { self.seats[i].as_ref().filter(|r| r.plan.week == plan.week).map_or(0, |r| r.player) };
                GridSlot { player: driver, car: plan.car }
            })
            .collect();
        out.push((player, ServerMsg::StartLoading { track: plan.track, laps, weather: plan.weather, grid }));
        self.log.push(format!("weekly: {name} starts a run in seat {seat}: {} attempts{}", laps - 1, if plan.official { "" } else { ", unofficial" }));
        let watch = self.telemetry.then(|| (CarWatch::new(&name), Book::default()));
        self.seats[seat] = Some(Run {
            player,
            hash,
            name,
            plan,
            laps,
            phase: RunPhase::Loading { since: now },
            go_ms: 0,
            laps_done: 0,
            last_lap_ms: 0,
            last_moved: false,
            last_lap_at: now,
            state: None,
            clock_ms: 0.0,
            seq: 0,
            sent: [0; SEATS],
            respawns: None,
            void: 0,
            attempts: Vec::new(),
            recorder: Recorder::default(),
            ghosts: Default::default(),
            ghost_rows: Default::default(),
            ghost_sent: [f64::NEG_INFINITY; GHOSTS],
            watch,
            compiling: false,
        });
        (self.changes.seats, self.changes.roster) = (true, true);
        true
    }

    /// Ghost `kind` of the run in `seat` from the start of its lap in progress: `pick`'s lap and the row its player is
    /// told, or none. Whether the rows the player was told changed (`Run::ghost_rows`).
    pub fn set_ghost(&mut self, seat: usize, kind: GhostKind, pick: Option<(Arc<LapTape>, GhostRow)>) -> bool {
        let Some(r) = self.seats.get_mut(seat).and_then(Option::as_mut) else { return false };
        let k = kind as usize;
        let (feed, row) = pick.map(|(tape, row)| (Feed::new(tape, r.last_lap_ms), row)).unzip();
        r.ghosts[k] = feed;
        let changed = r.ghost_rows[k] != row;
        r.ghost_rows[k] = row;
        changed
    }

    /// The laps the run in `seat` taped since the last call, as events.
    fn taped(&mut self, seat: usize) {
        let Some(r) = self.seats[seat].as_mut() else { return };
        let colour = self.members.iter().find(|m| m.id == r.player).map_or([0; 3], |m| m.colour);
        for t in r.recorder.take() {
            self.events.push(Event::LapTaped { player: r.player, n: t.n, lap: r.lap_tape(t, colour) });
        }
    }

    /// The run in `seat` counts for `day` from now on (`Daily`: its old day's grace is over, the week is the same).
    pub fn redate(&mut self, seat: usize, day: Day) {
        if let Some(r) = self.seats.get_mut(seat).and_then(Option::as_mut) {
            r.plan.day = day;
        }
    }

    /// The run in `seat` ends.
    pub fn end(&mut self, seat: usize, why: RunEnd, out: &mut Out) {
        // a lap still waiting for a state past its line is taped as it is
        if let Some(r) = self.seats.get_mut(seat).and_then(Option::as_mut) {
            r.recorder.flush();
        }
        self.taped(seat);
        let Some(run) = self.seats.get_mut(seat).and_then(Option::take) else { return };
        if let Some(m) = self.member_mut(run.player) {
            m.spot = Spot::Idle;
        }
        // the car is gone from the others' tracks
        for o in self.seats.iter().flatten().filter(|o| o.plan.week == run.plan.week) {
            out.push((o.player, ServerMsg::Out { slot: seat as u8 }));
        }
        let best = run.attempts.iter().filter(|a| a.void.is_none()).map(|a| a.ms).min();
        self.log.push(format!("weekly: {}'s run ends ({why:?}): {} of {} attempts, best {}", run.name, run.attempts.len(), run.laps - 1, best.map_or_else(|| "none".into(), clock_text)));
        if let Some((w, book)) = &run.watch {
            self.log.push(format!("weekly: {}'s run telemetry: {}", run.name, w.summary(book)));
        }
        let report = RunReport { why, week: run.plan.week, laps: run.laps, laps_done: run.laps_done, attempts: run.attempts };
        self.events.push(Event::RunOver { player: run.player, hash: run.hash, report });
        (self.changes.seats, self.changes.roster) = (true, true);
    }

    /// A message of member `from` (`StartRun`, `EndRun` and leaving are `Daily`'s).
    pub fn on_msg(&mut self, from: PlayerId, msg: ClientMsg, now: u64, out: &mut Out) {
        let Some(spot) = self.member(from).map(|m| m.spot) else { return };
        let seat = match spot {
            Spot::Seat(s) => Some(usize::from(s)).filter(|&s| self.seats[s].as_ref().is_some_and(|r| r.player == from)),
            _ => None,
        };
        match msg {
            ClientMsg::Chat(text) => {
                let text = clean(&text, CHAT_CHARS);
                if !text.is_empty() {
                    out.extend(self.members.iter().map(|m| (m.id, ServerMsg::Chat { from: Some(from), text: text.clone() })));
                }
            }
            ClientMsg::Compiling => {
                if let Some(r) = seat.and_then(|s| self.seats[s].as_mut()).filter(|r| matches!(r.phase, RunPhase::Loading { .. }) && !r.compiling) {
                    r.compiling = true;
                    self.log.push(format!("weekly: {} builds its shaders: it may go quiet, the load waits up to {} s for it", r.name, self.timing.load_timeout_ms / 1000));
                }
            }
            ClientMsg::Loaded => {
                let lead = self.timing.start_lead_ms;
                if let Some(r) = seat.and_then(|s| self.seats[s].as_mut()).filter(|r| !r.started()) {
                    (r.phase, r.go_ms, r.last_lap_at) = (RunPhase::Countdown, now + lead, now + lead);
                    out.push((from, ServerMsg::StartAt { go_ms: r.go_ms }));
                    self.changes.seats = true;
                }
            }
            ClientMsg::Lap { lap, ms } => {
                if let Some(s) = seat.filter(|&s| self.seats[s].as_ref().is_some_and(Run::started)) {
                    self.lap(s, lap, ms, now, out);
                }
            }
            ClientMsg::Finished { ms } => {
                // the last lap's own message may not have come first
                if let Some(s) = seat.filter(|&s| self.seats[s].as_ref().is_some_and(|r| r.started() && r.laps_done + 1 == r.laps)) {
                    let laps = self.seats[s].as_ref().map_or(0, |r| r.laps);
                    self.lap(s, laps, ms, now, out);
                }
            }
            ClientMsg::State(body) => {
                if let Some(s) = seat {
                    self.take_state(s, body, now);
                }
            }
            _ => {}
        }
    }

    fn take_state(&mut self, seat: usize, body: [u8; STATE_BYTES], now: u64) {
        let seq = self.next_seq;
        let Some(r) = self.seats[seat].as_mut().filter(|r| r.started()) else { return };
        let st = StateBody::from_bytes(&body);
        // only a newer one (datagrams overtake each other), and never one with NaN in it (as `Session`)
        if !st.is_finite() || (r.state.is_some() && st.clock_ms <= r.clock_ms) {
            return;
        }
        // a respawn voids the laps between the state before and this one (both, for a respawn near the line); a state
        // that comes after its lap was decided changes nothing there [I]
        if let Some((_, lap)) = r.respawns.filter(|(count, _)| *count != st.respawns) {
            r.void_laps(lap, st.lap);
        }
        (r.respawns, r.state, r.clock_ms, r.seq) = (Some((st.respawns, st.lap)), Some(body), st.clock_ms, seq);
        r.recorder.state(&body, st.clock_ms);
        if let Some((w, book)) = r.watch.as_mut() {
            // the lag: the server's clock of the run now, less the state's
            w.take(&Sample::of(&st), now as f64 - r.go_ms as f64 - st.clock_ms, book);
            self.log.extend(book.drain().into_iter().map(|line| format!("weekly: {line}")));
        }
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        self.taped(seat);
    }

    /// Lap `k` of the run in `seat` ended at its race time `ms`.
    fn lap(&mut self, seat: usize, k: u8, ms: u32, now: u64, out: &mut Out) {
        let (late, min) = (self.timing.late_ms, self.timing.min_lap_ms);
        let Some(r) = self.seats[seat].as_mut() else { return };
        if k != r.laps_done + 1 || k > r.laps {
            return;
        }
        // the game times itself: a time from the future or from long ago is moved, and its laps do not count
        let clock = now.saturating_sub(r.go_ms);
        let (limit, floor) = (clock + FINISH_SLACK_MS, clock.saturating_sub(late));
        let moved = u64::from(ms) > limit || u64::from(ms) < floor;
        let ms = if moved {
            let to = u64::from(ms).clamp(floor, limit) as u32;
            self.log.push(format!("weekly: {} reported lap {k} at {}, {} into the run: taken as {}", r.name, clock_text(ms), clock_text(clock as u32), clock_text(to)));
            to
        } else {
            ms
        }
        .max(r.last_lap_ms);
        if k >= 2 {
            let t = ms - r.last_lap_ms;
            let void = if moved || r.last_moved {
                Some(Void::Clock)
            } else if r.void >> k & 1 != 0 {
                Some(Void::Respawn)
            } else if u64::from(t) < min {
                Some(Void::TooShort)
            } else {
                None
            };
            let attempt = Attempt { n: k - 1, ms: t, void };
            r.attempts.push(attempt);
            self.events.push(Event::LapTimed { player: r.player, hash: r.hash, week: r.plan.week, day: r.plan.day, attempt, official: r.plan.official });
            r.recorder.lap_end(ms, Some((attempt.n, t, void.is_none())));
        } else {
            r.recorder.lap_end(ms, None);
        }
        (r.laps_done, r.last_lap_ms, r.last_moved, r.last_lap_at) = (k, ms, moved, now);
        self.changes.results = true;
        let (more, hash, week, day, per_day) = (k < r.laps, r.hash, r.plan.week, r.plan.day, r.plan.per_day);
        if more {
            // states past the line came first: the lap is taped already
            self.taped(seat);
            self.events.push(Event::AttemptStarted { hash, week, day, per_day });
        } else {
            self.end(seat, RunEnd::Done, out);
        }
    }

    /// The timers: a game that does not load, GO, a lap that does not come.
    pub fn tick(&mut self, now: u64, out: &mut Out) {
        let (load, lap) = (self.timing.load_timeout_ms, self.timing.race_timeout_ms);
        for s in 0..SEATS {
            let Some(r) = self.seats[s].as_mut() else { continue };
            let why = match r.phase {
                RunPhase::Loading { since } if now.saturating_sub(since) >= load => RunEnd::LoadTimeout,
                RunPhase::Driving if now.saturating_sub(r.last_lap_at) >= lap => RunEnd::LapTimeout,
                RunPhase::Countdown if now >= r.go_ms => {
                    r.phase = RunPhase::Driving;
                    continue;
                }
                _ => continue,
            };
            self.end(s, why, out);
        }
    }

    /// The newest state of every other car of the week that a run has not been sent yet, its clock moved to the
    /// run's (see the module notes), and its ghosts' states due at server time `now`: one `States` per run.
    pub fn relay(&mut self, now: u64, out: &mut Out) {
        /// a seat's newest state, as the relay passes it on
        #[derive(Clone, Copy)]
        struct Car {
            seq: u32,
            body: [u8; STATE_BYTES],
            go_ms: u64,
            week: Week,
        }
        let cars: Vec<Option<Car>> = self.seats.iter().map(|r| r.as_ref().filter(|r| r.started()).and_then(|r| r.state.map(|body| Car { seq: r.seq, body, go_ms: r.go_ms, week: r.plan.week }))).collect();
        for (i, slot) in self.seats.iter_mut().enumerate() {
            let Some(r) = slot.as_mut().filter(|r| r.started()) else { continue };
            let mut list = Vec::new();
            for (j, car) in cars.iter().enumerate() {
                if let Some(c) = car.filter(|c| j != i && c.week == r.plan.week && r.sent[j] != c.seq) {
                    r.sent[j] = c.seq;
                    list.push((j as u8, shift_clock(&c.body, c.go_ms as i64 - r.go_ms as i64)));
                }
            }
            let clock = now as f64 - r.go_ms as f64;
            for (g, feed) in r.ghosts.iter_mut().enumerate() {
                if let Some(s) = feed.as_mut().and_then(|f| f.due(clock, &mut r.ghost_sent[g])) {
                    list.push((GhostKind::ALL[g].slot(), s));
                }
            }
            if !list.is_empty() {
                out.push((r.player, ServerMsg::States(list)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timing = Timing { ready_delay_ms: 5000, load_timeout_ms: 60_000, start_lead_ms: 13_000, finish_timeout_ms: 60_000, race_timeout_ms: 600_000, min_lap_ms: 20_000, late_ms: 35_000 };

    fn h(n: u16) -> KeyHash {
        KeyHash([n as u8; 16])
    }

    fn week() -> Week {
        Week::of(Day::parse("2026-11-18").unwrap())
    }

    fn plan(attempts: u32) -> Plan {
        Plan { week: week(), track: 3, car: 5, weather: Weather::Light, day: Day::parse("2026-11-18").unwrap(), per_day: 10, attempts, official: true }
    }

    /// A room of players 1..=n.
    fn room(n: u16) -> Room {
        let mut r = Room::new(T, 32);
        for id in 1..=n {
            r.join(Member::new(id, h(id), &format!("P{id}"), [1, 2, 3], Fingerprint::default())).unwrap();
        }
        r
    }

    /// `player` starts a run of `attempts` and is driving from GO at `go`; the answer is the seat.
    fn drive(r: &mut Room, player: PlayerId, attempts: u32, go: u64) -> usize {
        let mut out = Out::new();
        r.enqueue(player).unwrap();
        assert!(r.begin(plan(attempts), go - 20_000, &mut out));
        r.on_msg(player, ClientMsg::Loaded, go - T.start_lead_ms, &mut out);
        assert!(out.contains(&(player, ServerMsg::StartAt { go_ms: go })), "{out:?}");
        r.tick(go, &mut out);
        let Spot::Seat(s) = r.member(player).unwrap().spot else { panic!("not in a seat") };
        assert_eq!(r.seat(usize::from(s)).unwrap().phase, RunPhase::Driving);
        usize::from(s)
    }

    fn state(clock_ms: f64, lap: u8, respawns: u8) -> [u8; STATE_BYTES] {
        StateBody { clock_ms, block: [0; MDE_BYTES], vel: [0.0; 3], ang: [0.0; 3], respawns, lap, keys: 0, finished_ms: None }.to_bytes()
    }

    fn msg(r: &mut Room, from: PlayerId, m: ClientMsg, now: u64) -> Out {
        let mut out = Out::new();
        r.on_msg(from, m, now, &mut out);
        out
    }

    fn timed(events: &[Event]) -> Vec<(u8, u32, Option<Void>)> {
        events.iter().filter_map(|e| if let Event::LapTimed { attempt: a, .. } = e { Some((a.n, a.ms, a.void)) } else { None }).collect()
    }

    fn started(events: &[Event]) -> usize {
        events.iter().filter(|e| matches!(e, Event::AttemptStarted { .. })).count()
    }

    /// #788: a run's game that builds its shaders while loading may be silent up to the load timeout, until its `Loaded`.
    #[test]
    fn a_compiling_run_waits_up_to_the_load_timeout() {
        let mut r = room(2);
        let mut out = Out::new();
        assert!(msg(&mut r, 1, ClientMsg::Compiling, 500).is_empty());
        assert_eq!(r.compile_wait_ms(1), None);
        r.enqueue(1).unwrap();
        assert!(r.begin(plan(3), 1000, &mut out));
        assert!(msg(&mut r, 1, ClientMsg::Compiling, 1100).is_empty());
        assert_eq!((r.compile_wait_ms(1), r.compile_wait_ms(2)), (Some(T.load_timeout_ms), None));
        msg(&mut r, 1, ClientMsg::Loaded, 40_000);
        assert_eq!(r.compile_wait_ms(1), None);
    }

    #[test]
    fn a_run_loads_alone_and_counts_its_attempts_from_the_out_lap() {
        let mut r = room(2);
        let mut out = Out::new();
        r.enqueue(1).unwrap();
        assert_eq!(r.enqueue(1), Err(Reason::NotNow), "queued already");
        assert!(r.begin(plan(3), 1000, &mut out));
        // its own game loads, with 8 copies of the week's car and nobody else on the grid
        // the week's weather goes to the game with the grid (#638)
        let ServerMsg::StartLoading { track, laps, weather: Weather::Light, grid } = &out[0].1 else { panic!("{out:?}") };
        assert_eq!((out.len(), out[0].0, *track, *laps, grid.len()), (1, 1, 3, 4, SEATS));
        assert_eq!(grid.iter().map(|g| (g.player, g.car)).collect::<Vec<_>>(), [(1, 5), (0, 5), (0, 5), (0, 5), (0, 5), (0, 5), (0, 5), (0, 5)]);
        let go = 2000 + T.start_lead_ms;
        assert_eq!(msg(&mut r, 1, ClientMsg::Loaded, 2000), vec![(1, ServerMsg::StartAt { go_ms: go })]);
        // drive: the out lap ends at 50 s, then 80 s laps
        r.tick(go, &mut out);
        msg(&mut r, 1, ClientMsg::Lap { lap: 1, ms: 50_000 }, go + 50_000);
        let ev = r.drain_events();
        assert_eq!((started(&ev), timed(&ev)), (1, vec![]), "the out lap starts attempt 1");
        msg(&mut r, 1, ClientMsg::Lap { lap: 3, ms: 200_000 }, go + 130_000);
        assert!(r.drain_events().is_empty(), "a lap out of order is not taken");
        msg(&mut r, 1, ClientMsg::Lap { lap: 2, ms: 130_000 }, go + 130_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 3, ms: 210_000 }, go + 210_500);
        let ev = r.drain_events();
        assert_eq!((started(&ev), timed(&ev)), (2, vec![(1, 80_000, None), (2, 80_000, None)]));
        // the last lap comes as Finished alone: the run is over and the seat free
        msg(&mut r, 1, ClientMsg::Finished { ms: 289_000 }, go + 289_100);
        let ev = r.drain_events();
        assert_eq!((started(&ev), timed(&ev)), (0, vec![(3, 79_000, None)]));
        let Some(Event::RunOver { player: 1, report, .. }) = ev.last() else { panic!("{ev:?}") };
        assert_eq!((report.why, report.laps, report.laps_done, report.attempts.len()), (RunEnd::Done, 4, 4, 3));
        assert_eq!((r.member(1).unwrap().spot, r.free_seat()), (Spot::Idle, Some(0)));
        assert!(msg(&mut r, 1, ClientMsg::Finished { ms: 289_000 }, go + 289_200).is_empty() && r.drain_events().is_empty());
    }

    #[test]
    fn a_run_has_at_most_98_attempts() {
        let mut r = room(1);
        let mut out = Out::new();
        r.enqueue(1).unwrap();
        r.begin(plan(350), 0, &mut out);
        assert!(matches!(out[0].1, ServerMsg::StartLoading { laps: LAPS_MAX, .. }));
    }

    #[test]
    fn void_laps_use_their_attempt() {
        let mut r = room(1);
        let go = 100_000;
        let s = drive(&mut r, 1, 6, go);
        let st = |r: &mut Room, clock: u64, lap: u8, respawns: u8| msg(r, 1, ClientMsg::State(state(clock as f64, lap, respawns)), go + clock);
        st(&mut r, 1000, 1, 0);
        msg(&mut r, 1, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 60_000);
        // attempt 1 (lap 2): a respawn halfway
        st(&mut r, 70_000, 2, 0);
        st(&mut r, 100_000, 2, 1);
        msg(&mut r, 1, ClientMsg::Lap { lap: 2, ms: 140_000 }, go + 140_000);
        // attempt 2 (lap 3): a respawn seen only in the first state of lap 4: laps 3 and 4 are void
        // (the state comes before the delayed lap message)
        st(&mut r, 190_000, 3, 1);
        st(&mut r, 221_000, 4, 2);
        msg(&mut r, 1, ClientMsg::Lap { lap: 3, ms: 220_000 }, go + 221_500);
        // an older state (overtaken in the network) is not taken, its respawn count neither
        st(&mut r, 200_000, 3, 7);
        msg(&mut r, 1, ClientMsg::Lap { lap: 4, ms: 300_000 }, go + 300_000);
        // attempt 4 (lap 5): too short
        msg(&mut r, 1, ClientMsg::Lap { lap: 5, ms: 310_000 }, go + 310_000);
        // attempt 5 (lap 6): reported 40 s after it ended: moved to 35 s ago, and the next one starts there too
        msg(&mut r, 1, ClientMsg::Lap { lap: 6, ms: 390_000 }, go + 430_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 7, ms: 475_000 }, go + 475_000);
        let ev = r.drain_events();
        assert_eq!(
            timed(&ev),
            vec![(1, 80_000, Some(Void::Respawn)), (2, 80_000, Some(Void::Respawn)), (3, 80_000, Some(Void::Respawn)), (4, 10_000, Some(Void::TooShort)), (5, 85_000, Some(Void::Clock)), (6, 80_000, Some(Void::Clock))]
        );
        assert_eq!(started(&ev), 6, "every attempt was used");
        assert!(r.seat(s).is_none(), "the run is over");
        assert!(r.log.iter().any(|l| l.contains("reported lap 6 at 6:30.000, 7:10.000 into the run: taken as 6:35.000")), "{:?}", r.log);
        // a time from the future is moved back
        let mut r = room(1);
        drive(&mut r, 1, 2, go);
        msg(&mut r, 1, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 60_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 2, ms: 150_000 }, go + 140_000);
        assert_eq!(timed(&r.drain_events()), vec![(1, 82_000, Some(Void::Clock))]);
    }

    #[test]
    fn leaving_mid_lap_uses_the_attempt_and_a_load_timeout_none() {
        let mut r = room(3);
        let go = 50_000;
        drive(&mut r, 1, 5, go);
        msg(&mut r, 1, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 60_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 2, ms: 140_000 }, go + 140_000);
        let mut out = Out::new();
        r.end_run(1, &mut out);
        let ev = r.drain_events();
        assert_eq!(started(&ev), 2, "attempt 2 started and stays used");
        assert!(matches!(ev.last(), Some(Event::RunOver { report: RunReport { why: RunEnd::Quit, laps_done: 2, .. }, .. })), "{ev:?}");
        // leaving the room is the same
        drive(&mut r, 2, 5, go + 200_000);
        msg(&mut r, 2, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 260_000);
        r.leave(2, &mut out);
        let ev = r.drain_events();
        assert!(matches!(ev.last(), Some(Event::RunOver { report: RunReport { why: RunEnd::Left, .. }, .. })) && started(&ev) == 1);
        assert!(r.member(2).is_none() && r.free_seat() == Some(0));
        // a game that does not load: nothing used
        r.enqueue(3).unwrap();
        r.begin(plan(5), 0, &mut out);
        r.tick(T.load_timeout_ms - 1, &mut out);
        assert!(r.drain_events().is_empty());
        r.tick(T.load_timeout_ms, &mut out);
        let ev = r.drain_events();
        assert_eq!((ev.len(), started(&ev)), (1, 0));
        assert!(matches!(&ev[0], Event::RunOver { report: RunReport { why: RunEnd::LoadTimeout, laps_done: 0, .. }, .. }));
        // and one that stops sending laps
        let s = drive(&mut r, 3, 5, go + 1_000_000);
        r.tick(go + 1_000_000 + T.race_timeout_ms - 1, &mut out);
        assert!(r.seat(s).is_some());
        r.tick(go + 1_000_000 + T.race_timeout_ms, &mut out);
        assert!(r.seat(s).is_none());
    }

    #[test]
    fn the_ninth_driver_waits_for_a_seat() {
        let mut r = room(9);
        let mut out = Out::new();
        for id in 1..=9 {
            r.enqueue(id).unwrap();
        }
        while r.begin(plan(3), 0, &mut out) {}
        assert_eq!((r.runs().count(), r.queue().iter().copied().collect::<Vec<_>>()), (8, vec![9]));
        assert_eq!(r.member(9).unwrap().spot, Spot::Queued);
        // the grids name the drivers already seated
        let ServerMsg::StartLoading { grid, .. } = &out.last().unwrap().1 else { panic!() };
        assert_eq!(grid.iter().map(|g| g.player).collect::<Vec<_>>(), (1..=8).collect::<Vec<_>>());
        // seat 3 frees: the others of the week are told, and 9 gets it
        out.clear();
        r.end_run(4, &mut out);
        assert_eq!(out.len(), 7);
        assert!(out.iter().all(|(p, m)| *p != 4 && *m == ServerMsg::Out { slot: 3 }));
        assert!(r.begin(plan(3), 10, &mut out));
        assert_eq!((r.member(9).unwrap().spot, r.queue().len()), (Spot::Seat(3), 0));
        // a queued player can stop waiting
        r.enqueue(4).unwrap();
        r.end_run(4, &mut out);
        assert_eq!((r.member(4).unwrap().spot, r.queue().len()), (Spot::Idle, 0));
    }

    #[test]
    fn the_door_takes_each_key_once_up_to_the_cap() {
        let mut r = Room::new(T, 2);
        let m = |id: u16, key: u16| Member::new(id, h(key), "A", [0; 3], Fingerprint::default());
        assert_eq!(r.join(m(1, 1)), Ok(()));
        assert_eq!(r.join(m(2, 1)), Err(Reason::NotNow), "the same key from another game");
        assert_eq!(r.join(m(2, 2)), Ok(()));
        assert_eq!(r.join(m(3, 3)), Err(Reason::SessionFull));
        // chat goes to everybody in the room
        let out = msg(&mut r, 2, ClientMsg::Chat(" hi\u{7} ".into()), 0);
        assert_eq!(out, vec![(1, ServerMsg::Chat { from: Some(2), text: "hi".into() }), (2, ServerMsg::Chat { from: Some(2), text: "hi".into() })]);
    }

    #[test]
    fn the_relay_moves_the_clock_to_the_receivers_run() {
        let mut r = room(3);
        // A goes at 100 s, B 20 s later
        let (go_a, go_b) = (100_000, 120_000);
        let a = drive(&mut r, 1, 5, go_a);
        let b = drive(&mut r, 2, 5, go_b);
        let mut body = StateBody::from_bytes(&state(25_000.0, 1, 0));
        (body.vel, body.keys) = ([1.5, -2.0, 3.0], 42);
        msg(&mut r, 1, ClientMsg::State(body.to_bytes()), go_a + 25_000);
        msg(&mut r, 2, ClientMsg::State(state(5_000.0, 1, 0)), go_b + 5_000);
        let mut out = Out::new();
        r.relay(0, &mut out);
        fn to(out: &Out, p: PlayerId) -> Option<ServerMsg> {
            out.iter().find(|(q, _)| *q == p).map(|(_, m)| m.clone())
        }
        // at server time 125 s A's clock says 25 s and B's 5 s: B sees A at 5 s of its own clock (A's 25 s - 20 s),
        // everything else as A sent it
        let Some(ServerMsg::States(list)) = to(&out, 2) else { panic!("{out:?}") };
        assert_eq!(list.len(), 1);
        let got = StateBody::from_bytes(&list[0].1);
        assert_eq!((usize::from(list[0].0), got.clock_ms), (a, 5_000.0));
        assert_eq!(StateBody { clock_ms: body.clock_ms, ..got }, body);
        assert_eq!(list[0].1[8..], body.to_bytes()[8..]);
        // and A sees B at 25 s of its clock (B's 5 s + 20 s)
        let Some(ServerMsg::States(list)) = to(&out, 1) else { panic!() };
        assert_eq!((usize::from(list[0].0), StateBody::from_bytes(&list[0].1).clock_ms), (b, 25_000.0));
        // nothing new: nothing sent
        out.clear();
        r.relay(0, &mut out);
        assert!(out.is_empty());
        // B ends; C takes its seat: C gets A's state, and A gets C's first one although the seat is the same
        r.end_run(2, &mut out);
        let c = drive(&mut r, 3, 5, go_b + 50_000);
        assert_eq!(c, b);
        msg(&mut r, 3, ClientMsg::State(state(1.0, 1, 0)), go_b + 50_001);
        out.clear();
        r.relay(0, &mut out);
        assert!(matches!(&to(&out, 3), Some(ServerMsg::States(l)) if l.len() == 1 && usize::from(l[0].0) == a));
        assert!(matches!(&to(&out, 1), Some(ServerMsg::States(l)) if l.len() == 1 && usize::from(l[0].0) == c));
    }

    #[test]
    fn runs_of_different_weeks_do_not_see_each_other() {
        let mut r = room(2);
        let mut out = Out::new();
        drive(&mut r, 1, 5, 100_000);
        // 2 comes in a week later (1's run outlasted Monday, in its grace)
        r.enqueue(2).unwrap();
        let next = Plan { week: Week::from_index(week().index() + 1), track: 7, ..plan(5) };
        r.begin(next, 110_000, &mut out);
        let ServerMsg::StartLoading { track: 7, grid, .. } = &out.last().unwrap().1 else { panic!() };
        assert_eq!(grid[0].player, 0, "an empty seat for 2's run");
        msg(&mut r, 2, ClientMsg::Loaded, 110_000);
        msg(&mut r, 1, ClientMsg::State(state(1.0, 1, 0)), 120_000);
        msg(&mut r, 2, ClientMsg::State(state(1.0, 1, 0)), 120_000);
        out.clear();
        r.relay(0, &mut out);
        assert!(out.is_empty(), "{out:?}");
        // and when 1's run ends, 2 is not told
        r.end_run(1, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_runs_laps_are_taped_and_its_ghosts_come_on_its_lap_clock() {
        let mut r = room(1);
        let go = 100_000;
        let s = drive(&mut r, 1, 5, go);
        let send = |r: &mut Room, from: u64, to: u64| {
            let mut c = from;
            while c < to {
                msg(r, 1, ClientMsg::State(state(c as f64, 1, 0)), go + c);
                c += 33;
            }
        };
        send(&mut r, 0, 60_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 60_000);
        send(&mut r, 60_000, 140_000);
        msg(&mut r, 1, ClientMsg::Lap { lap: 2, ms: 140_000 }, go + 140_000);
        assert!(!r.drain_events().iter().any(|e| matches!(e, Event::LapTaped { .. })), "not before a state past the line");
        send(&mut r, 140_000, 140_001);
        let ev = r.drain_events();
        let [Event::LapTaped { player: 1, lap, .. }] = &ev[..] else { panic!("{ev:?}") };
        let clocks: Vec<f64> = lap.states.iter().map(super::super::ghost::clock_of).collect();
        assert_eq!((lap.ms, lap.official, lap.name.as_str(), lap.colour, lap.track, lap.car, lap.week), (80_000, true, "P1", [1, 2, 3], 3, 5, week()));
        assert!(clocks[0] < 33.0 && *clocks.last().unwrap() >= 80_000.0, "{} .. {}", clocks[0], clocks.last().unwrap());
        // a ghost from the start of the lap in progress (140 s of the run's clock)
        let ghost = Arc::new(LapTape { states: (0..100).map(|k| state(f64::from(k) * 50.0, 2, 0)).collect::<Vec<_>>().into(), ..lap.clone() });
        let row = GhostRow { kind: GhostKind::Leader, name: "P9".into(), colour: [9; 3], ms: 5000, official: true, place: 1 };
        assert!(r.set_ghost(s, GhostKind::Leader, Some((ghost.clone(), row.clone()))));
        assert!(!r.set_ghost(s, GhostKind::Leader, Some((ghost.clone(), row.clone()))), "the same row: nothing to tell");
        assert_eq!(r.seat(s).unwrap().ghost_rows(), vec![row]);
        let mut out = Out::new();
        r.relay(go + 141_010, &mut out);
        let [(1, ServerMsg::States(list))] = &out[..] else { panic!("{out:?}") };
        assert_eq!(list.iter().map(|(slot, b)| (*slot, StateBody::from_bytes(b).clock_ms)).collect::<Vec<_>>(), [(LEADER_SLOT, 141_000.0)]);
        assert_eq!(list[0].1[8..], ghost.states[20][8..]);
        out.clear();
        r.relay(go + 141_020, &mut out);
        assert!(out.is_empty(), "nothing new due");
        // gone again
        assert!(r.set_ghost(s, GhostKind::Leader, None));
        r.relay(go + 142_000, &mut out);
        assert!(out.is_empty() && r.seat(s).unwrap().ghost_rows().is_empty());
    }

    #[test]
    fn shift_clock_moves_only_the_clock() {
        let b = state(-1234.5, 3, 9);
        let moved = shift_clock(&b, 20_000);
        assert_eq!(StateBody::from_bytes(&moved).clock_ms, 18_765.5);
        assert_eq!(moved[8..], b[8..]);
        assert_eq!(shift_clock(&moved, -20_000), b);
    }

    /// #715: a weekly run's own telemetry: a jump is a line at once, the run's end has the run's telemetry line.
    #[test]
    fn a_run_is_watched_by_the_telemetry() {
        for on in [true, false] {
            let mut r = room(1);
            r.telemetry = on;
            let go = 30_000;
            let seat = drive(&mut r, 1, 3, go);
            for k in 0..40u64 {
                let c = k * 33;
                let mut body = StateBody::from_bytes(&state(c as f64, 1, 0));
                if k >= 20 {
                    body.block[18..22].copy_from_slice(&30.0f32.to_le_bytes());
                }
                msg(&mut r, 1, ClientMsg::State(body.to_bytes()), go + c + 60);
            }
            r.end(seat, RunEnd::Quit, &mut Out::new());
            let log = r.log.join("\n");
            if on {
                assert!(log.contains("weekly: P1 jumped 30.0 m at 0:00.660 without a respawn"), "{log}");
                assert!(log.contains("weekly: P1's run telemetry: 0 overlaps, 0 one-sided hits, 1 teleport, 0 speeds, 0 falls; longest silence 33 ms; state lag median 65 ms"), "{log}");
            } else {
                assert!(!log.contains("telemetry") && !log.contains("jumped"), "{log}");
            }
        }
    }
}
