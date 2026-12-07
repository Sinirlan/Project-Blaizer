//! One race room and its race (#7, our design): a state machine without I/O. The server feeds it the members'
//! messages and the time; what it wants sent comes back as `(player, message)` pairs.
//!
//! Lobby -> Loading -> Countdown -> Racing -> Finishing -> Lobby:
//! - **Lobby:** players pick cars and ready up; the owner sets track and laps. When everybody is ready and there
//!   are at least `min_players`, `start_at` is set `ready_delay` ahead; an un-ready or a new player takes it back.
//! - **Loading:** the grid is drawn (`StartLoading`) and the server waits for every `Loaded` (the barrier). Who
//!   is not loaded after `load_timeout` sits the race out.
//! - **Countdown:** `StartAt` names the server time of GO, `start_lead` ahead; states are relayed from here on.
//! - **Racing:** each game times its own car and reports `Lap` and `Finished`.
//! - **Finishing:** from the first finisher the others have `finish_timeout`.
//! - Back to the Lobby with `Results`: finishers by time, then those still driving by how far they got, then
//!   those who left. Everybody is un-ready again.
//!
//! A player who joins during a race waits in the room for the next one. A member who leaves mid-race is `Out`
//! (shown as not finished); the owner's role goes to whoever has been in the room longest.
//! `Out` for a game's own slot means: you are not in this race (the loading barrier gave up on you).
//!
//! Phase 6 of #7:
//! - **Away.** A member the server has not heard from for a few seconds is `away` (`set_away`): the start waits
//!   for it, its car stays in the race. The server drops it only after the seat timeout.
//! - **Join checks** on the games' `Fingerprint`s, against the creator's (kept as the session's reference): a car
//!   can only be picked if every member has it; a member whose track or car files or physics tuning differ is
//!   flagged in the room; a `strict` session refuses such a game at the door (`refuses`).
//! - **Time sanity.** The games time themselves, so the server only cuts what cannot be: a finish from the
//!   future or from long ago, a lap or a race shorter than `Timing::min_lap_ms` allows.
//!
//! #412: **Recording.** The owner switches it on in the lobby (`SetRecord`, everybody un-readies: they agree to a
//! recorded race). From the loading on, the states the session takes go into a `tape::TapeRec` too; at the results
//! it becomes `last_tape` (the session's only one; the next recorded race replaces it) and the racers get `TapeReady`.
//!
//! #705: **Extra cars.** The patch 3.0 cars (11-14) are allowed by default. The owner switches them off at creation or in
//! the lobby (`SetExtraCars`, everybody un-readies); a member in one of them, and a joiner who asks for one, is put in
//! the lowest car everybody has (`stand_in`, `fit_car`), and `SetCar` for one is refused (`CarNotAllowed`).
//! #787: `Room::cars` says which cars can be picked (allowed, and in every member's game); the games hide the rest, and a joiner
//! whose car some member lacks gets the stand-in as well (`SetCar` for one is still refused, `CarMissing`).
//!
//! #638: **Weather.** The owner picks the races' weather at creation or in the lobby (`SetWeather`, everybody
//! un-readies): Dry (the default), Light, Heavy or Random. The race's weather goes out with the grid in `StartLoading`
//! (and `Resync`), so every game drives the same; a Random room's is rolled there, from the server's rng after the
//! grid's draws (`weather::WeatherPick::roll`), and said in the room.
//!
//! #554: **Rejoin.** Every member has a seat token (`Member::token`, the server's to issue). A racer whose game is gone
//! in a running race keeps its member and its car (`parkable`; the server holds the seat), and a restarted game takes
//! both back with the token (`seat_of`, `rejoin`): `Resync` tells it the race as it stands, and states go to it again
//! once it has loaded.
//!
//! #788: **Shader compiles.** A game that is about to build its shaders at the loading barrier says so (`Compiling`): the
//! room flags it (`RoomPlayer::COMPILING`) until its `Loaded`, and the server lets it be silent up to the load timeout
//! instead of the seat timeout (`compile_wait_ms`), since a game whose frame blocks sends nothing.
//!
//! #715: **Telemetry.** From the loading on, the states the session takes also go to a `telemetry::RaceWatch` (unless
//! `telemetry` is off): its lines come into `log` as `race N: ...` while the race runs, and `end_race` adds the race's
//! `race N telemetry: ...` line before the results.
//!
//! #835: **Upload.** With `upload` on (`Upload`, copied when the room is made) every race is recorded, not only a named one,
//! and `end_race` leaves a `RaceReport` in `report`: every racer in finishing order with the game it raced with, and the
//! recording. The server keeps the official rows (`upload`). A recording nobody asked for with `/record` stays private
//! (`tape_public`): no `TapeReady`, no `last_tape`, no archive file.

use std::sync::Arc;

use crate::proto::*;
use crate::tape::{TapeCar, TapeRec};
use crate::telemetry::RaceWatch;
use crate::upload;
use crate::wire::{clean, Rng};

/// Race recording on this server (#412).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordCfg {
    /// the server records races at all (`Record`)
    pub on: bool,
    /// a recording stops at this size (`RecordMaxMb`)
    pub max_bytes: usize,
}

impl Default for RecordCfg {
    fn default() -> RecordCfg {
        RecordCfg { on: true, max_bytes: 8 << 20 }
    }
}

/// The session's waits, ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// from "everybody is ready" to loading
    pub ready_delay_ms: u64,
    /// how long the loading barrier waits
    pub load_timeout_ms: u64,
    /// from "everybody has loaded" to GO: the sim's 12 s of fly-by and countdown, and a second for delivery
    pub start_lead_ms: u64,
    /// from the first finisher to the end of the race
    pub finish_timeout_ms: u64,
    /// a race nobody finishes ends after this
    pub race_timeout_ms: u64,
    /// a lap shorter than this is not believed, nor a finish before the race's laps times this (0 = anything goes)
    pub min_lap_ms: u64,
    /// a finish reported this long after it happened is moved up to here: longer than the seat hold
    /// (`ServerConfig::seat_ms`), which is what lets an honest game report late
    pub late_ms: u64,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing { ready_delay_ms: 5000, load_timeout_ms: 60_000, start_lead_ms: 13_000, finish_timeout_ms: 60_000, race_timeout_ms: 30 * 60_000, min_lap_ms: 5000, late_ms: 35_000 }
    }
}

/// A room goes out again for changed pings alone at most this often.
const PING_ROOM_MS: u64 = 2000;
/// A reported finish time may be this far ahead of the server's own race clock (clock estimates differ a little).
pub(crate) const FINISH_SLACK_MS: u64 = 2000;

/// What the session wants sent.
pub type Out = Vec<(PlayerId, ServerMsg)>;

/// #816: a race's finishers as the session saw them (`Session::results`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceResult {
    pub track: u8,
    pub laps: u8,
    /// raced in the rain (light or heavy)
    pub wet: bool,
    pub finishers: Vec<Finisher>,
}

/// #835: a race as the report needs it (`Session::report`): everybody who raced, in finishing order, and the recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceReport {
    pub track: u8,
    pub laps: u8,
    pub wet: bool,
    /// server time of GO (`Session::go_ms`), ms
    pub go_ms: u64,
    pub rows: Vec<ReportRow>,
    /// the encoded `tape::Tape`, if the race was recorded and had a state
    pub tape: Option<Arc<[u8]>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRow {
    pub player: PlayerId,
    pub name: String,
    pub car: u8,
    pub colour: [u8; 3],
    pub status: upload::Status,
    /// 0 unless finished
    pub race_ms: u32,
    pub best_lap_ms: u32,
    /// the race time at which the best lap began
    pub best_lap_start_ms: u32,
    /// the game it raced with (kept in the racer, so a player who left still has it)
    pub fp: Fingerprint,
    pub profile: Option<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finisher {
    pub player: PlayerId,
    pub name: String,
    pub car: u8,
    pub race_ms: u32,
    pub lap_ms: u32,
    /// the game it raced with (`Member::fp`; the default, never official, for a player no longer in the room)
    pub fp: Fingerprint,
}

/// A player in the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: PlayerId,
    pub name: String,
    pub colour: [u8; 3],
    pub car: u8,
    pub ready: bool,
    pub ping: u16,
    /// the grid slot in the running race
    pub slot: Option<u8>,
    /// what the game says it races with
    pub fp: Fingerprint,
    /// not heard from for a while (the server says so)
    pub away: bool,
    /// the horn it picked (`RoomPlayer::horn`)
    pub horn: String,
    /// the seat token (#554, `ServerMsg::Seat`): the server issues it; 0 = none
    pub token: u64,
    /// the weekly challenge's reputation tier (#578, `RoomPlayer::tier`), as it was when the player came in
    pub tier: u8,
    /// #835: what the game said about its player (`ClientMsg::Profile`); none from a bot or a test client
    pub profile: Option<Profile>,
}

impl Member {
    pub fn new(id: PlayerId, name: &str, colour: [u8; 3], car: u8) -> Member {
        Member { id, name: name.to_owned(), colour, car, ready: false, ping: 0, slot: None, fp: Fingerprint::default(), away: false, horn: String::new(), token: 0, tier: 0, profile: None }
    }

    pub fn with_fp(mut self, fp: Fingerprint) -> Member {
        self.fp = fp;
        self
    }

    pub fn with_profile(mut self, profile: Option<Profile>) -> Member {
        self.profile = profile;
        self
    }

    pub fn with_horn(mut self, horn: &str) -> Member {
        self.horn = horn.to_owned();
        self
    }

    pub fn with_token(mut self, token: u64) -> Member {
        self.token = token;
        self
    }

    pub fn with_tier(mut self, tier: u8) -> Member {
        self.tier = tier;
        self
    }
}

/// A car of the running race; the index in `Session::racers` is its slot.
#[derive(Debug, Clone)]
pub struct Racer {
    pub player: PlayerId,
    pub name: String,
    pub colour: [u8; 3],
    pub car: u8,
    /// the game has loaded the race (after a rejoin: loaded it again)
    pub loaded: bool,
    /// #788: since when the game says it builds its shaders at the loading barrier (`Compiling`, until its `Loaded`)
    pub compiling_since: Option<u64>,
    /// still in the session and in the race
    pub here: bool,
    /// laps completed, by the `Lap` messages
    pub laps: u8,
    pub best_lap_ms: u32,
    /// #835: the race time at which the best lap began
    pub best_lap_start_ms: u32,
    last_lap_ms: u32,
    /// #835: the game it raced with
    pub fp: Fingerprint,
    /// #835: its player's profile, as the last one before the race ended (a player who left keeps it)
    pub profile: Option<Profile>,
    pub finished_ms: Option<u32>,
    state: Option<[u8; STATE_BYTES]>,
    clock_ms: f64,
    /// counts the states taken
    seq: u32,
    /// the progress in the newest state
    pub lap: u8,
    pub keys: u16,
    /// which state of each other car this one was last sent
    sent: [u32; MAX_PLAYERS],
}

pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub password: String,
    pub track: u8,
    pub laps: u8,
    pub min_players: u8,
    /// only a game whose fingerprint is `fp_ref` may join
    pub strict: bool,
    /// the patch 3.0 cars (11-14) may be picked (#705); `open_without_extra_cars` right after `new` turns it off
    pub extra_cars: bool,
    /// the races' weather (#638); `open_with_weather` right after `new` sets a creator's pick other than Dry
    pub weather: WeatherPick,
    /// the running race's weather: `weather`, or what a Random room rolled at the loading (`begin_loading`)
    pub race_weather: Weather,
    /// the creator's fingerprint: what the members are compared with, whoever owns the session later
    pub fp_ref: Fingerprint,
    pub owner: PlayerId,
    /// in the order they joined
    pub members: Vec<Member>,
    pub phase: Phase,
    pub start_at: Option<u64>,
    phase_since: u64,
    /// server time of GO (from the countdown on)
    pub go_ms: u64,
    finish_by: Option<u64>,
    pub racers: Vec<Racer>,
    /// races started and ended
    pub started: u32,
    pub ended: u32,
    timing: Timing,
    dirty: bool,
    ping_dirty: bool,
    last_room_ms: u64,
    /// lines for the server's log
    pub log: Vec<String>,
    /// the next races are recorded, under this name (#412)
    pub record: Option<String>,
    pub rec_cfg: RecordCfg,
    /// the running race's recording
    tape_rec: Option<TapeRec>,
    /// the last recorded race: its id (the race number) and the encoded `tape::Tape`
    pub last_tape: Option<(u32, Arc<[u8]>)>,
    /// a recording that has just finished, for the server's race archive (#563): race number, name, the tape
    pub finished: Option<(u32, String, Arc<[u8]>)>,
    /// #816: the last race's finishers, for the server's records (`records`), until it takes them
    pub results: Option<RaceResult>,
    /// #835: every race is recorded and reported (`Upload`); copied from the server's settings when the room is made
    pub upload: bool,
    /// #835: the last race's report for the upload (`upload`), until the server takes it
    pub report: Option<RaceReport>,
    /// the running race's recording goes to the room and the archive (`/record`), not only to the upload
    tape_public: bool,
    /// the races are watched for suspicious car states (#715, `Telemetry`); copied from the server's settings when the
    /// room is made
    pub telemetry: bool,
    /// the running race's checks
    watch: Option<RaceWatch>,
}

