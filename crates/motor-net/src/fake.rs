//! A scripted player for tests (#7): it connects, opens or finds a session, readies up, answers the loading
//! barrier, "drives" a circle at a fixed lap time, reports laps and the finish, and notes everything it is sent.
//! No game data and no sim: the tests of this crate, the `fakerace` example and the game-side tests of phase 3
//! race it against a real server. (The bot that really drives, `motornetbot`, is phase 3.)
//!
//! In the weekly room (#578, `FakePlan::daily`) it enters the room instead of a session, starts a run, drives its laps
//! (each after the out lap is an attempt) and notes the card, the roster, the seats, the tables and `RunOver`, and the
//! run's ghosts (phase 4): `DailyGhosts` and every state on their slots.

use crate::client::{Client, Event};
use crate::proto::*;

/// What a fake player does.
#[derive(Debug, Clone, PartialEq)]
pub struct FakePlan {
    /// open the session (with track, laps and min_players below) instead of looking for it in the browser
    pub create: bool,
    pub session: String,
    pub password: String,
    pub track: u8,
    pub laps: u8,
    pub min_players: u8,
    /// a created session takes only games with the creator's data (`Fingerprint`)
    pub strict: bool,
    /// a created session allows the patch 3.0 cars (#705)
    pub extra_cars: bool,
    /// a created session's weather (#638)
    pub weather: WeatherPick,
    pub car: u8,
    /// this car's lap time: the finishing order of a race is the order of these
    pub lap_ms: u32,
    /// how long "loading" takes; `None` = never done
    pub load_ms: Option<u64>,
    /// #788: on `StartLoading` say `Compiling`, then stop for this long (not even polled: a game whose frame builds
    /// shaders), then load
    pub compile_ms: Option<u64>,
    /// leave at this race time
    pub quit_at_ms: Option<u32>,
    /// stop talking at this race time, without a word: a dead connection
    pub vanish_at_ms: Option<u32>,
    pub send_hz: u32,
    /// the creator switches recording on under this name (#412)
    pub record: Option<String>,
    /// fetch the recording when the server says it is ready
    pub fetch_tape: bool,
    /// a restarted game (#554): take the seat this token holds in that session back instead of joining
    pub rejoin: Option<(SessionId, u64)>,
    /// enter the weekly room (#578) instead of a session, and drive a run there
    pub daily: Option<DailyPlan>,
    /// what the game says about its player (protocol 13, #835), sent before the ready; `None` = a bot's silence
    pub profile: Option<Profile>,
}

/// What a fake player does in the weekly room (#578).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DailyPlan {
    /// ask for the run at this local time (once in the room; 0 = at once)
    pub start_at_ms: u64,
    /// end the run (`EndRun`) once this many laps are done (the out lap is lap 1); `None` = drive them all
    pub quit_after_laps: Option<u8>,
    /// the car respawns halfway through this lap (from 1): that attempt does not count
    pub respawn_lap: Option<u8>,
}

impl Default for FakePlan {
    fn default() -> FakePlan {
        FakePlan { create: false, session: "fake".into(), password: String::new(), track: 2, laps: 3, min_players: 2, strict: false, extra_cars: true, weather: WeatherPick::Dry, car: 1, lap_ms: 4000, load_ms: Some(200), compile_ms: None, quit_at_ms: None, vanish_at_ms: None, send_hz: 30, record: None, fetch_tape: false, rejoin: None, daily: None, profile: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeStage {
    Connecting,
    /// asking for the session list until the session shows up
    Browsing,
    InRoom,
    Loading,
    /// from `StartAt` to the results
    Driving,
    /// the results are in
    Done,
    /// out, by its plan or not
    Gone(Reason),
}

pub struct FakeRacer {
    pub client: Client,
    pub plan: FakePlan,
    pub stage: FakeStage,
    pub player: Option<PlayerId>,
    pub slot: Option<u8>,
    pub grid: Vec<GridSlot>,
    /// the weather of the race or run it was last told to load (#638)
    pub weather: Weather,
    pub go_ms: Option<u64>,
    pub results: Option<Vec<ResultRow>>,
    /// states received, and the newest clock among them, per slot
    pub states_seen: [u32; STATES_MAX],
    pub newest_clock: [f64; STATES_MAX],
    /// `LapDone` as (slot, lap, ms), `CarFinished` as (slot, ms), `Out` slots, chat lines, refusals, rooms received
    pub laps_seen: Vec<(u8, u8, u32)>,
    pub finishes_seen: Vec<(u8, u32)>,
    pub outs_seen: Vec<u8>,
    pub chat: Vec<(Option<PlayerId>, String)>,
    pub refusals: Vec<Reason>,
    pub rooms: u32,
    /// times the connection went quiet (`Event::Stalled`)
    pub stalls: u32,
    /// the recording (#412): what `TapeReady` said, the bytes once they are all in, failures, progress events
    pub tape_ready: Option<(u32, u32)>,
    pub tape: Option<Vec<u8>>,
    pub tape_failed: Vec<u32>,
    pub tape_progress: u32,
    /// the `Resync` of a rejoin (#554)
    pub resync: Option<ServerMsg>,
    /// the weekly room (#578): the newest card, roster (put together from its messages), seats, every table page and
    /// every run's end
    pub card: Option<DailyCard>,
    pub cards: u32,
    pub roster: Vec<RosterRow>,
    pub seats: Vec<SeatRow>,
    pub tables: Vec<TablePage>,
    pub runs_over: Vec<RunResult>,
    /// the newest `DailyGhosts`, and every ghost state come (slot, state), in order
    pub ghosts: Vec<GhostRow>,
    pub ghost_states: Vec<(u8, StateBody)>,
    roster_in: Vec<RosterRow>,
    run_asked: bool,
    quit_sent: bool,
    respawned: bool,
    laps: u8,
    laps_done: u8,
    finished: bool,
    readied: bool,
    vanished: bool,
    load_at: Option<u64>,
    /// #788 `compile_ms`: 1 = `Compiling` queued, 2 = sent (the freeze starts), 3 = over; and until when it is frozen
    compile: u8,
    frozen_until: u64,
    next_state_ms: u64,
    next_list_ms: u64,
}

impl FakeRacer {
    pub fn new(client: Client, plan: FakePlan) -> FakeRacer {
        FakeRacer {
            client,
            plan,
            stage: FakeStage::Connecting,
            player: None,
            slot: None,
            grid: Vec::new(),
            weather: Weather::Dry,
            go_ms: None,
            results: None,
            states_seen: [0; STATES_MAX],
            newest_clock: [f64::NEG_INFINITY; STATES_MAX],
            laps_seen: Vec::new(),
            finishes_seen: Vec::new(),
            outs_seen: Vec::new(),
            chat: Vec::new(),
            refusals: Vec::new(),
            rooms: 0,
            stalls: 0,
            tape_ready: None,
            tape: None,
            tape_failed: Vec::new(),
            tape_progress: 0,
            resync: None,
            card: None,
            cards: 0,
            roster: Vec::new(),
            seats: Vec::new(),
            tables: Vec::new(),
            runs_over: Vec::new(),
            ghosts: Vec::new(),
            ghost_states: Vec::new(),
            roster_in: Vec::new(),
            run_asked: false,
            quit_sent: false,
            respawned: false,
            laps: 0,
            laps_done: 0,
            finished: false,
            readied: false,
            vanished: false,
            load_at: None,
            compile: 0,
            frozen_until: 0,
            next_state_ms: 0,
            next_list_ms: 0,
        }
    }

    /// The race is over for this player, one way or another.
    pub fn done(&self) -> bool {
        matches!(self.stage, FakeStage::Done | FakeStage::Gone(_))
    }

    /// In the weekly room: another run (after `RunOver`), now, with the plan's `quit_after_laps` and `respawn_lap`.
    pub fn start_run(&mut self) {
        (self.stage, self.slot, self.go_ms, self.laps, self.laps_done) = (FakeStage::InRoom, None, None, 0, 0);
        (self.finished, self.quit_sent, self.respawned, self.run_asked) = (false, false, false, true);
        self.ask_run();
    }

    /// The race clock (ms since GO) by this player's estimate of the server clock.
    pub fn race_clock(&self, now_ms: u64) -> Option<f64> {
        Some(self.client.server_now_ms(now_ms)? - self.go_ms? as f64)
    }

    /// One frame.
    pub fn step(&mut self, now_ms: u64) {
        if self.vanished || now_ms < self.frozen_until {
            return;
        }
        // #788: this frame's poll sends `Compiling`; the next frame builds the shaders and holds the game
        match self.compile {
            1 => self.compile = 2,
            2 => {
                let ms = self.plan.compile_ms.unwrap_or(0);
                (self.compile, self.frozen_until) = (3, now_ms + ms);
                self.load_at = self.plan.load_ms.map(|d| now_ms + ms + d);
                return;
            }
            _ => {}
        }
        for ev in self.client.poll(now_ms) {
            self.on_event(now_ms, ev);
        }
        match self.stage {
            FakeStage::Browsing if now_ms >= self.next_list_ms => {
                self.next_list_ms = now_ms + 500;
                self.client.send(ClientMsg::ListSessions);
            }
            FakeStage::Loading if self.load_at.is_some_and(|t| now_ms >= t) => {
                self.load_at = None;
                self.client.send(ClientMsg::Loaded);
                // a rejoin into a running race: no start to wait for
                if self.go_ms.is_some() {
                    (self.stage, self.next_state_ms) = (FakeStage::Driving, now_ms);
                }
            }
            FakeStage::Driving => self.drive(now_ms),
            FakeStage::InRoom if self.plan.daily.is_some_and(|d| now_ms >= d.start_at_ms) && !self.run_asked => {
                self.run_asked = true;
                self.ask_run();
            }
            _ => {}
        }
    }

    /// A weekly run, its profile first (#835: as the game, which sends it as the run loads).
    fn ask_run(&mut self) {
        if let Some(p) = &self.plan.profile {
            self.client.send(ClientMsg::Profile(p.clone()));
        }
        self.client.send(ClientMsg::StartRun);
    }

    fn on_event(&mut self, now_ms: u64, ev: Event) {
        match ev {
            Event::Connected { player, .. } => {
                self.player = Some(player);
                let p = &self.plan;
                if let Some((id, token)) = p.rejoin {
                    self.client.send(ClientMsg::Rejoin { id, token });
                } else if p.daily.is_some() {
                    self.client.send(ClientMsg::JoinSession { id: DAILY_ID, password: String::new(), car: 0 });
                } else if p.create {
                    self.client.send(ClientMsg::CreateSession { name: p.session.clone(), password: p.password.clone(), track: p.track, laps: p.laps, min_players: p.min_players, car: p.car, strict: p.strict, extra_cars: p.extra_cars, weather: p.weather });
                    if p.record.is_some() {
                        self.client.send(ClientMsg::SetRecord(p.record.clone()));
                    }
                } else {
                    (self.stage, self.next_list_ms) = (FakeStage::Browsing, now_ms);
                }
            }
            Event::Disconnected(why) => {
                if self.stage != FakeStage::Done {
                    self.stage = FakeStage::Gone(why);
                }
            }
            Event::Stalled(on) => self.stalls += u32::from(on),
            Event::TapeProgress { .. } => self.tape_progress += 1,
            Event::Tape { data, .. } => self.tape = Some(data),
            Event::TapeFailed(id) => self.tape_failed.push(id),
            Event::Msg(msg) => match msg {
                ServerMsg::Sessions { entries, .. } => {
                    if let (FakeStage::Browsing, Some(e)) = (self.stage, entries.iter().find(|e| e.id != DAILY_ID && e.name == self.plan.session)) {
                        self.client.send(ClientMsg::JoinSession { id: e.id, password: self.plan.password.clone(), car: self.plan.car });
                    }
                }
                ServerMsg::Room(room) => {
                    self.rooms += 1;
                    if matches!(self.stage, FakeStage::Connecting | FakeStage::Browsing) {
                        self.stage = FakeStage::InRoom;
                    }
                    // one race: no second ready after the results
                    if room.phase == Phase::Lobby && !self.readied && self.results.is_none() {
                        self.readied = true;
                        if let Some(p) = &self.plan.profile {
                            self.client.send(ClientMsg::Profile(p.clone()));
                        }
                        self.client.send(ClientMsg::SetReady(true));
                    }
                }
                ServerMsg::Refuse(why) => {
                    self.refusals.push(why);
                    if self.stage == FakeStage::Browsing || ((self.plan.rejoin.is_some() || self.plan.daily.is_some()) && self.stage == FakeStage::Connecting) {
                        self.stage = FakeStage::Gone(why);
                    }
                }
                ServerMsg::Left(why) => self.stage = FakeStage::Gone(why),
                ServerMsg::Chat { from, text } => self.chat.push((from, text)),
                ServerMsg::StartLoading { laps, grid, weather, .. } => {
                    self.weather = weather;
                    self.slot = grid.iter().position(|g| Some(g.player) == self.player).map(|s| s as u8);
                    (self.grid, self.laps) = (grid, laps);
                    (self.stage, self.load_at) = (FakeStage::Loading, self.plan.load_ms.map(|d| now_ms + d));
                    if self.plan.compile_ms.is_some() {
                        self.client.send(ClientMsg::Compiling);
                        (self.compile, self.load_at) = (1, None);
                    }
                }
                ServerMsg::Resync { player, laps, go_ms, ref cars, .. } => {
                    self.player = Some(player);
                    self.slot = cars.iter().position(|c| c.player == player).map(|s| s as u8);
                    self.grid = cars.iter().map(|c| GridSlot { player: c.player, car: c.car }).collect();
                    self.laps_done = self.slot.and_then(|s| cars.get(usize::from(s))).map_or(0, |c| c.laps);
                    (self.laps, self.go_ms) = (laps, go_ms);
                    (self.stage, self.load_at) = (FakeStage::Loading, self.plan.load_ms.map(|d| now_ms + d));
                    self.resync = Some(msg);
                }
                ServerMsg::StartAt { go_ms } => {
                    (self.go_ms, self.stage, self.next_state_ms) = (Some(go_ms), FakeStage::Driving, now_ms);
                }
                ServerMsg::States(list) => {
                    for (slot, body) in list {
                        if let Some(n) = self.states_seen.get_mut(usize::from(slot)) {
                            *n += 1;
                            let clock = StateBody::from_bytes(&body).clock_ms;
                            self.newest_clock[usize::from(slot)] = self.newest_clock[usize::from(slot)].max(clock);
                        }
                        if slot >= LEADER_SLOT {
                            self.ghost_states.push((slot, StateBody::from_bytes(&body)));
                        }
                    }
                }
                ServerMsg::LapDone { slot, lap, ms } => self.laps_seen.push((slot, lap, ms)),
                ServerMsg::CarFinished { slot, ms } => self.finishes_seen.push((slot, ms)),
                ServerMsg::Out { slot } => {
                    self.outs_seen.push(slot);
                    if Some(slot) == self.slot && matches!(self.stage, FakeStage::Loading | FakeStage::Driving) {
                        // the barrier gave up on us: back in the room
                        self.stage = FakeStage::InRoom;
                    }
                }
                ServerMsg::Results(rows) => {
                    self.results = Some(rows);
                    self.stage = FakeStage::Done;
                }
                ServerMsg::DailySummary(card) => (self.card, self.cards) = (Some(card), self.cards + 1),
                ServerMsg::DailyRoster { last, rows } => {
                    self.roster_in.extend(rows);
                    if last {
                        self.roster = std::mem::take(&mut self.roster_in);
                        // in the room once the room lists us
                        if self.stage == FakeStage::Connecting && self.roster.iter().any(|r| Some(r.id) == self.player) {
                            self.stage = FakeStage::InRoom;
                        }
                    }
                }
                ServerMsg::DailySeats(seats) => self.seats = seats,
                ServerMsg::DailyGhosts(rows) => self.ghosts = rows,
                ServerMsg::DailyTable(t) => self.tables.push(t),
                ServerMsg::RunOver(run) => {
                    self.runs_over.push(run);
                    self.stage = FakeStage::Done;
                }
                ServerMsg::TapeReady { id, bytes } => {
                    self.tape_ready = Some((id, bytes));
                    if self.plan.fetch_tape {
                        self.client.fetch_tape(id);
                    }
                }
                _ => {}
            },
        }
    }

    /// The car's state at race time `clock` (ms): on a circle, one round per lap time.
    fn body(&self, clock: f64) -> StateBody {
        let lap_ms = f64::from(self.plan.lap_ms.max(1));
        let t = clock.max(0.0);
        let turn = if self.finished { 0.0 } else { t / lap_ms * std::f64::consts::TAU };
        let r = 100.0 + 4.0 * f64::from(self.slot.unwrap_or(0));
        let speed = if clock > 0.0 && !self.finished { r * std::f64::consts::TAU / (lap_ms / 1000.0) } else { 0.0 };
        let mut block = [0u8; MDE_BYTES];
        for (i, v) in [r * turn.cos(), 0.0, r * turn.sin()].iter().enumerate() {
            block[18 + 4 * i..22 + 4 * i].copy_from_slice(&(*v as f32).to_le_bytes());
        }
        StateBody {
            clock_ms: clock,
            block,
            vel: [(-turn.sin() * speed) as f32, 0.0, (turn.cos() * speed) as f32],
            ang: [0.0, (std::f64::consts::TAU / (lap_ms / 1000.0)) as f32, 0.0],
            respawns: u8::from(self.respawned),
            // the lap the car is on, from 1, as the game's (`Progress::lap`)
            lap: (self.laps_done + 1).min(self.laps.max(1)),
            keys: (t % lap_ms / lap_ms * 100.0) as u16,
            finished_ms: self.finished.then_some(u32::from(self.laps) * self.plan.lap_ms),
        }
    }

    fn drive(&mut self, now_ms: u64) {
        let Some(clock) = self.race_clock(now_ms) else { return };
        if now_ms >= self.next_state_ms {
            self.next_state_ms = now_ms + u64::from(1000 / self.plan.send_hz.clamp(1, 1000));
            let body = self.body(clock);
            self.client.send_state(&body);
        }
        if clock < 0.0 {
            return;
        }
        let t = clock as u32;
        let daily = self.plan.daily.unwrap_or_default();
        if daily.respawn_lap.is_some_and(|l| l == self.laps_done + 1 && t >= u32::from(self.laps_done) * self.plan.lap_ms + self.plan.lap_ms / 2) {
            self.respawned = true;
        }
        while self.laps_done < self.laps && t >= (u32::from(self.laps_done) + 1) * self.plan.lap_ms {
            self.laps_done += 1;
            let ms = u32::from(self.laps_done) * self.plan.lap_ms;
            self.client.send(ClientMsg::Lap { lap: self.laps_done, ms });
            if self.laps_done == self.laps {
                self.finished = true;
                self.client.send(ClientMsg::Finished { ms });
            }
        }
        if daily.quit_after_laps.is_some_and(|q| self.laps_done >= q && self.laps_done < self.laps) && !self.quit_sent {
            self.quit_sent = true;
            self.client.send(ClientMsg::EndRun);
        }
        if self.plan.quit_at_ms.is_some_and(|q| t >= q) {
            self.client.close(now_ms);
            self.stage = FakeStage::Gone(Reason::Left);
        } else if self.plan.vanish_at_ms.is_some_and(|v| t >= v) {
            self.vanished = true;
            self.stage = FakeStage::Gone(Reason::Timeout);
        }
    }
}