fn clock_text(ms: u32) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: SessionId, name: String, password: String, track: u8, laps: u8, min_players: u8, strict: bool, owner: Member, timing: Timing, now: u64, out: &mut Out) -> Session {
        let mut s = Session {
            id,
            name,
            password,
            track,
            laps,
            min_players,
            strict,
            extra_cars: true,
            weather: WeatherPick::Dry,
            race_weather: Weather::Dry,
            fp_ref: owner.fp,
            owner: owner.id,
            members: vec![owner],
            phase: Phase::Lobby,
            start_at: None,
            phase_since: now,
            go_ms: 0,
            finish_by: None,
            racers: Vec::new(),
            started: 0,
            ended: 0,
            timing,
            dirty: true,
            ping_dirty: false,
            last_room_ms: now,
            log: Vec::new(),
            record: None,
            rec_cfg: RecordCfg::default(),
            tape_rec: None,
            last_tape: None,
            finished: None,
            results: None,
            upload: false,
            report: None,
            tape_public: false,
            telemetry: true,
            watch: None,
        };
        s.check_start(now);
        s.flush_room(now, out);
        s
    }

    pub fn is_full(&self) -> bool {
        self.members.len() >= MAX_PLAYERS
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Car states flow (from the countdown to the results).
    pub fn relaying(&self) -> bool {
        matches!(self.phase, Phase::Countdown | Phase::Racing | Phase::Finishing)
    }

    pub fn room(&self) -> Room {
        Room {
            id: self.id,
            name: self.name.clone(),
            track: self.track,
            laps: self.laps,
            min_players: self.min_players,
            owner: self.owner,
            phase: self.phase,
            start_at: self.start_at,
            strict: self.strict,
            extra_cars: self.extra_cars,
            cars: (1..=CAR_MAX).filter(|&c| self.pickable(c)).fold(0, |m, c| m | 1 << (c - 1)),
            weather: self.weather,
            players: self.members.iter().map(|m| RoomPlayer { id: m.id, name: m.name.clone(), car: m.car, colour: m.colour, ready: m.ready, racing: m.slot.is_some(), ping: m.ping, flags: self.flags(m), horn: m.horn.clone(), tier: m.tier }).collect(),
            record: self.record.clone(),
        }
    }

    fn flags(&self, m: &Member) -> u8 {
        let mut flags = if m.away { RoomPlayer::AWAY } else { 0 };
        // the loading barrier: who has loaded (#552)
        let racer = m.slot.and_then(|s| self.racers.get(usize::from(s))).filter(|_| self.phase == Phase::Loading);
        if racer.is_some_and(|r| r.loaded) {
            flags |= RoomPlayer::LOADED;
        }
        // #788: and who builds its shaders meanwhile
        if racer.is_some_and(|r| r.compiling_since.is_some() && !r.loaded) {
            flags |= RoomPlayer::COMPILING;
        }
        // a game that reported nothing cannot be compared
        if m.fp.reported() && self.fp_ref.reported() {
            if !m.fp.same_files(&self.fp_ref, self.track, m.car) {
                flags |= RoomPlayer::DATA;
            }
            if m.fp.tune != self.fp_ref.tune {
                flags |= RoomPlayer::TUNE;
            }
        }
        flags
    }

    /// Why `m` may not join, if it may not: a strict session takes only the reference's data and tuning, and
    /// every game in a room has to have every car that is driven in it.
    pub fn refuses(&self, m: &Member) -> Option<Reason> {
        if self.strict && !(m.fp.reported() && m.fp.same_as(&self.fp_ref)) {
            return Some(Reason::DataDiffers);
        }
        let cars = self.members.iter().all(|o| o.fp.has_car(m.car) && m.fp.has_car(o.car)) && m.fp.has_car(m.car);
        (!cars).then_some(Reason::CarMissing)
    }

    /// The creator's choice, made right after `new` (#705): without the extra cars the owner gets a `Room` that says so.
    pub fn open_without_extra_cars(&mut self, now: u64, out: &mut Out) {
        self.extra_cars = false;
        self.dirty = true;
        self.flush_room(now, out);
    }

    /// The creator's weather, set right after `new` (#638): the owner gets a `Room` that says so.
    pub fn open_with_weather(&mut self, pick: WeatherPick, now: u64, out: &mut Out) {
        self.weather = pick;
        self.dirty = true;
        self.flush_room(now, out);
    }

    /// Car `car` may be picked here: the extra cars (11-14) only while the session allows them (#705).
    pub fn allows(&self, car: u8) -> bool {
        self.extra_cars || !is_extra_car(car)
    }

    /// Car `car` may be picked here: the session allows it and every member's game has it (#787, `Room::cars`).
    pub fn pickable(&self, car: u8) -> bool {
        self.allows(car) && self.members.iter().all(|m| m.fp.has_car(car))
    }

    /// The car a player gets who may not have the one it asked for: the lowest allowed car that its game and every
    /// member's game have (#705); car 1 if there is none.
    pub fn stand_in(&self, m: &Member) -> u8 {
        (1..=CAR_MAX).find(|&c| self.allows(c) && m.fp.has_car(c) && self.members.iter().all(|o| o.id == m.id || o.fp.has_car(c))).unwrap_or(1)
    }

    /// `m` with a car this session does not allow, or that some game in it lacks, swapped for its `stand_in` (#705, #787).
    pub fn fit_car(&self, mut m: Member) -> Member {
        if !self.pickable(m.car) || !m.fp.has_car(m.car) {
            m.car = self.stand_in(&m);
        }
        m
    }

    /// A line from the server to the room.
    pub fn tell(&self, text: &str, out: &mut Out) {
        out.extend(self.members.iter().map(|m| (m.id, ServerMsg::Chat { from: None, text: text.to_owned() })));
    }

    /// The server lost or found the player's connection. The start waits for an away member; back again, the
    /// ready ones get the full delay.
    pub fn set_away(&mut self, player: PlayerId, away: bool, now: u64, out: &mut Out) {
        let Some(m) = self.members.iter_mut().find(|m| m.id == player) else { return };
        if m.away != away {
            m.away = away;
            self.dirty = true;
            self.check_start(now);
            self.flush_room(now, out);
        }
    }

    /// #554: may the player's seat outlive its connection? A racer in a running race that has not finished: its car
    /// stays, and a restarted game can take it back (`rejoin`). Anyone else just leaves.
    pub fn parkable(&self, player: PlayerId) -> bool {
        self.phase.in_race() && self.members.iter().find(|m| m.id == player).and_then(|m| m.slot).and_then(|s| self.racers.get(usize::from(s))).is_some_and(|r| r.here && r.player == player && r.finished_ms.is_none())
    }

    /// #788: `player` is a racer at the loading barrier whose game said it builds its shaders and has not loaded yet: the
    /// server lets it be silent up to this session's load timeout, which this gives.
    pub fn compile_wait_ms(&self, player: PlayerId) -> Option<u64> {
        let waits = self.phase == Phase::Loading && self.racers.iter().any(|r| r.player == player && r.here && !r.loaded && r.compiling_since.is_some());
        waits.then_some(self.timing.load_timeout_ms)
    }

    /// #554: the member whose seat token this is.
    pub fn seat_of(&self, token: u64) -> Option<PlayerId> {
        self.members.iter().find(|m| token != 0 && m.token == token).map(|m| m.id)
    }

    /// #554: `player`'s game was restarted and is back on a new connection with its seat token; the server checked
    /// it (`seat_of`, `parkable`). The member gets a new token, the room sees it back, and the game gets the race as
    /// it stands (`Resync`). Its car's states flow again once it has loaded the race (`Loaded`). Returns why not
    /// (the new game's data does not fit the room, as for a join).
    pub fn rejoin(&mut self, player: PlayerId, token: u64, fp: Fingerprint, now: u64, out: &mut Out) -> Result<(), Reason> {
        let Some(mi) = self.members.iter().position(|m| m.id == player) else { return Err(Reason::NoSeat) };
        let Some(slot) = self.members[mi].slot.map(usize::from).filter(|_| self.parkable(player)) else { return Err(Reason::NoSeat) };
        if let Some(why) = self.refuses(&self.members[mi].clone().with_fp(fp)) {
            return Err(why);
        }
        let m = &mut self.members[mi];
        (m.token, m.fp, m.away) = (token, fp, false);
        (self.racers[slot].loaded, self.racers[slot].compiling_since) = (false, None);
        self.dirty = true;
        out.push((player, ServerMsg::Seat { token }));
        self.flush_room(now, out);
        let cars = self
            .racers
            .iter()
            .map(|r| ResyncCar { player: r.player, car: r.car, name: r.name.clone(), colour: r.colour, here: r.here, laps: r.laps, last_lap_ms: r.last_lap_ms, best_lap_ms: r.best_lap_ms, finished_ms: r.finished_ms })
            .collect();
        let go_ms = self.relaying().then_some(self.go_ms);
        out.push((player, ServerMsg::Resync { player, track: self.track, laps: self.laps, weather: self.race_weather, go_ms, cars, own: self.racers[slot].state }));
        self.log.push(format!("{} rejoined the race (lap {} of {})", self.racers[slot].name, self.racers[slot].laps + 1, self.laps));
        Ok(())
    }

    pub fn entry(&self) -> SessionEntry {
        SessionEntry { id: self.id, name: self.name.clone(), track: self.track, laps: self.laps, players: self.members.len() as u8, max_players: MAX_PLAYERS as u8, locked: !self.password.is_empty(), phase: self.phase }
    }

    pub fn join(&mut self, m: Member, now: u64, out: &mut Out) {
        self.members.push(m);
        self.dirty = true;
        self.check_start(now);
        self.flush_room(now, out);
    }

    /// The player is gone from the room (left, dropped or kicked).
    pub fn leave(&mut self, player: PlayerId, now: u64, out: &mut Out) {
        let Some(i) = self.members.iter().position(|m| m.id == player) else { return };
        let m = self.members.remove(i);
        if self.owner == player {
            if let Some(next) = self.members.first() {
                self.owner = next.id;
                self.log.push(format!("{} is now the owner", next.name));
            }
        }
        if let Some(slot) = m.slot {
            self.racer_out(slot, out);
            self.after_racer_change(now, out);
        }
        // whoever is left and ready gets the full delay again
        self.start_at = None;
        self.dirty = true;
        self.check_start(now);
        self.flush_room(now, out);
    }

    /// An admin closes the session: everybody is told and is out.
    pub fn close(&mut self, why: Reason, out: &mut Out) {
        out.extend(self.members.drain(..).map(|m| (m.id, ServerMsg::Left(why))));
        self.racers.clear();
        (self.tape_rec, self.last_tape) = (None, None);
    }

    /// The player's ping changed (the room goes out at the next tick that may send it).
    /// #835: a `Profile` from `player`: the member keeps it for the next race, and the racer of the race that runs
    /// takes it too (the controller changes while driving; the report names the one it finished with).
    pub fn set_profile(&mut self, player: PlayerId, profile: Profile) {
        if let Some(r) = self.racers.iter_mut().find(|r| r.player == player) {
            r.profile = Some(profile.clone());
        }
        if let Some(m) = self.members.iter_mut().find(|m| m.id == player) {
            m.profile = Some(profile);
        }
    }

    pub fn set_ping(&mut self, player: PlayerId, ping: u16) {
        if let Some(m) = self.members.iter_mut().find(|m| m.id == player) {
            self.ping_dirty |= m.ping != ping;
            m.ping = ping;
        }
    }

    /// A message of member `from` (the server keeps the ones about connections and sessions to itself).
    pub fn on_msg(&mut self, from: PlayerId, msg: ClientMsg, now: u64, out: &mut Out) {
        let Some(mi) = self.members.iter().position(|m| m.id == from) else { return };
        let slot = self.members[mi].slot.map(usize::from).filter(|&s| self.racers.get(s).is_some_and(|r| r.here && r.player == from));
        let mut refuse = |why: Reason| out.push((from, ServerMsg::Refuse(why)));
        match msg {
            ClientMsg::SetCar(car) => {
                if !(1..=CAR_MAX).contains(&car) {
                    refuse(Reason::BadValue);
                } else if !self.allows(car) {
                    refuse(Reason::CarNotAllowed);
                } else if self.members[mi].ready || self.members[mi].slot.is_some() {
                    refuse(Reason::NotNow);
                } else if !self.members.iter().all(|m| m.fp.has_car(car)) {
                    // somebody's game could not show it
                    refuse(Reason::CarMissing);
                } else {
                    self.members[mi].car = car;
                    self.dirty = true;
                }
            }
            ClientMsg::SetReady(on) => {
                if self.phase != Phase::Lobby {
                    refuse(Reason::NotNow);
                } else {
                    self.members[mi].ready = on;
                    self.dirty = true;
                    self.check_start(now);
                }
            }
            ClientMsg::SetTrack(_) | ClientMsg::SetLaps(_) => {
                let ok = match msg {
                    ClientMsg::SetTrack(t) => (1..=TRACK_MAX).contains(&t),
                    ClientMsg::SetLaps(l) => (1..=LAPS_MAX).contains(&l),
                    _ => false,
                };
                if from != self.owner {
                    refuse(Reason::NotOwner);
                } else if self.phase != Phase::Lobby {
                    refuse(Reason::NotNow);
                } else if !ok {
                    refuse(Reason::BadValue);
                } else {
                    match msg {
                        ClientMsg::SetTrack(t) => self.track = t,
                        ClientMsg::SetLaps(l) => self.laps = l,
                        _ => {}
                    }
                    // nobody agreed to this race yet
                    self.members.iter_mut().for_each(|m| m.ready = false);
                    self.dirty = true;
                    self.check_start(now);
                }
            }
            ClientMsg::SetPassword(text) => {
                if from != self.owner {
                    refuse(Reason::NotOwner);
                } else {
                    let text = clean(&text, PASSWORD_CHARS);
                    let line = if text.is_empty() { "PASSWORD REMOVED" } else { "PASSWORD CHANGED" };
                    self.password = text;
                    // the browser's lock follows (`entry`); the line never carries the password
                    self.tell(line, out);
                }
            }
            ClientMsg::SetRecord(name) => {
                if from != self.owner {
                    refuse(Reason::NotOwner);
                } else if self.phase != Phase::Lobby {
                    refuse(Reason::NotNow);
                } else if !self.rec_cfg.on {
                    refuse(Reason::NoRecording);
                } else {
                    let name = name.map(|n| clean(&n, RECORD_NAME_CHARS));
                    let changed = name.is_some() != self.record.is_some();
                    self.record = name;
                    // everybody agrees to a recorded race again, as to a new track
                    self.members.iter_mut().for_each(|m| m.ready = false);
                    self.dirty = true;
                    self.check_start(now);
                    if changed {
                        self.tell(if self.record.is_some() { "RACE RECORDING ON" } else { "RACE RECORDING OFF" }, out);
                    }
                }
            }
            ClientMsg::SetExtraCars(on) => {
                if from != self.owner {
                    refuse(Reason::NotOwner);
                } else if self.phase != Phase::Lobby {
                    refuse(Reason::NotNow);
                } else if on != self.extra_cars {
                    self.extra_cars = on;
                    // nobody agreed to this room yet
                    self.members.iter_mut().for_each(|m| m.ready = false);
                    if !on {
                        for i in 0..self.members.len() {
                            if !self.allows(self.members[i].car) {
                                self.members[i].car = self.stand_in(&self.members[i]);
                            }
                        }
                    }
                    self.dirty = true;
                    self.check_start(now);
                }
            }
            ClientMsg::SetWeather(pick) => {
                if from != self.owner {
                    refuse(Reason::NotOwner);
                } else if self.phase != Phase::Lobby {
                    refuse(Reason::NotNow);
                } else if pick != self.weather {
                    self.weather = pick;
                    // nobody agreed to this room yet
                    self.members.iter_mut().for_each(|m| m.ready = false);
                    self.dirty = true;
                    self.check_start(now);
                }
            }
            ClientMsg::Chat(text) => {
                let text = clean(&text, CHAT_CHARS);
                if !text.is_empty() {
                    out.extend(self.members.iter().map(|m| (m.id, ServerMsg::Chat { from: Some(from), text: text.clone() })));
                }
            }
            // #788: shown in the room, and the server's silence limit is the load timeout from here on (`compile_wait_ms`)
            ClientMsg::Compiling => {
                if let (Phase::Loading, Some(s)) = (self.phase, slot) {
                    let r = &mut self.racers[s];
                    if !r.loaded && r.compiling_since.is_none() {
                        r.compiling_since = Some(now);
                        self.dirty = true;
                        self.log.push(format!("{} builds its shaders: it may go quiet, the loading barrier waits up to {} s for it", r.name, self.timing.load_timeout_ms / 1000));
                    }
                }
            }
            ClientMsg::Loaded => match (self.phase, slot) {
                (Phase::Loading, Some(s)) => {
                    self.racers[s].loaded = true;
                    if let Some(t) = self.racers[s].compiling_since {
                        self.log.push(format!("{} loaded after {:.1} s of shader building", self.racers[s].name, now.saturating_sub(t) as f64 / 1000.0));
                    }
                    // the room shows who has loaded (#552)
                    self.dirty = true;
                    self.after_racer_change(now, out);
                }
                // #554: a rejoined game has loaded the running race: every car's newest state goes to it once
                // (the ones that stand still or left send no new one)
                (Phase::Countdown | Phase::Racing | Phase::Finishing, Some(s)) if !self.racers[s].loaded => {
                    let seqs: Vec<u32> = self.racers.iter().map(|o| o.seq.wrapping_sub(1)).collect();
                    let r = &mut self.racers[s];
                    r.loaded = true;
                    r.sent.iter_mut().zip(seqs).for_each(|(sent, seq)| *sent = seq);
                }
                _ => {}
            },
            ClientMsg::Lap { lap, ms } => {
                if let (Phase::Racing | Phase::Finishing, Some(s)) = (self.phase, slot) {
                    let r = &mut self.racers[s];
                    if r.finished_ms.is_none() && lap == r.laps + 1 && lap <= self.laps {
                        if u64::from(ms.saturating_sub(r.last_lap_ms)) < self.timing.min_lap_ms {
                            self.log.push(format!("{} reported lap {lap} at {}, {} after the one before: not taken", r.name, clock_text(ms), clock_text(ms.saturating_sub(r.last_lap_ms))));
                        } else {
                            r.lap_done(lap, ms);
                            self.to_racers(ServerMsg::LapDone { slot: s as u8, lap, ms }, out);
                        }
                    }
                }
            }
            ClientMsg::Finished { ms } => {
                if let (Phase::Racing | Phase::Finishing, Some(s)) = (self.phase, slot) {
                    if self.racers[s].finished_ms.is_none() {
                        self.finished(s, ms, now, out);
                    }
                }
            }
            ClientMsg::State(body) => {
                if let (true, Some(s)) = (self.relaying(), slot) {
                    let st = StateBody::from_bytes(&body);
                    let r = &mut self.racers[s];
                    // only a newer one (datagrams overtake each other), and never one with NaN in it
                    if st.is_finite() && (r.state.is_none() || st.clock_ms > r.clock_ms) {
                        (r.state, r.clock_ms, r.lap, r.keys) = (Some(body), st.clock_ms, st.lap, st.keys);
                        r.seq = r.seq.wrapping_add(1);
                        if self.tape_rec.as_mut().is_some_and(|t| t.push(s, &body)) {
                            self.log.push(format!("the recording of race {} is full ({} MB): it ends here", self.started, self.rec_cfg.max_bytes >> 20));
                        }
                        // the lag: the server's race clock now, less the state's
                        if let Some(w) = self.watch.as_mut() {
                            w.state(s, &st, now as f64 - self.go_ms as f64 - st.clock_ms);
                        }
                    }
                }
            }
            _ => {}
        }
        self.flush_room(now, out);
    }

    /// The timers. `rng` draws the grid.
    pub fn tick(&mut self, now: u64, rng: &mut Rng, out: &mut Out) {
        match self.phase {
            Phase::Lobby => {
                if self.start_at.is_some_and(|at| now >= at) {
                    self.begin_loading(now, rng, out);
                }
            }
            Phase::Loading => {
                if now.saturating_sub(self.phase_since) >= self.timing.load_timeout_ms {
                    for s in 0..self.racers.len() {
                        if self.racers[s].here && !self.racers[s].loaded {
                            self.log.push(format!("{} did not load in time and sits the race out", self.racers[s].name));
                            // told as well: it is still loading
                            out.push((self.racers[s].player, ServerMsg::Out { slot: s as u8 }));
                            self.racer_out(s as u8, out);
                        }
                    }
                    self.after_racer_change(now, out);
                }
            }
            Phase::Countdown => {
                if now >= self.go_ms {
                    self.phase = Phase::Racing;
                    self.phase_since = now;
                    self.dirty = true;
                }
            }
            Phase::Racing => {
                if now.saturating_sub(self.go_ms) >= self.timing.race_timeout_ms {
                    self.log.push("nobody finished: the race is called off".into());
                    self.end_race(now, out);
                }
            }
            Phase::Finishing => {
                if self.finish_by.is_some_and(|t| now >= t) {
                    self.end_race(now, out);
                }
            }
        }
        if self.ping_dirty && now.saturating_sub(self.last_room_ms) >= PING_ROOM_MS {
            self.dirty = true;
        }
        self.watch_race();
        self.flush_room(now, out);
    }

    /// The telemetry's pair checks up to the states taken, with the room's ghost inputs; its lines into the log.
    fn watch_race(&mut self) {
        let Some(w) = self.watch.as_mut() else { return };
        for (slot, r) in self.racers.iter().enumerate() {
            let (away, ping) = self.members.iter().find(|m| m.id == r.player).map_or((true, 0), |m| (m.away, m.ping));
            w.room(slot, r.here, away, f32::from(ping));
        }
        w.advance();
        for line in w.book.drain() {
            self.log.push(format!("race {}: {line}", self.started));
        }
    }

    /// The newest state of every other car that a racer has not been sent yet, one `States` per racer.
    pub fn relay(&mut self, out: &mut Out) {
        if !self.relaying() {
            return;
        }
        for i in 0..self.racers.len() {
            // a rejoined game gets states once it has loaded the race again (#554)
            if !self.racers[i].here || !self.racers[i].loaded {
                continue;
            }
            let mut list = Vec::new();
            for j in 0..self.racers.len().min(MAX_PLAYERS) {
                let (seq, state) = (self.racers[j].seq, self.racers[j].state);
                if let (true, Some(body)) = (j != i && self.racers[i].sent[j] != seq, state) {
                    self.racers[i].sent[j] = seq;
                    list.push((j as u8, body));
                }
            }
            if !list.is_empty() {
                out.push((self.racers[i].player, ServerMsg::States(list)));
            }
        }
    }

    fn to_racers(&self, msg: ServerMsg, out: &mut Out) {
        out.extend(self.racers.iter().filter(|r| r.here).map(|r| (r.player, msg.clone())));
    }

    fn flush_room(&mut self, now: u64, out: &mut Out) {
        if self.dirty {
            let room = self.room();
            out.extend(self.members.iter().map(|m| (m.id, ServerMsg::Room(room.clone()))));
            (self.dirty, self.ping_dirty, self.last_room_ms) = (false, false, now);
        }
    }

    fn check_start(&mut self, now: u64) {
        if self.phase != Phase::Lobby {
            return;
        }
        let all = self.members.len() >= usize::from(self.min_players.max(1)) && self.members.iter().all(|m| m.ready && !m.away);
        match (all, self.start_at) {
            (true, None) => self.start_at = Some(now + self.timing.ready_delay_ms),
            (false, Some(_)) => self.start_at = None,
            _ => return,
        }
        self.dirty = true;
    }

    fn begin_loading(&mut self, now: u64, rng: &mut Rng, out: &mut Out) {
        let mut order: Vec<usize> = (0..self.members.len()).collect();
        for i in (1..order.len()).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        self.racers.clear();
        for (slot, &mi) in order.iter().enumerate() {
            let m = &mut self.members[mi];
            m.slot = Some(slot as u8);
            self.racers.push(Racer { player: m.id, name: m.name.clone(), colour: m.colour, car: m.car, loaded: false, compiling_since: None, here: true, laps: 0, best_lap_ms: 0, best_lap_start_ms: 0, last_lap_ms: 0, fp: m.fp, profile: m.profile.clone(), finished_ms: None, state: None, clock_ms: 0.0, seq: 0, lap: 0, keys: 0, sent: [0; MAX_PLAYERS] });
        }
        (self.phase, self.phase_since, self.start_at, self.finish_by, self.dirty) = (Phase::Loading, now, None, None, true);
        self.started += 1;
        let grid = self.racers.iter().map(|r| GridSlot { player: r.player, car: r.car }).collect();
        // #638: after the grid's draws, so a room with a fixed weather draws the grids it always did
        self.race_weather = self.weather.roll(self.track, rng);
        self.to_racers(ServerMsg::StartLoading { track: self.track, laps: self.laps, weather: self.race_weather, grid }, out);
        if self.weather == WeatherPick::Random {
            self.tell(&format!("RANDOM WEATHER: {}", self.race_weather.caps()), out);
        }
        // #835: with the upload on every race is recorded; only a named one (`/record`) is shared
        self.tape_public = self.record.is_some() && self.rec_cfg.on;
        self.tape_rec = (self.tape_public || self.upload).then_some(self.record.as_deref().unwrap_or("")).map(|name| {
            let cars = order.iter().map(|&mi| &self.members[mi]).map(|m| TapeCar { player: m.id, name: m.name.clone(), colour: m.colour, car: m.car, states: Vec::new() }).collect();
            TapeRec::new(self.started, self.track, self.laps, self.race_weather, name, cars, self.rec_cfg.max_bytes)
        });
        self.log.push(format!("race {}: track {}, {} laps, weather {}, {} cars; loading{}", self.started, self.track, self.laps, self.race_weather.name(), self.racers.len(), match (self.tape_rec.is_some(), self.tape_public) {
            (true, true) => ", recorded",
            (true, false) => ", recorded for the upload",
            _ => "",
        }));
        self.watch = self.telemetry.then(|| RaceWatch::new(&self.racers.iter().map(|r| r.name.clone()).collect::<Vec<_>>()));
    }

    fn begin_countdown(&mut self, now: u64, out: &mut Out) {
        self.go_ms = now + self.timing.start_lead_ms;
        (self.phase, self.phase_since, self.dirty) = (Phase::Countdown, now, true);
        self.to_racers(ServerMsg::StartAt { go_ms: self.go_ms }, out);
        self.log.push(format!("everybody has loaded: GO in {:.1} s", self.timing.start_lead_ms as f64 / 1000.0));
    }

    /// The car in `slot` has no driver any more.
    fn racer_out(&mut self, slot: u8, out: &mut Out) {
        let Some(r) = self.racers.get_mut(usize::from(slot)) else { return };
        r.here = false;
        if let Some(m) = self.members.iter_mut().find(|m| m.slot == Some(slot)) {
            m.slot = None;
        }
        self.dirty = true;
        self.to_racers(ServerMsg::Out { slot }, out);
    }

    /// A racer loaded, finished or went: is the barrier down, or the race over?
    fn after_racer_change(&mut self, now: u64, out: &mut Out) {
        let mut here = self.racers.iter().filter(|r| r.here);
        match self.phase {
            Phase::Lobby => {}
            Phase::Loading => {
                if here.clone().count() == 0 {
                    self.end_race(now, out);
                } else if here.all(|r| r.loaded) {
                    self.begin_countdown(now, out);
                }
            }
            Phase::Countdown | Phase::Racing | Phase::Finishing => {
                if here.all(|r| r.finished_ms.is_some()) {
                    self.end_race(now, out);
                }
            }
        }
    }

    fn finished(&mut self, slot: usize, ms: u32, now: u64, out: &mut Out) {
        // the game times itself; a time from the future or from long ago is not taken as it is, and one no car
        // could drive is not taken at all
        let clock = now.saturating_sub(self.go_ms);
        let (limit, floor) = (clock + FINISH_SLACK_MS, clock.saturating_sub(self.timing.late_ms));
        let ms = if u64::from(ms) > limit || u64::from(ms) < floor {
            let to = u64::from(ms).clamp(floor, limit) as u32;
            self.log.push(format!("{} reported a finish at {}, {} into the race: taken as {}", self.racers[slot].name, clock_text(ms), clock_text(clock as u32), clock_text(to)));
            to
        } else {
            ms
        };
        if u64::from(ms) < u64::from(self.laps) * self.timing.min_lap_ms {
            self.log.push(format!("{} reported a finish at {} over {} laps: not taken", self.racers[slot].name, clock_text(ms), self.laps));
            return;
        }
        let laps = self.laps;
        let r = &mut self.racers[slot];
        if r.laps < laps {
            // the last lap's own message may not have come first
            r.lap_done(laps, ms);
        }
        r.finished_ms = Some(ms);
        self.log.push(format!("{} finished in {}", r.name, clock_text(ms)));
        self.to_racers(ServerMsg::CarFinished { slot: slot as u8, ms }, out);
        if self.phase == Phase::Racing {
            (self.phase, self.phase_since, self.dirty) = (Phase::Finishing, now, true);
            self.finish_by = Some(now + self.timing.finish_timeout_ms);
        }
        self.after_racer_change(now, out);
    }

    fn end_race(&mut self, now: u64, out: &mut Out) {
        let mut rows: Vec<ResultRow> = self
            .racers
            .iter()
            .enumerate()
            .map(|(slot, r)| {
                let outcome = match (r.finished_ms, r.here) {
                    (Some(_), _) => Outcome::Finished,
                    (None, true) => Outcome::Running,
                    (None, false) => Outcome::Left,
                };
                ResultRow { slot: slot as u8, player: r.player, name: r.name.clone(), car: r.car, outcome, ms: r.finished_ms.unwrap_or(0), laps: r.laps, best_lap_ms: r.best_lap_ms }
            })
            .collect();
        // finishers by time; the others by how far their last state says they got
        let far = |row: &ResultRow| {
            let r = &self.racers[usize::from(row.slot)];
            std::cmp::Reverse((r.lap, r.keys))
        };
        rows.sort_by_key(|row| (row.outcome as u8, row.ms, far(row), row.slot));
        let order: Vec<String> = rows
            .iter()
            .map(|r| match r.outcome {
                Outcome::Finished => format!("{} {}", r.name, clock_text(r.ms)),
                Outcome::Running => format!("{} (not finished)", r.name),
                Outcome::Left => format!("{} (left)", r.name),
            })
            .collect();
        if let Some(mut w) = self.watch.take() {
            let summary = w.finish();
            self.log.extend(w.book.drain().into_iter().map(|line| format!("race {}: {line}", self.started)));
            self.log.push(format!("race {} telemetry: {summary}", self.started));
        }
        self.log.push(format!("race {} results: {}", self.started, order.join(", ")));
        // #816: the finishers with the game each raced with, for the records; whether a time counts is the server's call
        let finishers = rows
            .iter()
            .filter(|r| r.outcome == Outcome::Finished && r.ms > 0 && r.best_lap_ms > 0)
            .map(|r| Finisher { player: r.player, name: r.name.clone(), car: r.car, race_ms: r.ms, lap_ms: r.best_lap_ms, fp: self.members.iter().find(|m| m.id == r.player).map(|m| m.fp).unwrap_or_default() })
            .collect();
        self.results = Some(RaceResult { track: self.track, laps: self.laps, wet: self.race_weather != Weather::Dry, finishers });
        // #835: rows in the order of the results
        let report_rows = self.upload.then(|| {
            rows.iter()
                .map(|row| {
                    let r = &self.racers[usize::from(row.slot)];
                    let status = match row.outcome {
                        Outcome::Finished => upload::Status::Finished,
                        Outcome::Running => upload::Status::Dnf,
                        Outcome::Left => upload::Status::Left,
                    };
                    ReportRow { player: r.player, name: r.name.clone(), car: r.car, colour: r.colour, status, race_ms: row.ms, best_lap_ms: r.best_lap_ms, best_lap_start_ms: r.best_lap_start_ms, fp: r.fp, profile: r.profile.clone() }
                })
                .collect::<Vec<_>>()
        });
        self.to_racers(ServerMsg::Results(rows), out);
        // the recording: the session keeps it until the next recorded race ends; a race without a state has none
        let mut shared_tape = None;
        if let Some(tape) = self.tape_rec.take().map(TapeRec::finish).filter(|t| t.cars.iter().any(|c| !c.states.is_empty())) {
            let bytes: Arc<[u8]> = tape.encode().into();
            self.log.push(format!("race {} recorded: {} KB{}", tape.race, bytes.len().div_ceil(1024), if self.tape_public { "" } else { " (for the upload)" }));
            if self.tape_public {
                self.to_racers(ServerMsg::TapeReady { id: tape.race, bytes: bytes.len() as u32 }, out);
                self.finished = Some((tape.race, tape.name.clone(), bytes.clone()));
                self.last_tape = Some((tape.race, bytes.clone()));
            }
            shared_tape = Some(bytes);
        }
        if let Some(rows) = report_rows {
            self.report = Some(RaceReport { track: self.track, laps: self.laps, wet: self.race_weather != Weather::Dry, go_ms: self.go_ms, rows, tape: shared_tape });
        }
        self.racers.clear();
        for m in &mut self.members {
            (m.ready, m.slot) = (false, None);
        }
        (self.phase, self.phase_since, self.start_at, self.finish_by, self.dirty) = (Phase::Lobby, now, None, None, true);
        self.ended += 1;
    }
}

impl Racer {
    fn lap_done(&mut self, lap: u8, ms: u32) {
        let t = ms.saturating_sub(self.last_lap_ms);
        if self.best_lap_ms == 0 || t < self.best_lap_ms {
            // #835: the lap began where the last one ended
            (self.best_lap_ms, self.best_lap_start_ms) = (t, self.last_lap_ms);
        }
        (self.laps, self.last_lap_ms) = (lap, ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timing = Timing { ready_delay_ms: 5000, load_timeout_ms: 60_000, start_lead_ms: 13_000, finish_timeout_ms: 60_000, race_timeout_ms: 1_800_000, min_lap_ms: 0, late_ms: 35_000 };

    /// A session of players 1..=n (1 owns it), track 2, 3 laps.
    fn session(n: u16, min_players: u8) -> Session {
        let mut out = Out::new();
        let mut s = Session::new(9, "room".into(), String::new(), 2, 3, min_players, false, Member::new(1, "P1", [1, 2, 3], 1), T, 0, &mut out);
        assert_eq!(out, [(1u16, ServerMsg::Room(s.room()))]);
        for id in 2..=n {
            s.join(Member::new(id, &format!("P{id}"), [0; 3], id as u8), 0, &mut out);
        }
        s
    }

    fn msg(s: &mut Session, from: u16, m: ClientMsg, now: u64) -> Out {
        let mut out = Out::new();
        s.on_msg(from, m, now, &mut out);
        out
    }

    fn tick(s: &mut Session, now: u64) -> Out {
        let mut out = Out::new();
        s.tick(now, &mut Rng::new(1), &mut out);
        out
    }

    /// The messages for `player` that are not rooms.
    fn to(out: &Out, player: u16) -> Vec<ServerMsg> {
        out.iter().filter(|(p, m)| *p == player && !matches!(m, ServerMsg::Room(_))).map(|(_, m)| m.clone()).collect()
    }

    /// The first of them.
    fn first(out: &Out, player: u16) -> ServerMsg {
        to(out, player).remove(0)
    }

    fn slot_of(s: &Session, player: u16) -> u8 {
        s.racers.iter().position(|r| r.player == player).unwrap() as u8
    }

    /// Everybody ready at `now`, loading from `now + 5000`, loaded and counting down from `now + 6000`: GO at
    /// `now + 19_000`.
    fn to_the_race(s: &mut Session, now: u64) -> u64 {
        for id in s.members.iter().map(|m| m.id).collect::<Vec<_>>() {
            msg(s, id, ClientMsg::SetReady(true), now);
        }
        tick(s, now + 5000);
        assert_eq!(s.phase, Phase::Loading);
        for id in s.racers.iter().map(|r| r.player).collect::<Vec<_>>() {
            msg(s, id, ClientMsg::Loaded, now + 6000);
        }
        assert_eq!((s.phase, s.go_ms), (Phase::Countdown, now + 19_000));
        tick(s, now + 19_000);
        assert_eq!(s.phase, Phase::Racing);
        s.go_ms
    }

    fn state(clock_ms: f64, lap: u8, keys: u16) -> [u8; STATE_BYTES] {
        StateBody { clock_ms, block: [0; MDE_BYTES], vel: [0.0; 3], ang: [0.0; 3], respawns: 0, lap, keys, finished_ms: None }.to_bytes()
    }

    #[test]
    fn the_race_starts_by_itself_when_everybody_is_ready() {
        let mut s = session(3, 2);
        assert!(tick(&mut s, 100).is_empty() && s.start_at.is_none());
        msg(&mut s, 1, ClientMsg::SetReady(true), 1000);
        msg(&mut s, 2, ClientMsg::SetReady(true), 1000);
        assert_eq!(s.start_at, None);
        let out = msg(&mut s, 3, ClientMsg::SetReady(true), 2000);
        assert_eq!(s.start_at, Some(7000));
        // everybody is told, in the room
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|(_, m)| matches!(m, ServerMsg::Room(r) if r.start_at == Some(7000) && r.players.iter().all(|p| p.ready))));
        // one un-readies: off; ready again: the whole delay again
        msg(&mut s, 2, ClientMsg::SetReady(false), 3000);
        assert_eq!(s.start_at, None);
        assert!(tick(&mut s, 7000).is_empty());
        msg(&mut s, 2, ClientMsg::SetReady(true), 8000);
        assert_eq!(s.start_at, Some(13_000));
        assert!(tick(&mut s, 12_999).is_empty());
        let out = tick(&mut s, 13_000);
        assert_eq!((s.phase, s.start_at, s.started), (Phase::Loading, None, 1));
        let ServerMsg::StartLoading { track: 2, laps: 3, weather: Weather::Dry, grid } = first(&out, 1) else { panic!("{out:?}") };
        let mut ids: Vec<u16> = grid.iter().map(|g| g.player).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3]);
        assert!(grid.iter().all(|g| u16::from(g.car) == g.player), "each with the car they picked");
        assert_eq!(to(&out, 2), to(&out, 1));
        assert!(s.room().players.iter().all(|p| p.racing));
    }

    #[test]
    fn a_join_or_too_few_players_holds_the_start() {
        let mut s = session(1, 2);
        msg(&mut s, 1, ClientMsg::SetReady(true), 0);
        assert_eq!(s.start_at, None, "one player, two needed");
        let mut out = Out::new();
        s.join(Member::new(2, "P2", [0; 3], 2), 100, &mut out);
        msg(&mut s, 2, ClientMsg::SetReady(true), 200);
        assert_eq!(s.start_at, Some(5200));
        s.join(Member::new(3, "P3", [0; 3], 3), 300, &mut out);
        assert_eq!(s.start_at, None, "the new player is not ready");
        msg(&mut s, 3, ClientMsg::SetReady(true), 400);
        assert_eq!(s.start_at, Some(5400));
        // a leave gives the others the delay again; below the minimum it is off
        s.leave(3, 1000, &mut out);
        assert_eq!(s.start_at, Some(6000));
        s.leave(2, 1100, &mut out);
        assert_eq!(s.start_at, None);
        // a room for one starts alone
        let mut solo = session(1, 1);
        msg(&mut solo, 1, ClientMsg::SetReady(true), 0);
        assert_eq!(solo.start_at, Some(5000));
    }

    #[test]
    fn room_settings_have_their_rules() {
        let mut s = session(2, 2);
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetTrack(5), 0), 2), [ServerMsg::Refuse(Reason::NotOwner)]);
        assert_eq!(to(&msg(&mut s, 1, ClientMsg::SetTrack(9), 0), 1), [ServerMsg::Refuse(Reason::BadValue)]);
        assert_eq!(to(&msg(&mut s, 1, ClientMsg::SetLaps(0), 0), 1), [ServerMsg::Refuse(Reason::BadValue)]);
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetCar(15), 0), 2), [ServerMsg::Refuse(Reason::BadValue)]);
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetCar(0), 0), 2), [ServerMsg::Refuse(Reason::BadValue)]);
        // a ready player has to un-ready to change car
        msg(&mut s, 2, ClientMsg::SetReady(true), 0);
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetCar(7), 0), 2), [ServerMsg::Refuse(Reason::NotNow)]);
        msg(&mut s, 1, ClientMsg::SetReady(true), 0);
        assert!(s.start_at.is_some());
        // a new track or lap count: nobody has agreed to that race
        let out = msg(&mut s, 1, ClientMsg::SetTrack(8), 100);
        assert!(out.iter().all(|(_, m)| matches!(m, ServerMsg::Room(r) if r.track == 8 && r.start_at.is_none() && r.players.iter().all(|p| !p.ready))));
        assert_eq!((out.len(), s.start_at), (2, None));
        msg(&mut s, 1, ClientMsg::SetLaps(10), 100);
        msg(&mut s, 2, ClientMsg::SetCar(14), 100);
        assert_eq!((s.track, s.laps, s.members[1].car), (8, 10, 14));
        // chat goes to everybody, the sender too; an empty line to nobody
        let out = msg(&mut s, 2, ClientMsg::Chat("hi".into()), 100);
        assert_eq!(out, [1u16, 2].map(|p| (p, ServerMsg::Chat { from: Some(2), text: "hi".into() })));
        assert!(msg(&mut s, 2, ClientMsg::Chat(String::new()), 100).is_empty());
        // messages of somebody who is not in the room do nothing
        assert!(msg(&mut s, 77, ClientMsg::SetReady(true), 100).is_empty());
        let e = s.entry();
        assert_eq!((e.id, e.players, e.max_players, e.locked, e.phase), (9, 2, 8, false, Phase::Lobby));
    }

    /// #788: `Compiling` flags the racer in the room until its `Loaded`, and lengthens its silence limit to the load timeout
    /// only then; outside the loading barrier it does nothing.
    #[test]
    fn a_compiling_racer_is_flagged_until_it_has_loaded() {
        let mut s = session(2, 2);
        assert!(msg(&mut s, 1, ClientMsg::Compiling, 0).is_empty());
        for id in 1..=2 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        tick(&mut s, 5000);
        let flags = |out: &Out| match out.iter().find(|(p, _)| *p == 1).map(|(_, m)| m) {
            Some(ServerMsg::Room(r)) => r.players.iter().map(|p| (p.compiling(), p.loaded())).collect::<Vec<_>>(),
            _ => panic!("no room"),
        };
        assert_eq!(s.compile_wait_ms(2), None);
        assert_eq!(flags(&msg(&mut s, 2, ClientMsg::Compiling, 5100)), [(false, false), (true, false)]);
        assert_eq!((s.compile_wait_ms(1), s.compile_wait_ms(2)), (None, Some(60_000)));
        // a repeat changes nothing
        assert!(msg(&mut s, 2, ClientMsg::Compiling, 5200).is_empty());
        assert_eq!(flags(&msg(&mut s, 1, ClientMsg::Loaded, 6000)), [(false, true), (true, false)]);
        assert_eq!(s.phase, Phase::Loading);
        let out = msg(&mut s, 2, ClientMsg::Loaded, 50_000);
        assert_eq!((s.phase, s.compile_wait_ms(2)), (Phase::Countdown, None));
        assert!(out.iter().all(|(_, m)| !matches!(m, ServerMsg::Room(r) if r.players.iter().any(|p| p.compiling()))));
        assert!(s.log.iter().any(|l| l == "P2 loaded after 44.9 s of shader building"), "{:?}", s.log);
    }

    #[test]
    fn the_loading_barrier_waits_for_everybody() {
        let mut s = session(3, 2);
        for id in 1..=3 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        tick(&mut s, 5000);
        assert!(to(&msg(&mut s, 1, ClientMsg::Loaded, 6000), 1).is_empty());
        let out = msg(&mut s, 2, ClientMsg::Loaded, 7000);
        assert!(to(&out, 2).is_empty());
        assert_eq!(s.phase, Phase::Loading);
        // the room tells everybody who has loaded (#552)
        for id in 1..=3 {
            let Some(ServerMsg::Room(r)) = out.iter().find(|(p, _)| *p == id).map(|(_, m)| m.clone()) else { panic!("no room for {id}") };
            assert_eq!(r.players.iter().map(|p| p.loaded()).collect::<Vec<_>>(), [true, true, false]);
        }
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetReady(false), 7000), 2), [ServerMsg::Refuse(Reason::NotNow)]);
        let out = msg(&mut s, 3, ClientMsg::Loaded, 9000);
        assert_eq!((s.phase, s.go_ms), (Phase::Countdown, 22_000));
        for id in 1..=3 {
            assert_eq!(to(&out, id), [ServerMsg::StartAt { go_ms: 22_000 }]);
        }
        assert!(tick(&mut s, 21_999).is_empty());
        let out = tick(&mut s, 22_000);
        assert!(out.len() == 3 && out.iter().all(|(_, m)| matches!(m, ServerMsg::Room(r) if r.phase == Phase::Racing)));
    }

    #[test]
    fn a_game_that_does_not_load_sits_the_race_out() {
        let mut s = session(3, 2);
        for id in 1..=3 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        tick(&mut s, 5000);
        msg(&mut s, 1, ClientMsg::Loaded, 6000);
        msg(&mut s, 3, ClientMsg::Loaded, 6000);
        assert!(tick(&mut s, 64_999).is_empty());
        let slow = slot_of(&s, 2);
        let out = tick(&mut s, 65_000);
        assert_eq!(to(&out, 2), [ServerMsg::Out { slot: slow }], "the slow one is told");
        assert_eq!(to(&out, 1), [ServerMsg::Out { slot: slow }, ServerMsg::StartAt { go_ms: 78_000 }]);
        assert_eq!(s.phase, Phase::Countdown);
        let room = s.room();
        assert_eq!(room.players.iter().map(|p| p.racing).collect::<Vec<_>>(), [true, false, true]);
        // its late Loaded and its states change nothing
        assert!(msg(&mut s, 2, ClientMsg::Loaded, 66_000).is_empty());
        msg(&mut s, 2, ClientMsg::State(state(1.0, 0, 0)), 66_000);
        let mut out = Out::new();
        s.relay(&mut out);
        assert!(out.is_empty());
        // nobody loads at all: back to the lobby
        let mut s = session(2, 2);
        for id in 1..=2 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        tick(&mut s, 5000);
        tick(&mut s, 65_000);
        assert_eq!((s.phase, s.ended), (Phase::Lobby, 1));
        assert!(s.members.iter().all(|m| !m.ready && m.slot.is_none()));
    }

    #[test]
    fn states_go_to_the_other_cars_newest_only() {
        let mut s = session(3, 2);
        let go = to_the_race(&mut s, 0);
        let (a, b) = (slot_of(&s, 1), slot_of(&s, 2));
        msg(&mut s, 1, ClientMsg::State(state(100.0, 0, 5)), go + 100);
        msg(&mut s, 1, ClientMsg::State(state(133.0, 0, 6)), go + 133);
        msg(&mut s, 2, ClientMsg::State(state(120.0, 0, 4)), go + 120);
        let mut out = Out::new();
        s.relay(&mut out);
        assert_eq!(to(&out, 1), [ServerMsg::States(vec![(b, state(120.0, 0, 4))])]);
        assert_eq!(to(&out, 2), [ServerMsg::States(vec![(a, state(133.0, 0, 6))])]);
        let ServerMsg::States(list) = first(&out, 3) else { panic!() };
        assert_eq!(list.len(), 2);
        // nothing new: nothing sent
        out.clear();
        s.relay(&mut out);
        assert!(out.is_empty());
        // an overtaken (older) state and one with NaN in it are dropped
        msg(&mut s, 1, ClientMsg::State(state(110.0, 0, 5)), go + 140);
        msg(&mut s, 1, ClientMsg::State(state(f64::NAN, 0, 5)), go + 141);
        s.relay(&mut out);
        assert!(out.is_empty());
        assert_eq!((s.racers[usize::from(a)].lap, s.racers[usize::from(a)].keys), (0, 6));
        // no relay in the lobby
        let mut lobby = session(2, 2);
        msg(&mut lobby, 1, ClientMsg::State(state(1.0, 0, 0)), 0);
        lobby.relay(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn laps_finish_timeout_and_the_order_of_the_results() {
        let mut s = session(4, 2);
        let go = to_the_race(&mut s, 0);
        let slot = |s: &Session, p| slot_of(s, p);
        // player 3 leads and finishes; 1 is a lap down, 2 further back, 4 leaves on the way
        let out = msg(&mut s, 3, ClientMsg::Lap { lap: 1, ms: 60_000 }, go + 60_000);
        assert_eq!(to(&out, 1), [ServerMsg::LapDone { slot: slot(&s, 3), lap: 1, ms: 60_000 }]);
        assert_eq!(to(&out, 3), to(&out, 1), "the sender gets it too");
        // a lap twice, one skipped, one too many: ignored
        assert!(msg(&mut s, 3, ClientMsg::Lap { lap: 1, ms: 61_000 }, go + 61_000).is_empty());
        assert!(msg(&mut s, 3, ClientMsg::Lap { lap: 3, ms: 61_000 }, go + 61_000).is_empty());
        msg(&mut s, 3, ClientMsg::Lap { lap: 2, ms: 115_000 }, go + 115_000);
        msg(&mut s, 1, ClientMsg::Lap { lap: 1, ms: 70_000 }, go + 70_000);
        msg(&mut s, 1, ClientMsg::State(state(170_000.0, 2, 40)), go + 170_000);
        msg(&mut s, 2, ClientMsg::State(state(170_000.0, 1, 90)), go + 170_000);
        msg(&mut s, 4, ClientMsg::State(state(170_000.0, 2, 80)), go + 170_000);
        let gone = slot(&s, 4);
        let mut out = Out::new();
        s.leave(4, go + 171_000, &mut out);
        assert_eq!(to(&out, 1), [ServerMsg::Out { slot: gone }]);
        assert_eq!(s.phase, Phase::Racing);
        let out = msg(&mut s, 3, ClientMsg::Finished { ms: 172_000 }, go + 172_100);
        assert_eq!(to(&out, 2), [ServerMsg::CarFinished { slot: slot(&s, 3), ms: 172_000 }]);
        assert_eq!(s.phase, Phase::Finishing);
        assert!(msg(&mut s, 3, ClientMsg::Finished { ms: 1 }, go + 172_200).is_empty(), "only once");
        assert!(to(&tick(&mut s, go + 232_099), 1).is_empty());
        let out = tick(&mut s, go + 232_100);
        let ServerMsg::Results(rows) = first(&out, 1) else { panic!("{out:?}") };
        let got: Vec<_> = rows.iter().map(|r| (r.player, r.outcome, r.ms, r.laps, r.best_lap_ms)).collect();
        assert_eq!(got, [(3, Outcome::Finished, 172_000, 3, 55_000), (1, Outcome::Running, 0, 1, 70_000), (2, Outcome::Running, 0, 0, 0), (4, Outcome::Left, 0, 0, 0)]);
        assert_eq!(to(&out, 2), to(&out, 1));
        assert!(to(&out, 4).is_empty());
        // back in the lobby, nobody ready
        assert_eq!((s.phase, s.ended, s.racers.len()), (Phase::Lobby, 1, 0));
        assert!(s.room().players.iter().all(|p| !p.ready && !p.racing));
        assert!(s.log.iter().any(|l| l.contains("results: P3 2:52.000, P1 (not finished), P2 (not finished), P4 (left)")), "{:?}", s.log);
    }

    #[test]
    fn the_race_ends_when_the_last_car_is_in() {
        let mut s = session(3, 2);
        let go = to_the_race(&mut s, 0);
        msg(&mut s, 2, ClientMsg::Finished { ms: 90_000 }, go + 90_000);
        // 1 finishes with the same time as 2: the lower slot is ahead; 3 drops out, which ends it
        msg(&mut s, 1, ClientMsg::Finished { ms: 90_000 }, go + 90_500);
        assert_eq!(s.phase, Phase::Finishing);
        let mut out = Out::new();
        s.leave(3, go + 91_000, &mut out);
        let ServerMsg::Results(rows) = to(&out, 1).last().unwrap().clone() else { panic!("{out:?}") };
        let mut first_two = [slot_of_row(&rows, 1), slot_of_row(&rows, 2)];
        first_two.sort_unstable();
        assert_eq!([rows[0].slot, rows[1].slot], first_two);
        assert_eq!((rows[2].player, rows[2].outcome), (3, Outcome::Left));
        assert!(rows[..2].iter().all(|r| r.outcome == Outcome::Finished && r.laps == 3 && r.best_lap_ms == 90_000));
        assert_eq!(s.phase, Phase::Lobby);
        // a finish time from the future is cut to the server's race clock (plus the slack)
        let go = to_the_race(&mut s, 200_000);
        let out = msg(&mut s, 1, ClientMsg::Finished { ms: 500_000 }, go + 10_000);
        assert_eq!(to(&out, 2), [ServerMsg::CarFinished { slot: slot_of(&s, 1), ms: 12_000 }]);
        // a race nobody finishes is called off
        let mut s = session(2, 2);
        let go = to_the_race(&mut s, 0);
        assert!(to(&tick(&mut s, go + 1_799_999), 1).is_empty());
        let out = tick(&mut s, go + 1_800_000);
        assert!(matches!(&to(&out, 1)[0], ServerMsg::Results(rows) if rows.iter().all(|r| r.outcome == Outcome::Running)));
    }

    fn slot_of_row(rows: &[ResultRow], player: u16) -> u8 {
        rows.iter().find(|r| r.player == player).unwrap().slot
    }

    #[test]
    fn leaving_hands_the_room_on_and_late_joiners_wait() {
        let mut s = session(3, 2);
        let go = to_the_race(&mut s, 0);
        let mut out = Out::new();
        // a player who joins now waits: in the room, not in the race, no states
        s.join(Member::new(4, "P4", [0; 3], 4), go + 1000, &mut out);
        assert!(matches!(&out.last().unwrap().1, ServerMsg::Room(r) if r.players.len() == 4 && !r.players[3].racing && r.phase == Phase::Racing));
        msg(&mut s, 1, ClientMsg::State(state(1000.0, 0, 1)), go + 1000);
        out.clear();
        s.relay(&mut out);
        assert!(to(&out, 4).is_empty() && !to(&out, 2).is_empty());
        assert_eq!(to(&msg(&mut s, 4, ClientMsg::SetReady(true), go + 1000), 4), [ServerMsg::Refuse(Reason::NotNow)]);
        assert!(msg(&mut s, 4, ClientMsg::Finished { ms: 5 }, go + 1000).is_empty());
        // the owner leaves: the longest-present player has the room
        out.clear();
        s.leave(1, go + 2000, &mut out);
        assert_eq!(s.owner, 2);
        assert!(matches!(&out.last().unwrap().1, ServerMsg::Room(r) if r.owner == 2 && r.players.len() == 3));
        // the racers go: the race is over, and the one who waited is alone in the lobby
        s.leave(2, go + 3000, &mut out);
        s.leave(3, go + 3000, &mut out);
        assert_eq!((s.phase, s.owner, s.members.len(), s.ended), (Phase::Lobby, 4, 1, 1));
        s.leave(4, go + 4000, &mut out);
        assert!(s.is_empty());
        // an admin closes a room: everybody is told
        let mut s = session(2, 2);
        out.clear();
        s.close(Reason::SessionClosed, &mut out);
        assert_eq!(out, [(1u16, ServerMsg::Left(Reason::SessionClosed)), (2, ServerMsg::Left(Reason::SessionClosed))]);
        assert!(s.is_empty());
    }

    #[test]
    fn pings_refresh_the_room_now_and_then() {
        let mut s = session(2, 2);
        s.set_ping(2, 40);
        assert!(tick(&mut s, 1999).is_empty());
        let out = tick(&mut s, 2000);
        assert!(out.len() == 2 && matches!(&out[0].1, ServerMsg::Room(r) if r.players[1].ping == 40));
        s.set_ping(2, 40);
        assert!(tick(&mut s, 9000).is_empty(), "no change, no room");
    }

    #[test]
    fn the_start_waits_for_an_away_player_and_a_race_keeps_its_car() {
        let mut s = session(2, 2);
        msg(&mut s, 1, ClientMsg::SetReady(true), 1000);
        msg(&mut s, 2, ClientMsg::SetReady(true), 1000);
        assert_eq!(s.start_at, Some(6000));
        let mut out = Out::new();
        s.set_away(2, true, 2000, &mut out);
        assert_eq!(s.start_at, None);
        assert!(out.len() == 2 && matches!(&out[0].1, ServerMsg::Room(r) if r.players[1].away() && r.players[1].ready && !r.players[0].away()), "{out:?}");
        assert!(tick(&mut s, 6000).is_empty(), "no race without the player");
        out.clear();
        s.set_away(2, true, 2500, &mut out);
        s.set_away(7, true, 2500, &mut out);
        assert!(out.is_empty(), "no change, no room");
        s.set_away(2, false, 9000, &mut out);
        assert_eq!(s.start_at, Some(14_000), "the full delay again");
        // in a race the seat is held: no `Out`, and the laps of the gap count when they come
        let go = to_the_race(&mut s, 9000);
        out.clear();
        s.set_away(2, true, go + 1000, &mut out);
        assert!(to(&out, 1).is_empty() && s.racers.iter().all(|r| r.here));
        s.set_away(2, false, go + 20_000, &mut out);
        let out = msg(&mut s, 2, ClientMsg::Lap { lap: 1, ms: 15_000 }, go + 20_000);
        assert_eq!(to(&out, 1), [ServerMsg::LapDone { slot: slot_of(&s, 2), lap: 1, ms: 15_000 }]);
    }

    /// #554: a racer in a running race that has not finished can take its seat back with its token; the game hears
    /// the race as it stands and gets states again once it has loaded.
    #[test]
    fn a_racer_takes_its_seat_back_with_its_token() {
        let mut s = session(3, 2);
        // #638: a wet room: the rejoin gets the race's weather
        msg(&mut s, 1, ClientMsg::SetWeather(WeatherPick::Light), 0);
        (s.members[1].token, s.members[2].token) = (77, 78);
        assert!(!s.parkable(2), "a lobby seat is not held");
        assert_eq!((s.seat_of(77), s.seat_of(78), s.seat_of(0), s.seat_of(5)), (Some(2), Some(3), None, None));
        let go = to_the_race(&mut s, 0);
        let (a, b, c) = (slot_of(&s, 1), slot_of(&s, 2), slot_of(&s, 3));
        msg(&mut s, 1, ClientMsg::State(state(1000.0, 1, 5)), go + 1000);
        msg(&mut s, 2, ClientMsg::State(state(1000.0, 1, 7)), go + 1000);
        msg(&mut s, 2, ClientMsg::Lap { lap: 1, ms: 9000 }, go + 9000);
        msg(&mut s, 3, ClientMsg::Finished { ms: 9000 * 3 }, go + 27_000);
        let mut out = Out::new();
        s.relay(&mut out);
        assert!(s.parkable(2) && !s.parkable(3), "a finished racer has nothing to come back to");
        // P3 finished: no rejoin; P2's game comes back with its token (the server found it)
        let mut out = Out::new();
        assert_eq!(s.rejoin(3, 90, Fingerprint::default(), go + 30_000, &mut out), Err(Reason::NoSeat));
        assert!(out.is_empty());
        s.set_away(2, true, go + 20_000, &mut out);
        out.clear();
        assert_eq!(s.rejoin(2, 91, Fingerprint::default(), go + 30_000, &mut out), Ok(()));
        assert_eq!(s.members[1].token, 91);
        assert_eq!(s.seat_of(77), None, "a token works once");
        assert!(matches!(&out[0], (2, ServerMsg::Seat { token: 91 })));
        assert!(out.iter().any(|(p, m)| *p == 1 && matches!(m, ServerMsg::Room(r) if !r.players[1].away())), "the room sees it back");
        let ServerMsg::Resync { player, track, laps, weather, go_ms, cars, own } = to(&out, 2).pop().unwrap() else { panic!("{out:?}") };
        assert_eq!((player, track, laps, weather, go_ms, own), (2, 2, 3, Weather::Light, Some(go), Some(state(1000.0, 1, 7))));
        assert_eq!(cars.len(), 3);
        let (me, them) = (&cars[usize::from(b)], &cars[usize::from(c)]);
        assert_eq!((me.player, me.name.as_str(), me.here, me.laps, me.last_lap_ms, me.best_lap_ms, me.finished_ms), (2, "P2", true, 1, 9000, 9000, None));
        assert_eq!((them.player, them.laps, them.finished_ms), (3, 3, Some(27_000)));
        // nothing goes to it until it has loaded the race again; then every car's newest state once
        out.clear();
        s.relay(&mut out);
        assert!(to(&out, 2).is_empty());
        msg(&mut s, 2, ClientMsg::Loaded, go + 35_000);
        s.relay(&mut out);
        let ServerMsg::States(list) = first(&out, 2) else { panic!("{out:?}") };
        assert_eq!(list, [(a, state(1000.0, 1, 5))]);
        // and its laps go on from where they were
        let out = msg(&mut s, 2, ClientMsg::Lap { lap: 2, ms: 40_000 }, go + 40_000);
        assert_eq!(to(&out, 1), [ServerMsg::LapDone { slot: b, lap: 2, ms: 40_000 }]);
        // a game whose data the room does not take, as at a join
        s.strict = true;
        s.fp_ref = fp(1, 1, 1, true);
        let mut out = Out::new();
        assert_eq!(s.rejoin(2, 92, fp(2, 1, 1, true), go + 41_000, &mut out), Err(Reason::DataDiffers));
        assert_eq!(s.members[1].token, 91);
    }

    /// #554: a game that comes back while the race is still loading loads it as usual: the barrier waits for it.
    #[test]
    fn a_rejoin_during_the_loading_waits_at_the_barrier() {
        let mut s = session(2, 2);
        s.members[1].token = 5;
        for id in 1..=2 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        tick(&mut s, 5000);
        msg(&mut s, 1, ClientMsg::Loaded, 6000);
        assert_eq!(s.phase, Phase::Loading);
        let mut out = Out::new();
        assert_eq!(s.rejoin(2, 6, Fingerprint::default(), 7000, &mut out), Ok(()));
        let ServerMsg::Resync { go_ms, own, .. } = to(&out, 2).pop().unwrap() else { panic!() };
        assert_eq!((go_ms, own), (None, None));
        let out = msg(&mut s, 2, ClientMsg::Loaded, 9000);
        assert_eq!(to(&out, 2), [ServerMsg::StartAt { go_ms: 22_000 }]);
    }

    /// A game with this tuning, track 2 and car 5, with or without the patch 3.0 cars.
    fn fp(tune: u32, track2: u32, car5: u32, patch_cars: bool) -> Fingerprint {
        let mut f = Fingerprint { tune, tracks: [7; 8], cars: [9; 14] };
        (f.tracks[1], f.cars[4]) = (track2, car5);
        if !patch_cars {
            f.cars[10..].fill(0);
        }
        f
    }

    #[test]
    fn differing_games_are_flagged_or_refused_and_a_car_must_be_everybodys() {
        let mut out = Out::new();
        let owner = Member::new(1, "P1", [0; 3], 1).with_fp(fp(1, 7, 9, true));
        let mut s = Session::new(9, "room".into(), String::new(), 2, 3, 2, false, owner, T, 0, &mut out);
        let flags = |s: &Session| s.room().players.iter().map(|p| p.flags).collect::<Vec<_>>();
        let join = |s: &mut Session, id: u16, car: u8, f: Fingerprint| {
            let m = Member::new(id, "P", [0; 3], car).with_fp(f);
            assert_eq!(s.refuses(&m), None);
            s.join(m, 0, &mut Out::new());
        };
        // the same game; other tuning; another track 2; another car 5, driven; nothing reported
        join(&mut s, 2, 1, fp(1, 7, 9, true));
        join(&mut s, 3, 1, fp(2, 7, 9, true));
        join(&mut s, 4, 1, fp(1, 8, 9, true));
        join(&mut s, 5, 5, fp(1, 7, 3, true));
        join(&mut s, 6, 5, Fingerprint::default());
        assert_eq!(flags(&s), [0, 0, RoomPlayer::TUNE, RoomPlayer::DATA, RoomPlayer::DATA, 0]);
        // the flags follow the room's track and the player's car
        msg(&mut s, 1, ClientMsg::SetTrack(3), 0);
        msg(&mut s, 5, ClientMsg::SetCar(6), 0);
        assert_eq!(flags(&s), [0, 0, RoomPlayer::TUNE, 0, 0, 0]);
        // a game without the patch 3.0 cars: nobody picks one while it is in the room, and it cannot enter a room
        // where one is driven
        let plain = Member::new(7, "P7", [0; 3], 2).with_fp(fp(1, 7, 9, false));
        assert_eq!(s.refuses(&plain), None);
        s.join(plain.clone(), 0, &mut Out::new());
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetCar(12), 0), 2), [ServerMsg::Refuse(Reason::CarMissing)]);
        assert_eq!(to(&msg(&mut s, 7, ClientMsg::SetCar(12), 0), 7), [ServerMsg::Refuse(Reason::CarMissing)]);
        // #787: the room says so, and a joiner who asks for one gets the stand-in
        let room = s.room();
        assert!((1..=10).all(|c| room.can_pick(c)) && (11..=14).all(|c| !room.can_pick(c)) && !room.can_pick(0) && !room.can_pick(15));
        assert_eq!(s.fit_car(Member { car: 12, ..Member::new(8, "P8", [0; 3], 12).with_fp(fp(1, 7, 9, true)) }).car, 1);
        assert!(to(&msg(&mut s, 2, ClientMsg::SetCar(10), 0), 2).is_empty());
        s.leave(7, 0, &mut Out::new());
        assert!(s.room().can_pick(12) && s.room().cars == ALL_CARS);
        assert!(to(&msg(&mut s, 2, ClientMsg::SetCar(12), 0), 2).is_empty());
        assert_eq!(s.refuses(&plain), Some(Reason::CarMissing));
        assert_eq!(s.refuses(&Member { car: 12, ..plain.clone() }), Some(Reason::CarMissing), "its own pick, too");
        let mut out = Out::new();
        s.tell("P7 could not join", &mut out);
        assert!(out.len() == 6 && out.iter().all(|(_, m)| matches!(m, ServerMsg::Chat { from: None, .. })));
        // a strict session takes only the reference's game (fewer cars is the same game)
        let owner = Member::new(1, "P1", [0; 3], 1).with_fp(fp(1, 7, 9, true));
        let s = Session::new(9, "room".into(), String::new(), 2, 3, 2, true, owner, T, 0, &mut out);
        assert!(s.room().strict);
        let m = |f: Fingerprint| Member::new(2, "P2", [0; 3], 1).with_fp(f);
        assert_eq!(s.refuses(&m(fp(1, 7, 9, true))), None);
        assert_eq!(s.refuses(&m(fp(1, 7, 9, false))), None);
        for f in [fp(2, 7, 9, true), fp(1, 8, 9, true), fp(1, 7, 3, true), Fingerprint::default()] {
            assert_eq!(s.refuses(&m(f)), Some(Reason::DataDiffers));
        }
    }

    #[test]
    fn times_no_car_could_drive_are_not_taken() {
        let mut out = Out::new();
        let timing = Timing { min_lap_ms: 5000, ..T };
        let mut s = Session::new(9, "room".into(), String::new(), 2, 3, 2, false, Member::new(1, "P1", [0; 3], 1), timing, 0, &mut out);
        s.join(Member::new(2, "P2", [0; 3], 2), 0, &mut out);
        s.join(Member::new(3, "P3", [0; 3], 3), 0, &mut out);
        let go = to_the_race(&mut s, 0);
        // a lap in four seconds, a race of three laps in ten
        assert!(msg(&mut s, 1, ClientMsg::Lap { lap: 1, ms: 4000 }, go + 4000).is_empty());
        assert!(msg(&mut s, 1, ClientMsg::Finished { ms: 10_000 }, go + 10_000).is_empty());
        assert_eq!((s.phase, s.racers[usize::from(slot_of(&s, 1))].finished_ms), (Phase::Racing, None));
        assert!(!msg(&mut s, 1, ClientMsg::Lap { lap: 1, ms: 20_000 }, go + 20_000).is_empty());
        // a finish claimed for long ago is moved up to what the seat hold explains; one from the future is cut
        let out = msg(&mut s, 2, ClientMsg::Finished { ms: 20_000 }, go + 100_000);
        assert_eq!(to(&out, 3), [ServerMsg::CarFinished { slot: slot_of(&s, 2), ms: 65_000 }]);
        let out = msg(&mut s, 3, ClientMsg::Finished { ms: 500_000 }, go + 101_000);
        assert_eq!(to(&out, 3), [ServerMsg::CarFinished { slot: slot_of(&s, 3), ms: 103_000 }]);
        let count = |what: &str| s.log.iter().filter(|l| l.contains(what)).count();
        assert_eq!((count("not taken"), count("taken as")), (2, 2), "{:?}", s.log);
    }
    /// Every racer's states at 30 Hz from `from` to `to` (race clock, ms) at GO + clock, then each finishes in its
    /// order: the race ends. What the session said at the end.
    fn drive_and_finish(s: &mut Session, go: u64, from: f64, to: f64) -> Out {
        let ids: Vec<u16> = s.racers.iter().map(|r| r.player).collect();
        let mut clock = from;
        while clock <= to {
            for &id in &ids {
                msg(s, id, ClientMsg::State(state(clock, 0, 0)), go.saturating_add_signed(clock as i64));
            }
            clock += 33.3;
        }
        let mut out = Out::new();
        for (i, &id) in ids.iter().enumerate() {
            let ms = to as u32 + i as u32;
            out.extend(msg(s, id, ClientMsg::Finished { ms }, go + u64::from(ms)));
        }
        out
    }

    #[test]
    fn the_owner_switches_recording_and_everybody_agrees_again() {
        let mut s = session(3, 2);
        let on = ServerMsg::Chat { from: None, text: "RACE RECORDING ON".into() };
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetRecord(Some("x".into())), 0), 2), [ServerMsg::Refuse(Reason::NotOwner)]);
        for id in 1..=3 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        assert!(s.start_at.is_some());
        let out = msg(&mut s, 1, ClientMsg::SetRecord(Some("  Night\trun  ".into())), 100);
        // everybody is told, un-ready, and the room says the name
        for id in 1..=3 {
            assert_eq!(to(&out, id), std::slice::from_ref(&on));
        }
        assert!(out.iter().any(|(_, m)| matches!(m, ServerMsg::Room(r) if r.record.as_deref() == Some("Nightrun") && r.start_at.is_none() && r.players.iter().all(|p| !p.ready))));
        // a new name is no news; off is
        assert!(to(&msg(&mut s, 1, ClientMsg::SetRecord(Some(String::new())), 200), 2).is_empty());
        assert_eq!(s.record.as_deref(), Some(""));
        assert_eq!(to(&msg(&mut s, 1, ClientMsg::SetRecord(None), 300), 3), [ServerMsg::Chat { from: None, text: "RACE RECORDING OFF".into() }]);
        assert_eq!(s.room().record, None);
        // not during a race
        msg(&mut s, 1, ClientMsg::SetRecord(Some("a".into())), 400);
        to_the_race(&mut s, 1000);
        assert_eq!(to(&msg(&mut s, 1, ClientMsg::SetRecord(None), 30_000), 1), [ServerMsg::Refuse(Reason::NotNow)]);
        // a server that does not record
        let mut off = session(2, 2);
        off.rec_cfg.on = false;
        assert_eq!(to(&msg(&mut off, 1, ClientMsg::SetRecord(Some("a".into())), 0), 1), [ServerMsg::Refuse(Reason::NoRecording)]);
        assert_eq!(off.record, None);
    }

    #[test]
    fn a_recorded_race_becomes_the_sessions_tape() {
        use crate::tape::{Tape, FROM_MS, TAPE_GAP_MS};
        let mut s = session(3, 2);
        s.members[1].colour = [200, 100, 50];
        msg(&mut s, 1, ClientMsg::SetRecord(Some("night".into())), 0);
        let go = to_the_race(&mut s, 1000);
        // from the start of the fly-by: the tape keeps from the "3" on
        let out = drive_and_finish(&mut s, go, -12_900.0, 9000.0);
        assert_eq!(s.phase, Phase::Lobby);
        let (id, bytes) = s.last_tape.clone().expect("a tape");
        assert_eq!(id, 1);
        for p in 1..=3 {
            let said = to(&out, p);
            // the results first, then the recording
            let at = said.iter().position(|m| matches!(m, ServerMsg::Results(_))).unwrap();
            assert_eq!(said[at + 1..], [ServerMsg::TapeReady { id: 1, bytes: bytes.len() as u32 }], "P{p}");
        }
        let t = Tape::decode(&bytes).unwrap();
        assert_eq!((t.race, t.track, t.laps, t.name.as_str(), t.cars.len()), (1, 2, 3, "night", 3));
        for c in &t.cars {
            let m = s.members.iter().find(|m| m.id == c.player).unwrap();
            assert_eq!((c.name.as_str(), c.colour, c.car), (m.name.as_str(), m.colour, m.car));
            let clocks: Vec<f64> = c.states.iter().map(|b| StateBody::from_bytes(b).clock_ms).collect();
            assert!(clocks[0] >= FROM_MS && clocks[0] < FROM_MS + 40.0 && *clocks.last().unwrap() > 8900.0, "{:?}", (clocks[0], clocks.last()));
            assert!(clocks.windows(2).all(|w| w[1] - w[0] >= TAPE_GAP_MS));
            assert!((220..=235).contains(&clocks.len()), "{} states in 15 s at 30 Hz, every second one", clocks.len());
        }
        assert!(s.log.iter().any(|l| l.contains("loading, recorded")) && s.log.iter().any(|l| l.starts_with("race 1 recorded: ")), "{:?}", s.log);
        // the room stays recorded; the next race's tape takes the place of this one
        assert_eq!(s.room().record.as_deref(), Some("night"));
        let go = to_the_race(&mut s, 100_000);
        drive_and_finish(&mut s, go, 0.0, 6000.0);
        assert_eq!(s.last_tape.as_ref().map(|t| t.0), Some(2));
        // switched off, a race leaves the last tape alone and says nothing of one
        msg(&mut s, 1, ClientMsg::SetRecord(None), 200_000);
        let go = to_the_race(&mut s, 200_000);
        let out = drive_and_finish(&mut s, go, 0.0, 6000.0);
        assert!(!out.iter().any(|(_, m)| matches!(m, ServerMsg::TapeReady { .. })));
        assert_eq!(s.last_tape.as_ref().map(|t| t.0), Some(2));
        // closing the session drops it
        s.close(Reason::SessionClosed, &mut Out::new());
        assert!(s.last_tape.is_none());
    }

    /// #835: with the upload on every race is recorded and reported, in the order of the results, each row with its
    /// game and the best lap's start; the recording stays the server's (nothing for the room, the archive or a
    /// download); with it off there is no report.
    #[test]
    fn an_upload_race_is_reported_and_its_recording_stays_private() {
        use crate::tape::Tape;
        let fp = |n: u32| Fingerprint { tune: n, ..Fingerprint::default() };
        let race = |upload: bool| {
            let mut s = session(3, 2);
            s.upload = upload;
            for (i, m) in s.members.iter_mut().enumerate() {
                m.fp = fp(i as u32 + 1);
            }
            let go = to_the_race(&mut s, 0);
            for clock in (0..9000).step_by(34) {
                for id in 1..=3 {
                    msg(&mut s, id, ClientMsg::State(state(f64::from(clock), 0, 0)), go + u64::from(clock as u32));
                }
            }
            msg(&mut s, 1, ClientMsg::Lap { lap: 1, ms: 3000 }, go + 3000);
            msg(&mut s, 2, ClientMsg::Lap { lap: 1, ms: 4000 }, go + 4000);
            msg(&mut s, 1, ClientMsg::Lap { lap: 2, ms: 5500 }, go + 5500);
            msg(&mut s, 1, ClientMsg::Finished { ms: 9000 }, go + 9000);
            // 3 never reported a lap: its finish makes them all one (a best lap from the start)
            msg(&mut s, 3, ClientMsg::Finished { ms: 9500 }, go + 9500);
            let mut out = Out::new();
            s.leave(2, go + 9600, &mut out);
            (s, out)
        };
        let (s, out) = race(true);
        assert_eq!(s.phase, Phase::Lobby);
        let report = s.report.as_ref().expect("a report");
        assert_eq!((report.track, report.laps, report.wet, report.go_ms), (2, 3, false, 19_000));
        let got: Vec<_> = report.rows.iter().map(|r| (r.player, r.status, r.race_ms, r.best_lap_ms, r.best_lap_start_ms, r.fp.tune)).collect();
        assert_eq!(
            got,
            [(1, upload::Status::Finished, 9000, 2500, 3000, 1), (3, upload::Status::Finished, 9500, 9500, 0, 3), (2, upload::Status::Left, 0, 4000, 0, 2)],
            "a player who left keeps the game it raced with"
        );
        // the recording is in the report and in nothing else
        let t = Tape::decode(report.tape.as_ref().expect("a recording")).unwrap();
        assert_eq!((t.race, t.name.as_str(), t.cars.len()), (1, "", 3));
        assert!(s.last_tape.is_none() && s.finished.is_none() && s.room().record.is_none());
        assert!(!out.iter().any(|(_, m)| matches!(m, ServerMsg::TapeReady { .. })));
        assert!(s.log.iter().any(|l| l.contains("loading, recorded for the upload")) && s.log.iter().any(|l| l.starts_with("race 1 recorded: ") && l.ends_with("(for the upload)")), "{:?}", s.log);
        // off: no report, no recording
        let (s, _) = race(false);
        assert!(s.report.is_none() && s.last_tape.is_none());
        // a named recording (`/record`) is shared as before and also in the report
        let mut s = session(2, 2);
        s.upload = true;
        msg(&mut s, 1, ClientMsg::SetRecord(Some("night".into())), 0);
        let go = to_the_race(&mut s, 1000);
        let out = drive_and_finish(&mut s, go, 0.0, 3000.0);
        assert!(out.iter().any(|(_, m)| matches!(m, ServerMsg::TapeReady { .. })) && s.last_tape.is_some() && s.finished.is_some());
        assert_eq!(s.report.as_ref().and_then(|r| r.tape.clone()).map(|t| t.len()), s.last_tape.as_ref().map(|t| t.1.len()));
    }

    /// #835 phase 2: a player's profile reaches its report row: the one it had at loading, replaced by a newer one sent
    /// during the race (the controller), kept when the player leaves; a player that sent none has none.
    #[test]
    fn a_profile_reaches_the_report_rows() {
        let profile = |controller, manual| Profile { team: "ABC".into(), manual, controller, paint: [[1, 2, 3], [4, 5, 6], [7, 8, 9]] };
        let mut s = session(3, 2);
        s.upload = true;
        // 1 had said it in the lobby, 2 says it late, 3 never
        s.set_profile(1, profile(Controller::Keyboard, false));
        let go = to_the_race(&mut s, 0);
        assert_eq!(s.racers.iter().find(|r| r.player == 1).and_then(|r| r.profile.clone()), Some(profile(Controller::Keyboard, false)));
        s.set_profile(1, profile(Controller::Pad, false));
        s.set_profile(2, profile(Controller::Wheel, true));
        for clock in (0..4000).step_by(34) {
            for id in 1..=3 {
                msg(&mut s, id, ClientMsg::State(state(f64::from(clock), 0, 0)), go + u64::from(clock as u32));
            }
        }
        msg(&mut s, 1, ClientMsg::Finished { ms: 3000 }, go + 3000);
        let mut out = Out::new();
        s.leave(2, go + 3100, &mut out);
        msg(&mut s, 3, ClientMsg::Finished { ms: 3500 }, go + 3500);
        let report = s.report.as_ref().expect("a report");
        let got: Vec<_> = report.rows.iter().map(|r| (r.player, r.profile.clone())).collect();
        assert_eq!(got, [(1, Some(profile(Controller::Pad, false))), (3, None), (2, Some(profile(Controller::Wheel, true)))]);
        // the member keeps it for the next race
        assert_eq!(s.members.iter().find(|m| m.id == 1).and_then(|m| m.profile.clone()), Some(profile(Controller::Pad, false)));
    }

    #[test]
    fn a_recording_stops_at_its_size_and_the_race_goes_on() {
        let mut s = session(2, 2);
        s.rec_cfg.max_bytes = 20_000;
        msg(&mut s, 1, ClientMsg::SetRecord(Some(String::new())), 0);
        let go = to_the_race(&mut s, 1000);
        drive_and_finish(&mut s, go, 0.0, 60_000.0);
        let (_, bytes) = s.last_tape.clone().expect("what fitted");
        assert!(bytes.len() <= 20_000 && bytes.len() > 19_000, "{}", bytes.len());
        assert_eq!(s.log.iter().filter(|l| l.contains("is full")).count(), 1, "{:?}", s.log);
        // the race itself ended as usual
        assert_eq!((s.phase, s.ended), (Phase::Lobby, 1));
    }

    /// #705: the owner switches the patch 3.0 cars off in the lobby; a car in one of them is replaced, a pick is refused.
    /// Each room page says the change (#732), so the server adds no line of its own.
    #[test]
    fn the_owner_keeps_the_extra_cars_out_of_the_session() {
        let mut s = session(3, 2);
        let car = |s: &Session, id: u16| s.members.iter().find(|m| m.id == id).unwrap().car;
        assert!(s.extra_cars && s.room().extra_cars);
        // everybody ready, one in car 13: the owner's switch un-readies all and moves it
        msg(&mut s, 1, ClientMsg::SetCar(12), 0);
        msg(&mut s, 3, ClientMsg::SetCar(13), 0);
        assert_eq!((car(&s, 1), car(&s, 3)), (12, 13));
        for id in 1..=3 {
            msg(&mut s, id, ClientMsg::SetReady(true), 0);
        }
        assert!(s.start_at.is_some());
        // not the owner, not in a race
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetExtraCars(false), 0), 2), [ServerMsg::Refuse(Reason::NotOwner)]);
        assert!(s.extra_cars);
        let out = msg(&mut s, 1, ClientMsg::SetExtraCars(false), 0);
        assert!(!s.extra_cars && !s.room().extra_cars);
        assert!(s.room().can_pick(10) && !s.room().can_pick(11) && !s.room().can_pick(14), "#787: the mask follows the switch");
        assert_eq!((car(&s, 1), car(&s, 2), car(&s, 3)), (1, 2, 1));
        assert!(s.members.iter().all(|m| !m.ready) && s.start_at.is_none());
        assert!(!out.iter().any(|(_, m)| matches!(m, ServerMsg::Chat { .. })), "{out:?}");
        // a pick of one is refused, an ordinary car is not
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetCar(11), 0), 2), [ServerMsg::Refuse(Reason::CarNotAllowed)]);
        assert!(to(&msg(&mut s, 2, ClientMsg::SetCar(10), 0), 2).is_empty());
        // the same value again changes nothing; back on, the cars can be picked
        assert!(to(&msg(&mut s, 1, ClientMsg::SetExtraCars(false), 0), 2).is_empty());
        msg(&mut s, 1, ClientMsg::SetExtraCars(true), 0);
        assert!(to(&msg(&mut s, 2, ClientMsg::SetCar(11), 0), 2).is_empty());
        assert_eq!(car(&s, 2), 11);
        // an owner who inherited the role can switch; a race that is on cannot be changed
        msg(&mut s, 1, ClientMsg::SetExtraCars(false), 0);
        s.leave(1, 0, &mut Out::new());
        assert_eq!(s.owner, 2);
        msg(&mut s, 2, ClientMsg::SetExtraCars(true), 0);
        assert!(s.extra_cars);
        to_the_race(&mut s, 0);
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetExtraCars(false), 20_000), 2), [ServerMsg::Refuse(Reason::NotNow)]);
    }

    /// #705: the stand-in is the lowest car that is allowed and that every game has.
    #[test]
    fn a_stand_in_car_is_one_everybody_has() {
        let mut out = Out::new();
        let mut owner_fp = Fingerprint { tune: 1, tracks: [7; 8], cars: [9; 14] };
        owner_fp.cars[0] = 0;
        let owner = Member::new(1, "P1", [0; 3], 5).with_fp(owner_fp);
        let mut s = Session::new(9, "room".into(), String::new(), 2, 3, 2, false, owner, T, 0, &mut out);
        s.extra_cars = false;
        let guest = Member::new(2, "P2", [0; 3], 14).with_fp(Fingerprint { tune: 1, tracks: [7; 8], cars: [9; 14] });
        assert!(!s.allows(14) && s.allows(10));
        assert_eq!(s.fit_car(guest.clone()).car, 2, "the owner lacks car 1");
        assert_eq!(s.fit_car(Member { car: 3, ..guest }).car, 3, "an allowed car stays");
    }

    /// A state at `clock_ms` with the car at x = `x`.
    fn placed(clock_ms: f64, x: f32) -> [u8; STATE_BYTES] {
        let mut block = [0u8; MDE_BYTES];
        block[18..22].copy_from_slice(&x.to_le_bytes());
        StateBody { clock_ms, block, vel: [0.0; 3], ang: [0.0; 3], respawns: 0, lap: 1, keys: 0, finished_ms: None }.to_bytes()
    }

    /// #715: the race's telemetry lines come into the log while it runs, its summary before the results; off = none.
    #[test]
    fn the_race_is_watched_and_summed_up() {
        for on in [true, false] {
            let mut s = session(2, 2);
            s.telemetry = on;
            let go = to_the_race(&mut s, 0);
            // both on the same spot until P1 jumps 50 m away at 1.32 s
            for k in 0..64u64 {
                let c = k * 33;
                msg(&mut s, 1, ClientMsg::State(placed(c as f64, if k >= 40 { 50.0 } else { 0.0 })), go + c + 40);
                msg(&mut s, 2, ClientMsg::State(placed(c as f64, 0.0)), go + c + 40);
                tick(&mut s, go + c + 40);
            }
            msg(&mut s, 1, ClientMsg::Finished { ms: 2200 }, go + 2200);
            msg(&mut s, 2, ClientMsg::Finished { ms: 2300 }, go + 2300);
            assert_eq!(s.phase, Phase::Lobby);
            let log = s.log.join("\n");
            let results = log.find("race 1 results").unwrap();
            if on {
                assert!(log.contains("race 1: P1 jumped 50.0 m at 0:01.320 without a respawn"), "{log}");
                assert!(log.contains(" inside each other for 1.3 s from 0:00.000 (") && log.contains("race 1: P"), "{log}");
                let sum = log.find("race 1 telemetry: 1 overlap, 0 one-sided hits, 1 teleport, 0 speeds, 0 falls; longest silence P").expect(&log);
                assert!(sum < results && log[sum..].contains("ms; state lag median 45 ms, worst P"), "{log}");
            } else {
                assert!(!log.contains("telemetry") && !log.contains("jumped") && !log.contains("inside"), "{log}");
            }
        }
    }

    /// #638: the owner picks the weather in the lobby (everybody un-readies; each room page says the change, as a new
    /// track's, so the server adds no line of its own); the race's weather goes
    /// to every racer with the grid; a Random room rolls it there and says what it rolled, a fixed one draws nothing new.
    #[test]
    fn the_owner_picks_the_weather_and_every_racer_gets_the_same() {
        let mut s = session(3, 2);
        assert_eq!((s.weather, s.room().weather), (WeatherPick::Dry, WeatherPick::Dry));
        assert_eq!(to(&msg(&mut s, 2, ClientMsg::SetWeather(WeatherPick::Heavy), 0), 2), [ServerMsg::Refuse(Reason::NotOwner)]);
        msg(&mut s, 2, ClientMsg::SetReady(true), 0);
        let out = msg(&mut s, 1, ClientMsg::SetWeather(WeatherPick::Heavy), 100);
        assert!(out.iter().any(|(_, m)| matches!(m, ServerMsg::Room(r) if r.weather == WeatherPick::Heavy && r.players.iter().all(|p| !p.ready))));
        assert!(!out.iter().any(|(_, m)| matches!(m, ServerMsg::Chat { .. })), "{out:?}");
        // the same pick again changes nothing
        assert!(msg(&mut s, 1, ClientMsg::SetWeather(WeatherPick::Heavy), 200).is_empty());
        for p in 1..=3 {
            msg(&mut s, p, ClientMsg::SetReady(true), 300);
        }
        let out = tick(&mut s, 5300);
        assert_eq!(s.phase, Phase::Loading);
        for p in 1..=3 {
            assert!(matches!(first(&out, p), ServerMsg::StartLoading { weather: Weather::Heavy, .. }), "{out:?}");
        }
        assert_eq!(to(&msg(&mut s, 1, ClientMsg::SetWeather(WeatherPick::Dry), 5400), 1), [ServerMsg::Refuse(Reason::NotNow)]);
        // a fixed pick draws the grid a Dry room draws; Random draws after it, the same weather to all, and says it
        let grid = |w: WeatherPick, seed: u64| {
            let mut s = session(3, 2);
            msg(&mut s, 1, ClientMsg::SetWeather(w), 0);
            for p in 1..=3 {
                msg(&mut s, p, ClientMsg::SetReady(true), 0);
            }
            let mut out = Out::new();
            s.tick(5000, &mut Rng::new(seed), &mut out);
            let starts: Vec<ServerMsg> = (1..=3).map(|p| first(&out, p)).collect();
            let told = out.iter().filter_map(|(p, m)| match m {
                ServerMsg::Chat { from: None, text } if *p == 2 => Some(text.clone()),
                _ => None,
            });
            (starts, told.collect::<Vec<_>>(), s.race_weather)
        };
        let (dry, told, _) = grid(WeatherPick::Dry, 5);
        assert!(told.is_empty());
        let (light, _, _) = grid(WeatherPick::Light, 5);
        let strip = |v: &[ServerMsg]| v.iter().map(|m| if let ServerMsg::StartLoading { grid, .. } = m { grid.clone() } else { panic!("{m:?}") }).collect::<Vec<_>>();
        assert_eq!(strip(&light), strip(&dry));
        let mut seen = [false; 3];
        for seed in 0..64 {
            let (starts, told, w) = grid(WeatherPick::Random, seed);
            assert_eq!(strip(&starts), strip(&grid(WeatherPick::Dry, seed).0), "the grid is drawn first");
            assert!(starts.iter().all(|m| matches!(m, ServerMsg::StartLoading { weather, .. } if *weather == w)));
            assert_eq!(told, [format!("RANDOM WEATHER: {}", w.caps())]);
            seen[w as usize] = true;
        }
        assert_eq!(seen, [true; 3], "64 Random rooms on track 2 roll every weather");
    }
}
