//! The multiplayer protocol's messages (#7, our design; nothing of the original's DirectPlay protocol is reused).
//!
//! A message is one tag byte and its fields, little-endian, hand-written (`wire`). `decode` checks every length,
//! code and list size and never panics; value ranges (a track number, a lap count) are the server's to refuse.
//! Which channel a message travels on is `reliable()`: car states and pings are unreliable, everything else is
//! reliable and ordered (`transport::Endpoint`).
//!
//! The car state is `StateBody`: 70 bytes of a fixed layout. The game fills it from `motor-sim`'s `NetSample`
//! (the 30-byte block is `mde::CarState::write`); the server relays it as bytes and reads only the clock and the
//! progress fields.

/// The weather codes the messages carry (protocol 10, #638).
pub use crate::weather::{Weather, WeatherPick};
use crate::wire::{Bad, Reader, Res, Writer};

/// Protocol number: a change that an older build cannot read raises it. Checked in the first datagram.
/// 5: the player's horn in `Hello` and `RoomPlayer` (#560). 6: race recording (#412): `SetRecord`, `GetTape`, `TapeReady`,
/// `TapePart`, `TapeGone`, `Room::record`, `Welcome::record`. 7: rejoin after a game restart (#554): `Seat`, `Rejoin`,
/// `Resync`, `Reason::NoSeat`. 8: the weekly challenge (#578): `Hello::key`, `Reason::NameTaken`, `NoAttempts`, `DailyOff`;
/// the weekly room `DAILY_ID`: `StartRun`, `EndRun`, `DailyTable`, `DailySummary`, `DailyRoster`, `DailySeats`, `RunOver`,
/// `RoomPlayer::tier`; the best-lap ghosts (#578 phase 4): `DailyGhosts`, `States` up to `STATES_MAX` (slots `LEADER_SLOT`,
/// `MY_BEST_SLOT`). 9: the session's extra cars (#705): `CreateSession::extra_cars`, `SetExtraCars`, `Room::extra_cars`,
/// `Reason::CarNotAllowed`. 10: the weather (#638, `weather`): `CreateSession::weather`, `SetWeather`, `Room::weather`,
/// `StartLoading::weather`, `Resync::weather`, and the weekly challenge's `DailyCard::weather`. 11: shader compiles at the
/// loading barrier (#788): `Compiling`, `RoomPlayer::COMPILING`. 12: the cars a room can drive (#787): `Room::cars`. 13: the player's profile for the race report (#835): `ClientMsg::Profile`.
pub const PROTO: u8 = 13;
/// The server's default UDP port (the port of the original's patch 1.3 UDP play; design choice, not compatible).
pub const DEFAULT_PORT: u16 = 16000;

pub const MAX_PLAYERS: usize = 8;
/// The game's `NAME_MAX` (front.rs).
pub const NAME_CHARS: usize = 15;
/// A horn's `Name` in Sounds/CarHorns/*.chf ("Name in menu <15 chars"), ASCII only (`horn_name`): 8 of them fit in a `Room`.
pub const HORN_CHARS: usize = 15;
/// The game's team tag (`TEAM_MAX` in front.rs).
pub const TEAM_CHARS: usize = 4;

/// A horn's name as it goes on the wire: its ASCII characters, at most `HORN_CHARS`. The game compares the
/// names of its own horns through this too.
pub fn horn_name(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(HORN_CHARS).collect()
}

fn read_horn(r: &mut Reader) -> Res<String> {
    let s = r.str(HORN_CHARS)?;
    if s.is_ascii() { Ok(s) } else { Err(Bad) }
}
pub const SESSION_NAME_CHARS: usize = 24;
pub const PASSWORD_CHARS: usize = 16;
pub const CHAT_CHARS: usize = 120;
pub const VERSION_CHARS: usize = 40;
pub const SERVER_NAME_CHARS: usize = 32;
/// Sessions in one `Sessions` message (8 of the longest names still fit a message); a longer list comes as several,
/// the last one flagged.
pub const SESSIONS_PER_MSG: usize = 8;
pub const TRACK_MAX: u8 = 8;
/// Cars 11-14 exist only in installs with the patch 3.0 cars: `Fingerprint::cars` says which a game has.
pub const CAR_MAX: u8 = 14;
/// The 1998 install's cars; 11..=`CAR_MAX` are the patch 3.0 cars a session can switch off (#705).
pub const BASE_CAR_MAX: u8 = 10;

/// `Room::cars` with every car `1..=CAR_MAX`.
pub const ALL_CARS: u16 = (1 << CAR_MAX) - 1;

/// Car `n` is one of the patch 3.0 cars (11-14), the ones a session's `extra_cars` switch covers.
pub fn is_extra_car(n: u8) -> bool {
    n > BASE_CAR_MAX && n <= CAR_MAX
}
pub const LAPS_MAX: u8 = 99;
/// The name the owner gives a recorded race (`/record NAME`, the original's demo name): offered as the file name.
pub const RECORD_NAME_CHARS: usize = 15;
/// Bytes of a recording (`tape`) in one `TapePart`: one part fills most of a datagram.
pub const TAPE_CHUNK: usize = 960;

/// The `.MDE` car block (`motor_data::mde::CAR_BYTES`).
pub const MDE_BYTES: usize = 30;
pub const STATE_BYTES: usize = 70;

/// The player key (#578): 16 random bytes the game keeps in `player.key` beside settings.cfg (`client::player_key`) and
/// sends in `Hello`, so a server knows the player across visits. The server keeps only a hash of it (`daily::store`).
pub const KEY_BYTES: usize = 16;
pub type PlayerKey = [u8; KEY_BYTES];
/// No key: a test client, a bot, a game that could not make its file. Such a player cannot enter the weekly room.
pub const NO_KEY: PlayerKey = [0; KEY_BYTES];

/// `Fingerprint::tune` of a game whose physics tuning is the default: `tune_hash` of no changed tunables, the 64-bit
/// FNV-1a offset basis folded to 32 bits (`fold` in motor-sim/src/fingerprint.rs; motor-sim's `fingerprint_tune` test
/// checks the two agree). The weekly challenge counts a time as official only with this tuning (#578).
pub const DEFAULT_TUNE: u32 = 0x4fd0_bfc1;

pub type PlayerId = u16;
pub type SessionId = u16;
/// `Chat.from` of a line the server itself says.
const FROM_SERVER: u16 = u16::MAX;
const NOT_FINISHED: u32 = u32::MAX;
const NO_START: u64 = u64::MAX;
/// A missing time, rank, gap or day in the weekly room's messages.
const NONE_U32: u32 = u32::MAX;

/// The weekly room (#578): its id in the session list and in `JoinSession`. A server's own sessions start at 1.
pub const DAILY_ID: SessionId = 0;
/// What the session list calls it.
pub const DAILY_NAME: &str = "WEEKLY CHALLENGE";
/// Members in one `DailyRoster`; a longer roster comes as several, the last one flagged.
pub const ROSTER_PER_MSG: usize = 12;
/// Rows on one page of a `DailyTable` (`daily::standings::PAGE_ROWS`).
pub const TABLE_ROWS: usize = 10;
/// Attempts in one run at most (its laps are one more, at most `LAPS_MAX`).
pub const RUN_ATTEMPTS_MAX: usize = LAPS_MAX as usize - 1;
/// Reputation tiers (`daily::reputation::Tier`: Rookie, Club, Pro, Ace, Legend); a tier goes on the wire as its number.
pub const TIERS: u8 = 5;
/// Ghost cars of a weekly run (#578 phase 4): LEADER and MY BEST, fed from the server's best-lap tapes on slots after the
/// 8 seats. Only the run's own player gets them.
pub const GHOSTS: usize = 2;
pub const LEADER_SLOT: u8 = MAX_PLAYERS as u8;
pub const MY_BEST_SLOT: u8 = LEADER_SLOT + 1;
/// Cars in one `States` at most: the other 7 seats, the ghosts and room to spare (a race's 8 slots).
pub const STATES_MAX: usize = MAX_PLAYERS + GHOSTS;

/// One car's state as its owner sends it (`motor-sim`'s `NetSample`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StateBody {
    /// the owner's race clock: ms since GO, negative before it
    pub clock_ms: f64,
    /// pose, springs, steering, wheel spin, rpm, gear, tyre effects, sparks, flags: the `.MDE` block
    pub block: [u8; MDE_BYTES],
    /// world frame, m/s and rad/s
    pub vel: [f32; 3],
    pub ang: [f32; 3],
    /// the owner's respawn counter, wrapped to a byte: only a change matters
    pub respawns: u8,
    pub lap: u8,
    /// keys passed in order on this lap
    pub keys: u16,
    pub finished_ms: Option<u32>,
}

impl StateBody {
    pub fn to_bytes(&self) -> [u8; STATE_BYTES] {
        let mut w = Writer::new();
        w.u64(self.clock_ms.to_bits()).bytes(&self.block);
        for v in self.vel.iter().chain(&self.ang) {
            w.u32(v.to_bits());
        }
        w.u8(self.respawns).u8(self.lap).u16(self.keys).u32(self.finished_ms.unwrap_or(NOT_FINISHED));
        let mut out = [0u8; STATE_BYTES];
        out.copy_from_slice(&w.buf);
        out
    }

    /// Any 70 bytes are a state; see `is_finite`.
    pub fn from_bytes(b: &[u8; STATE_BYTES]) -> StateBody {
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let f = |o: usize| f32::from_bits(u32_at(o));
        let mut block = [0u8; MDE_BYTES];
        block.copy_from_slice(&b[8..8 + MDE_BYTES]);
        let mut clock = [0u8; 8];
        clock.copy_from_slice(&b[..8]);
        let finished = u32_at(66);
        StateBody {
            clock_ms: f64::from_bits(u64::from_le_bytes(clock)),
            block,
            vel: [f(38), f(42), f(46)],
            ang: [f(50), f(54), f(58)],
            respawns: b[62],
            lap: b[63],
            keys: u16::from_le_bytes([b[64], b[65]]),
            finished_ms: (finished != NOT_FINISHED).then_some(finished),
        }
    }

    /// No NaN or infinity in the clock, the velocities or the block's position (its last three f32): the server
    /// drops a state that fails this, so a game never gets one from the relay.
    pub fn is_finite(&self) -> bool {
        let pos = |i: usize| f32::from_le_bytes([self.block[18 + 4 * i], self.block[19 + 4 * i], self.block[20 + 4 * i], self.block[21 + 4 * i]]);
        self.clock_ms.is_finite() && self.vel.iter().chain(&self.ang).all(|v| v.is_finite()) && (0..3).all(|i| pos(i).is_finite())
    }
}

/// What a game races with, as hashes it computes itself (#7 phase 6): the server compares them between the
/// players of a session. Self-reported, so a diagnosis for honest players and no protection against a cheat.
/// All zero = the game did not report one (a test client, a bot without game data).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fingerprint {
    /// the physics tuning values that differ from their defaults (never 0 when reported)
    pub tune: u32,
    /// the files of tracks 1..=8
    pub tracks: [u32; TRACK_MAX as usize],
    /// the files of cars 1..=14; 0 = the install does not have that car
    pub cars: [u32; CAR_MAX as usize],
}

impl Fingerprint {
    pub const BYTES: usize = 4 * (1 + TRACK_MAX as usize + CAR_MAX as usize);

    pub fn reported(&self) -> bool {
        *self != Fingerprint::default()
    }

    /// The hash of track `n` (1-based); 0 for a number out of range.
    pub fn track(&self, n: u8) -> u32 {
        usize::from(n).checked_sub(1).and_then(|i| self.tracks.get(i)).copied().unwrap_or(0)
    }

    pub fn car(&self, n: u8) -> u32 {
        usize::from(n).checked_sub(1).and_then(|i| self.cars.get(i)).copied().unwrap_or(0)
    }

    /// The game can show car `n`. One that reported nothing is taken at its word.
    pub fn has_car(&self, n: u8) -> bool {
        !self.reported() || self.car(n) != 0
    }

    /// Track `track` and car `car` are the same files here and there (a car one side lacks is no difference).
    pub fn same_files(&self, other: &Fingerprint, track: u8, car: u8) -> bool {
        let same = |a: u32, b: u32| a == 0 || b == 0 || a == b;
        same(self.track(track), other.track(track)) && same(self.car(car), other.car(car))
    }

    /// Tuning, every track and every car both have are the same: what a strict session asks for.
    pub fn same_as(&self, other: &Fingerprint) -> bool {
        self.tune == other.tune && self.tracks == other.tracks && self.cars.iter().zip(&other.cars).all(|(a, b)| *a == 0 || *b == 0 || a == b)
    }

    fn write(&self, w: &mut Writer) {
        w.u32(self.tune);
        for v in self.tracks.iter().chain(&self.cars) {
            w.u32(*v);
        }
    }

    fn read(r: &mut Reader) -> Res<Fingerprint> {
        let mut fp = Fingerprint { tune: r.u32()?, ..Fingerprint::default() };
        for v in fp.tracks.iter_mut().chain(&mut fp.cars) {
            *v = r.u32()?;
        }
        Ok(fp)
    }
}

/// Why something was refused or ended. One list for the `Reject` and `Bye` datagrams and the `Refuse` and `Left`
/// messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Reason {
    /// the protocol number differs (`PROTO`)
    Proto = 1,
    /// the game version differs (`motor_version::DISPLAY`)
    Version,
    BadName,
    ServerFull,
    Banned,
    Kicked,
    /// no such session
    NotFound,
    WrongPassword,
    SessionFull,
    TooManySessions,
    NotOwner,
    /// a track, car, lap count or name out of range
    BadValue,
    /// not possible in this state (ready during a race, a second session, ...)
    NotNow,
    SessionClosed,
    /// nothing heard from the other side
    Timeout,
    /// the player left on their own
    Left,
    ServerClosed,
    /// a message that does not decode, or one out of place
    Protocol,
    /// more datagrams, messages or chat lines than the server takes (`limit`)
    TooFast,
    /// a strict session: the game's data or physics tuning is not the session's (`Fingerprint`)
    DataDiffers,
    /// a car that not every player of the session has
    CarMissing,
    /// the server does not record races (its `Record Off`, protocol 6)
    NoRecording,
    /// `Rejoin`: no seat is held for that token in that session (protocol 7, #554)
    NoSeat,
    /// the weekly room (protocol 8, #578): another player's key holds this name
    NameTaken,
    /// the weekly room: no attempts left today
    NoAttempts,
    /// the server has no weekly room (its `Daily Off`), or the game sent no key
    DailyOff,
    /// a car the session does not allow: its extra cars (patch 3.0, 11-14) are off (protocol 9, #705)
    CarNotAllowed,
}

impl Reason {
    pub fn from_u8(v: u8) -> Option<Reason> {
        use Reason::*;
        [Proto, Version, BadName, ServerFull, Banned, Kicked, NotFound, WrongPassword, SessionFull, TooManySessions, NotOwner, BadValue, NotNow, SessionClosed, Timeout, Left, ServerClosed, Protocol, TooFast, DataDiffers, CarMissing, NoRecording, NoSeat, NameTaken, NoAttempts, DailyOff, CarNotAllowed]
            .into_iter()
            .find(|r| *r as u8 == v)
    }

    /// Plain English for logs and, until the lobby has its own texts, for the player.
    pub fn text(self) -> &'static str {
        match self {
            Reason::Proto => "the server speaks a different protocol version",
            Reason::Version => "the server runs a different game version",
            Reason::BadName => "the player name is not usable",
            Reason::ServerFull => "the server is full",
            Reason::Banned => "banned from this server",
            Reason::Kicked => "kicked",
            Reason::NotFound => "no such session",
            Reason::WrongPassword => "wrong password",
            Reason::SessionFull => "the session is full",
            Reason::TooManySessions => "the server has no room for another session",
            Reason::NotOwner => "only the session owner can do that",
            Reason::BadValue => "a value is out of range",
            Reason::NotNow => "not possible right now",
            Reason::SessionClosed => "the session was closed",
            Reason::Timeout => "connection timed out",
            Reason::Left => "left",
            Reason::ServerClosed => "the server shut down",
            Reason::Protocol => "protocol error",
            Reason::TooFast => "sending too fast",
            Reason::DataDiffers => "the game data or physics tuning differs from the session's",
            Reason::CarMissing => "not every player of the session has that car",
            Reason::NoRecording => "this server does not record races",
            Reason::NoSeat => "no seat is held in that race any more",
            Reason::NameTaken => "another player has this name in the weekly challenge",
            Reason::NoAttempts => "no attempts left today",
            Reason::DailyOff => "this server has no weekly challenge",
            Reason::CarNotAllowed => "this session does not allow the extra cars",
        }
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

/// Where a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Lobby = 0,
    /// every racer loads the track; the server waits for all of them
    Loading,
    /// the start time is set; fly-by and countdown run on every game
    Countdown,
    Racing,
    /// someone has finished; the rest have the finish timeout
    Finishing,
}

impl Phase {
    fn from_u8(v: u8) -> Res<Phase> {
        Ok(match v {
            0 => Phase::Lobby,
            1 => Phase::Loading,
            2 => Phase::Countdown,
            3 => Phase::Racing,
            4 => Phase::Finishing,
            _ => return Err(Bad),
        })
    }

    /// A race is on (from the loading barrier to the results).
    pub fn in_race(self) -> bool {
        self != Phase::Lobby
    }
}

/// One line of the session browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEntry {
    pub id: SessionId,
    pub name: String,
    pub track: u8,
    pub laps: u8,
    pub players: u8,
    pub max_players: u8,
    /// needs a password
    pub locked: bool,
    pub phase: Phase,
}

impl SessionEntry {
    /// id, the name's length and its bytes at 4 per character, six one-byte fields
    pub const MAX_BYTES: usize = 2 + 2 + 4 * SESSION_NAME_CHARS + 6;

    /// The encoding of a `Sessions` line (also in a LAN reply, `lan.rs`): at most `MAX_BYTES`.
    pub fn write(&self, w: &mut Writer) {
        w.u16(self.id).str(&self.name, SESSION_NAME_CHARS).u8(self.track).u8(self.laps).u8(self.players).u8(self.max_players).bool(self.locked).u8(self.phase as u8);
    }

    pub fn read(r: &mut Reader) -> Res<SessionEntry> {
        Ok(SessionEntry { id: r.u16()?, name: r.str(SESSION_NAME_CHARS)?, track: r.u8()?, laps: r.u8()?, players: r.u8()?, max_players: r.u8()?, locked: r.bool()?, phase: Phase::from_u8(r.u8()?)? })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPlayer {
    pub id: PlayerId,
    pub name: String,
    pub car: u8,
    pub colour: [u8; 3],
    pub ready: bool,
    /// on the grid of the running race (a player who joined during it waits)
    pub racing: bool,
    pub ping: u16,
    /// `AWAY`, `DATA`, `TUNE`, `LOADED`, `COMPILING`
    pub flags: u8,
    /// the horn the player picked (its `Name`; empty = none said), played when the car honks (#560)
    pub horn: String,
    /// the player's reputation tier in the weekly challenge (#578, below `TIERS`; 0 = Rookie, also without a key)
    pub tier: u8,
}

impl Room {
    /// Car `n` may be picked here (#787): the session allows it and every game in the room has it.
    pub fn can_pick(&self, n: u8) -> bool {
        (1..=CAR_MAX).contains(&n) && self.cars >> (n - 1) & 1 == 1
    }
}

impl RoomPlayer {
    /// the server has not heard from this player for a few seconds (its seat is held, `ServerConfig::seat_ms`)
    pub const AWAY: u8 = 1;
    /// the room's track or the player's car is not the same files as the session's reference
    pub const DATA: u8 = 2;
    /// the player's physics tuning is not the reference's
    pub const TUNE: u8 = 4;
    /// the player's game has loaded the race and waits at the loading barrier (protocol 4, #552)
    pub const LOADED: u8 = 8;
    /// the player's game builds its shaders at the loading barrier and may not be heard from meanwhile (protocol 11, #788)
    pub const COMPILING: u8 = 16;

    pub fn away(&self) -> bool {
        self.flags & RoomPlayer::AWAY != 0
    }

    pub fn loaded(&self) -> bool {
        self.flags & RoomPlayer::LOADED != 0
    }

    pub fn compiling(&self) -> bool {
        self.flags & RoomPlayer::COMPILING != 0
    }
}

/// A race room, sent whole on every change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: SessionId,
    pub name: String,
    pub track: u8,
    pub laps: u8,
    pub min_players: u8,
    pub owner: PlayerId,
    pub phase: Phase,
    /// server time at which loading starts: set while everybody is ready
    pub start_at: Option<u64>,
    /// only games whose `Fingerprint` is the session's may join
    pub strict: bool,
    /// the patch 3.0 cars (11-14) may be picked (protocol 9, #705)
    pub extra_cars: bool,
    /// the cars that may be picked here (protocol 12, #787): bit `n - 1` = car `n`, set while the session allows it and
    /// every game in the room has it; the games hide the others
    pub cars: u16,
    /// the races' weather (protocol 10, #638): a Random room's is rolled at each loading (`StartLoading::weather`)
    pub weather: WeatherPick,
    /// in the order they joined
    pub players: Vec<RoomPlayer>,
    /// the next race is recorded (protocol 6, #412): the name the owner gave it (may be empty); `None` = not recorded
    pub record: Option<String>,
}

/// One grid place of `StartLoading`; the index in the list is the slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSlot {
    pub player: PlayerId,
    pub car: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Outcome {
    Finished = 0,
    /// still driving when the race ended
    Running,
    /// left or dropped out
    Left,
}

/// One row of the results, in finishing order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultRow {
    pub slot: u8,
    pub player: PlayerId,
    /// kept here because the player may be gone from the room
    pub name: String,
    pub car: u8,
    pub outcome: Outcome,
    /// the finish time; 0 unless finished
    pub ms: u32,
    /// laps completed
    pub laps: u8,
    /// 0 = none
    pub best_lap_ms: u32,
}

/// One car of a running race as `Resync` gives it to a player who comes back (protocol 7, #554); the index in the
/// list is the slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResyncCar {
    pub player: PlayerId,
    pub car: u8,
    /// kept here because the player may be gone from the room
    pub name: String,
    pub colour: [u8; 3],
    /// false: its player is gone (`Out`)
    pub here: bool,
    /// laps completed, and the race time the last of them ended at (0 = none)
    pub laps: u8,
    pub last_lap_ms: u32,
    /// 0 = none
    pub best_lap_ms: u32,
    pub finished_ms: Option<u32>,
}

// ---- the weekly room (#578) ----

/// Why a weekly run ended (`RunOver`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RunEnd {
    /// every lap driven
    Done = 0,
    /// the player ended it (`EndRun`)
    Quit,
    /// the player left the room or the server
    Left,
    /// the game did not load the track in time: no attempt used
    LoadTimeout,
    /// no lap for `Timing::race_timeout_ms`
    LapTimeout,
    /// the run's week is over, and its grace too
    WeekOver,
}

impl RunEnd {
    fn from_u8(v: u8) -> Res<RunEnd> {
        use RunEnd::*;
        [Done, Quit, Left, LoadTimeout, LapTimeout, WeekOver].into_iter().find(|r| *r as u8 == v).ok_or(Bad)
    }
}

/// Why an attempt's time does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Void {
    /// the game's time for the lap's start or end was not believable (moved, `daily::room`)
    Clock = 1,
    /// the car respawned during the lap
    Respawn,
    /// shorter than `Timing::min_lap_ms`
    TooShort,
}

/// One attempt of a weekly run: its number in the run (from 1) and its lap time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub n: u8,
    pub ms: u32,
    pub void: Option<Void>,
}

impl Attempt {
    fn write(&self, w: &mut Writer) {
        w.u8(self.n).u32(self.ms).u8(self.void.map_or(0, |v| v as u8));
    }

    fn read(r: &mut Reader) -> Res<Attempt> {
        let (n, ms) = (r.u8()?, r.u32()?);
        let void = match r.u8()? {
            0 => None,
            1 => Some(Void::Clock),
            2 => Some(Void::Respawn),
            3 => Some(Void::TooShort),
            _ => return Err(Bad),
        };
        Ok(Attempt { n, ms, void })
    }
}

/// The tables of the weekly room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TableKind {
    /// THIS WEEK: the week's best laps
    Week = 0,
    /// TODAY: the day's best laps
    Today,
    /// LAST WEEK: its best laps and the reputation each player got from it
    LastWeek,
    /// this season's reputation
    Season,
    /// the reputation of all time
    AllTime,
}

impl TableKind {
    pub const ALL: [TableKind; 5] = [TableKind::Week, TableKind::Today, TableKind::LastWeek, TableKind::Season, TableKind::AllTime];

    fn from_u8(v: u8) -> Res<TableKind> {
        TableKind::ALL.get(usize::from(v)).copied().ok_or(Bad)
    }
}

fn tier(r: &mut Reader) -> Res<u8> {
    let t = r.u8()?;
    if t < TIERS {
        Ok(t)
    } else {
        Err(Bad)
    }
}

/// A `u32` that may be missing (`NONE_U32`).
fn opt_u32(r: &mut Reader) -> Res<Option<u32>> {
    let v = r.u32()?;
    Ok((v != NONE_U32).then_some(v))
}

/// An ISO week as `(year, week)`; `None` as week 0.
fn write_week(w: &mut Writer, week: Option<(u16, u8)>) {
    let (y, n) = week.unwrap_or((0, 0));
    w.u16(y).u8(n);
}

fn read_week(r: &mut Reader) -> Res<Option<(u16, u8)>> {
    let (y, n) = (r.u16()?, r.u8()?);
    Ok((n != 0).then_some((y, n)))
}

/// The weekly challenge as one player sees it (`DailySummary`): the INTERNET tab's card and the room's header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DailyCard {
    /// the ISO year and week
    pub year: u16,
    pub week: u8,
    pub track: u8,
    pub car: u8,
    /// #638: every run's weather this week
    pub weather: Weather,
    /// new attempts a day
    pub per_day: u8,
    /// attempts the player has now
    pub available: u16,
    pub used_today: u16,
    /// the player's lap that counts this week, and whether it is official
    pub best_ms: Option<u32>,
    pub official: bool,
    /// its place in THIS WEEK (from 1), of `ranked`
    pub rank: Option<u32>,
    pub ranked: u32,
    /// places gained since the last visit (negative: lost), and who passed; `None` without a rank then or now
    pub change: Option<i16>,
    pub beaten_by: String,
    /// the second place's time minus the leader's; `None` with fewer than two, or hidden on blind Sunday
    pub leader_gap_ms: Option<u32>,
    /// until Monday 00:00 UTC
    pub ends_in_ms: u32,
    /// blind Sunday is on now
    pub blind: bool,
    /// runs of this week on the track now
    pub on_track: u8,
    /// reputation: this season's, all time, and the tier (below `TIERS`)
    pub rep_season: u32,
    pub rep_total: u32,
    pub tier: u8,
}

impl DailyCard {
    fn write(&self, w: &mut Writer) {
        w.u16(self.year).u8(self.week).u8(self.track).u8(self.car).u8(self.weather as u8).u8(self.per_day).u16(self.available).u16(self.used_today);
        w.u32(self.best_ms.unwrap_or(NONE_U32)).bool(self.official).u32(self.rank.unwrap_or(NONE_U32)).u32(self.ranked);
        w.bool(self.change.is_some()).u16(self.change.unwrap_or(0) as u16).str(&self.beaten_by, NAME_CHARS);
        w.u32(self.leader_gap_ms.unwrap_or(NONE_U32)).u32(self.ends_in_ms).bool(self.blind).u8(self.on_track).u32(self.rep_season).u32(self.rep_total).u8(self.tier);
    }

    fn read(r: &mut Reader) -> Res<DailyCard> {
        let (year, week, track, car, weather) = (r.u16()?, r.u8()?, r.u8()?, r.u8()?, Weather::from_u8(r.u8()?)?);
        let (per_day, available, used_today) = (r.u8()?, r.u16()?, r.u16()?);
        let (best_ms, official, rank, ranked) = (opt_u32(r)?, r.bool()?, opt_u32(r)?, r.u32()?);
        let (changed, places, beaten_by) = (r.bool()?, r.u16()? as i16, r.str(NAME_CHARS)?);
        let (leader_gap_ms, ends_in_ms, blind, on_track, rep_season, rep_total, tier) = (opt_u32(r)?, r.u32()?, r.bool()?, r.u8()?, r.u32()?, r.u32()?, tier(r)?);
        Ok(DailyCard { year, week, track, car, weather, per_day, available, used_today, best_ms, official, rank, ranked, change: changed.then_some(places), beaten_by, leader_gap_ms, ends_in_ms, blind, on_track, rep_season, rep_total, tier })
    }
}

/// Where a member of the weekly room is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DailySpot {
    Idle = 0,
    /// waits for a seat
    Queued,
    /// on the track (a run, from its loading on)
    Driving,
}

/// One member of the weekly room (`DailyRoster`), in the order they came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterRow {
    pub id: PlayerId,
    pub name: String,
    pub colour: [u8; 3],
    pub tier: u8,
    pub spot: DailySpot,
    /// the seat while driving; the place in the queue (from 0) while queued; 0 when idle
    pub at: u8,
}

impl RosterRow {
    fn write(&self, w: &mut Writer) {
        w.u16(self.id).str(&self.name, NAME_CHARS).bytes(&self.colour).u8(self.tier).u8(self.spot as u8).u8(self.at);
    }

    fn read(r: &mut Reader) -> Res<RosterRow> {
        let (id, name, colour, tier) = (r.u16()?, r.str(NAME_CHARS)?, r.array()?, tier(r)?);
        let spot = match r.u8()? {
            0 => DailySpot::Idle,
            1 => DailySpot::Queued,
            2 => DailySpot::Driving,
            _ => return Err(Bad),
        };
        Ok(RosterRow { id, name, colour, tier, spot, at: r.u8()? })
    }
}

/// One of the weekly room's 8 seats (`DailySeats`; the index is the seat, which is the run's grid slot).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeatRow {
    /// 0 = an empty seat (the rest is then empty too)
    pub player: PlayerId,
    pub name: String,
    pub colour: [u8; 3],
    pub horn: String,
    pub tier: u8,
    /// `Loading`, `Countdown` or `Racing`; `None` for an empty seat
    pub phase: Option<Phase>,
    /// the ISO week number the run counts for: only runs of the same week share a track
    pub week: u8,
    /// laps driven, of the run's laps (the out lap and its attempts)
    pub laps_done: u8,
    pub laps: u8,
    /// the run's best valid attempt
    pub best_ms: Option<u32>,
}

impl SeatRow {
    fn write(&self, w: &mut Writer) {
        w.u16(self.player).str(&self.name, NAME_CHARS).bytes(&self.colour).str(&horn_name(&self.horn), HORN_CHARS).u8(self.tier);
        w.u8(self.phase.map_or(Phase::Lobby as u8, |p| p as u8)).u8(self.week).u8(self.laps_done).u8(self.laps).u32(self.best_ms.unwrap_or(NONE_U32));
    }

    fn read(r: &mut Reader) -> Res<SeatRow> {
        let (player, name, colour, horn, tier) = (r.u16()?, r.str(NAME_CHARS)?, r.array()?, read_horn(r)?, tier(r)?);
        let phase = Some(Phase::from_u8(r.u8()?)?).filter(|p| *p != Phase::Lobby);
        Ok(SeatRow { player, name, colour, horn, tier, phase, week: r.u8()?, laps_done: r.u8()?, laps: r.u8()?, best_ms: opt_u32(r)? })
    }
}

/// One row of a weekly table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    /// from 1
    pub place: u32,
    pub name: String,
    /// the lap time; `None` in a reputation table, or a time blind Sunday hides from this player
    pub ms: Option<u32>,
    pub official: bool,
    /// the reputation the row earns from the table, or has (SEASON, ALL-TIME): `daily::standings::Row::points`
    pub points: u32,
    pub tier: u8,
    /// the row of the player it was sent to
    pub me: bool,
}

/// One page of a weekly table (`DailyTable`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TablePage {
    pub kind: TableKind,
    /// the ISO week (THIS WEEK, TODAY, LAST WEEK), the day as days since 1970 (TODAY), the season's year and quarter
    /// (SEASON)
    pub week: Option<(u16, u8)>,
    pub day: Option<u32>,
    pub season: Option<(u16, u8)>,
    /// the results can no longer change
    pub closed: bool,
    /// this page (from 0), the pages and the rows in all
    pub page: u16,
    pub pages: u16,
    pub total: u32,
    /// at most `TABLE_ROWS`
    pub rows: Vec<TableRow>,
}

/// Which ghost of a weekly run (#578 phase 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GhostKind {
    /// the week's fastest official lap the player may see the time of (not the player's own)
    Leader = 0,
    /// the player's own lap that counts this week
    MyBest,
}

impl GhostKind {
    pub const ALL: [GhostKind; GHOSTS] = [GhostKind::Leader, GhostKind::MyBest];

    fn from_u8(v: u8) -> Res<GhostKind> {
        GhostKind::ALL.get(usize::from(v)).copied().ok_or(Bad)
    }

    /// The ghost's slot in `States`.
    pub fn slot(self) -> u8 {
        LEADER_SLOT + self as u8
    }
}

/// One ghost car of the player's run (`DailyGhosts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostRow {
    pub kind: GhostKind,
    /// whose lap it is
    pub name: String,
    pub colour: [u8; 3],
    /// the lap time; the ghost's states end with it
    pub ms: u32,
    pub official: bool,
    /// the lap's place in THIS WEEK (from 1)
    pub place: u32,
}

/// What a weekly run came to (`RunOver`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub why: RunEnd,
    /// the run's laps (the out lap and its attempts) and how many were driven
    pub laps: u8,
    pub laps_done: u8,
    /// the attempts that ended, in order; at most `RUN_ATTEMPTS_MAX`
    pub attempts: Vec<Attempt>,
}

/// What the player drives with (#835, `Profile`): the report's `controller`. The game has no wheel device of its own; a
/// layout that binds a steering wheel counts as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controller {
    Keyboard = 1,
    Pad = 2,
    Wheel = 3,
}

impl Controller {
    pub fn from_u8(v: u8) -> Res<Controller> {
        match v {
            1 => Ok(Controller::Keyboard),
            2 => Ok(Controller::Pad),
            3 => Ok(Controller::Wheel),
            _ => Err(Bad),
        }
    }

    /// The word in the race report (the site's own, found by probing its sandbox 2026-12-06): `keyboard`, `gamepad`, `wheel`.
    pub fn name(self) -> &'static str {
        match self {
            Controller::Keyboard => "keyboard",
            Controller::Pad => "gamepad",
            Controller::Wheel => "wheel",
        }
    }
}

/// The player as the race report shows them (protocol 13, #835): sent after `Hello` and again when it changes (before
/// ready, and before `Finished` for the controller). The server only passes it on to the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// the team tag, at most `TEAM_CHARS`, may be empty
    pub team: String,
    /// manual gearbox
    pub manual: bool,
    pub controller: Controller,
    /// the car's three paints as raced (the player's own with CustomCarColours, else the car file's)
    pub paint: [[u8; 3]; 3],
}

impl Profile {
    /// `manual` or `automatic`, as in the report.
    pub fn gearbox(&self) -> &'static str {
        if self.manual { "manual" } else { "automatic" }
    }

    fn write(&self, w: &mut Writer) {
        w.str(&self.team, TEAM_CHARS).bool(self.manual).u8(self.controller as u8);
        for c in &self.paint {
            w.bytes(c);
        }
    }

    fn read(r: &mut Reader) -> Res<Profile> {
        Ok(Profile { team: r.str(TEAM_CHARS)?, manual: r.bool()?, controller: Controller::from_u8(r.u8()?)?, paint: [r.array()?, r.array()?, r.array()?] })
    }
}

/// Game to server.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMsg {
    /// The first message of a connection. `key`: the player key (protocol 8, #578), `NO_KEY` for none.
    Hello { version: String, name: String, colour: [u8; 3], fp: Fingerprint, horn: String, key: PlayerKey },
    ListSessions,
    /// `strict`: refuse a game whose `Fingerprint` differs from the creator's
    /// `extra_cars` (protocol 9, #705): the patch 3.0 cars (11-14) may be picked in the session
    /// `weather` (protocol 10, #638): the races' weather
    CreateSession { name: String, password: String, track: u8, laps: u8, min_players: u8, car: u8, strict: bool, extra_cars: bool, weather: WeatherPick },
    JoinSession { id: SessionId, password: String, car: u8 },
    LeaveSession,
    SetCar(u8),
    SetReady(bool),
    /// owner only
    SetTrack(u8),
    /// owner only
    SetLaps(u8),
    Chat(String),
    /// the race is loaded (the loading barrier)
    Loaded,
    /// protocol 11 (#788): the game is about to build its shaders at the loading barrier, which can hold it (and its
    /// connection) for tens of seconds; until its `Loaded` the server waits up to its load timeout for it
    Compiling,
    /// lap `lap` completed at race time `ms`
    Lap { lap: u8, ms: u32 },
    Finished { ms: u32 },
    /// unreliable: `StateBody::to_bytes`
    State([u8; STATE_BYTES]),
    /// unreliable: `t` is the sender's clock (echoed), `rtt` its current ping
    Ping { t: u32, rtt: u16 },
    /// owner only: the player is out of the session and stays out
    Kick(PlayerId),
    /// owner only, any phase (protocol 3): the session's password, empty for none. Joining needs it from now on;
    /// the ones inside stay.
    SetPassword(String),
    /// owner only, in the lobby (protocol 6, #412): record the next races under this name (at most
    /// `RECORD_NAME_CHARS`, may be empty), `None` = stop recording
    SetRecord(Option<String>),
    /// the recording `TapeReady` named: the server sends it in `TapePart`s (protocol 6)
    GetTape(u32),
    /// instead of a join, from a game that was restarted (protocol 7, #554): the seat this token holds in session `id`
    /// (`Seat`). Answered with `Seat`, `Room` and `Resync`, or `Refuse(NoSeat)`.
    Rejoin { id: SessionId, token: u64 },
    /// in the weekly room (#578): a run, now or when a seat is free (`DailySeats`, then `StartLoading`); refused with
    /// `NoAttempts`, `NotNow`, `DailyOff`
    StartRun,
    /// in the weekly room: the run ends (the attempt it is on stays used), or the wait for one
    EndRun,
    /// page `page` (from 0) of a weekly table; answered with `DailyTable`, and in the room the same page again when it
    /// changes
    DailyTable { kind: TableKind, page: u16 },
    /// owner only, in the lobby (protocol 9, #705): allow or keep out the patch 3.0 cars; everybody un-readies and a
    /// player in one of them is moved to another car
    SetExtraCars(bool),
    /// owner only, in the lobby (protocol 10, #638): the races' weather; everybody un-readies
    SetWeather(WeatherPick),
    /// protocol 13 (#835): the team, gearbox, controller and paint for the race report; any phase
    Profile(Profile),
}

/// Server to game.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMsg {
    /// `record`: this server records races (protocol 6; its `Record` setting)
    Welcome { player: PlayerId, server_name: String, record: bool },
    /// a request was refused; the connection stays
    Refuse(Reason),
    Sessions { last: bool, entries: Vec<SessionEntry> },
    Room(Room),
    /// you are out of the session
    Left(Reason),
    /// `from` = `None`: the server says it
    Chat { from: Option<PlayerId>, text: String },
    /// `weather` (protocol 10, #638): the race's, the same for every racer (a Random room's rolled by the server)
    StartLoading { track: u8, laps: u8, weather: Weather, grid: Vec<GridSlot> },
    /// GO is at this server time
    StartAt { go_ms: u64 },
    LapDone { slot: u8, lap: u8, ms: u32 },
    CarFinished { slot: u8, ms: u32 },
    /// the car's player is gone: it is not finishing
    Out { slot: u8 },
    Results(Vec<ResultRow>),
    /// unreliable: the newest state of the other cars, by slot
    States(Vec<(u8, [u8; STATE_BYTES])>),
    /// unreliable
    Pong { t: u32, server_ms: u64 },
    /// the race that just ended was recorded: `GetTape(id)` fetches its `bytes` (protocol 6, #412)
    TapeReady { id: u32, bytes: u32 },
    /// a piece of recording `id`: `data` (at most `TAPE_CHUNK` bytes) at `offset` of `total`
    TapePart { id: u32, offset: u32, total: u32, data: Vec<u8> },
    /// there is no recording `id` for this player (not in its room, or replaced by a newer one)
    TapeGone(u32),
    /// the seat token of the player's place in its session (protocol 7, #554): kept by the game for a `Rejoin`
    /// after a restart. A new one replaces it after every rejoin.
    Seat { token: u64 },
    /// the race as it stands, to a player who rejoined (protocol 7, #554): `player` is the id the player had and has
    /// again; `go_ms` = `None` while the race is still loading. `own` is the newest state the server has of the
    /// player's car. Race events after it come as usual.
    /// `weather` (protocol 10, #638): the race's, as `StartLoading` gave it.
    Resync { player: PlayerId, track: u8, laps: u8, weather: Weather, go_ms: Option<u64>, cars: Vec<ResyncCar>, own: Option<[u8; STATE_BYTES]> },
    /// the weekly challenge as this player sees it (#578): after `Welcome`, on entering the weekly room, after a run, and
    /// when it changed (at most every few seconds)
    DailySummary(DailyCard),
    /// the weekly room's members: one list in one or more messages, the last flagged (sent whole on every change)
    DailyRoster { last: bool, rows: Vec<RosterRow> },
    /// the weekly room's 8 seats, by seat (sent whole on every change)
    DailySeats(Vec<SeatRow>),
    /// a page of a weekly table
    DailyTable(TablePage),
    /// the player's weekly run is over; `StartLoading`, `StartAt`, `States` and `Out` of a run are a race's
    RunOver(RunResult),
    /// the ghost cars of the player's run from now on (at most `GHOSTS`, one per kind; empty = none): sent when its
    /// timed laps start with other ghosts than before. Their states come in `States` on `GhostKind::slot`, from the
    /// lap's start on, on the run's clock.
    DailyGhosts(Vec<GhostRow>),
}

fn reason(r: &mut Reader) -> Res<Reason> {
    Reason::from_u8(r.u8()?).ok_or(Bad)
}

/// A list length, at most `max`.
fn count(r: &mut Reader, max: usize) -> Res<usize> {
    let n = usize::from(r.u8()?);
    if n > max {
        Err(Bad)
    } else {
        Ok(n)
    }
}

impl ClientMsg {
    pub fn reliable(&self) -> bool {
        !matches!(self, ClientMsg::State(_) | ClientMsg::Ping { .. })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            ClientMsg::Hello { version, name, colour, fp, horn, key } => {
                w.u8(1).str(version, VERSION_CHARS).str(name, NAME_CHARS).bytes(colour);
                fp.write(&mut w);
                w.str(&horn_name(horn), HORN_CHARS).bytes(key);
            }
            ClientMsg::ListSessions => {
                w.u8(2);
            }
            ClientMsg::CreateSession { name, password, track, laps, min_players, car, strict, extra_cars, weather } => {
                w.u8(3).str(name, SESSION_NAME_CHARS).str(password, PASSWORD_CHARS).u8(*track).u8(*laps).u8(*min_players).u8(*car).bool(*strict).bool(*extra_cars).u8(*weather as u8);
            }
            ClientMsg::JoinSession { id, password, car } => {
                w.u8(4).u16(*id).str(password, PASSWORD_CHARS).u8(*car);
            }
            ClientMsg::LeaveSession => {
                w.u8(5);
            }
            ClientMsg::SetCar(c) => {
                w.u8(6).u8(*c);
            }
            ClientMsg::SetReady(on) => {
                w.u8(7).bool(*on);
            }
            ClientMsg::SetTrack(t) => {
                w.u8(8).u8(*t);
            }
            ClientMsg::SetLaps(l) => {
                w.u8(9).u8(*l);
            }
            ClientMsg::Chat(text) => {
                w.u8(10).str(text, CHAT_CHARS);
            }
            ClientMsg::Loaded => {
                w.u8(11);
            }
            ClientMsg::Lap { lap, ms } => {
                w.u8(12).u8(*lap).u32(*ms);
            }
            ClientMsg::Finished { ms } => {
                w.u8(13).u32(*ms);
            }
            ClientMsg::State(body) => {
                w.u8(14).bytes(body);
            }
            ClientMsg::Ping { t, rtt } => {
                w.u8(15).u32(*t).u16(*rtt);
            }
            ClientMsg::Kick(player) => {
                w.u8(16).u16(*player);
            }
            ClientMsg::SetPassword(text) => {
                w.u8(17).str(text, PASSWORD_CHARS);
            }
            ClientMsg::SetRecord(name) => {
                w.u8(18).bool(name.is_some()).str(name.as_deref().unwrap_or(""), RECORD_NAME_CHARS);
            }
            ClientMsg::GetTape(id) => {
                w.u8(19).u32(*id);
            }
            ClientMsg::Rejoin { id, token } => {
                w.u8(20).u16(*id).u64(*token);
            }
            ClientMsg::StartRun => {
                w.u8(21);
            }
            ClientMsg::EndRun => {
                w.u8(22);
            }
            ClientMsg::DailyTable { kind, page } => {
                w.u8(23).u8(*kind as u8).u16(*page);
            }
            ClientMsg::SetExtraCars(on) => {
                w.u8(24).bool(*on);
            }
            ClientMsg::SetWeather(pick) => {
                w.u8(25).u8(*pick as u8);
            }
            ClientMsg::Compiling => {
                w.u8(26);
            }
            ClientMsg::Profile(p) => {
                w.u8(27);
                p.write(&mut w);
            }
        }
        w.buf
    }

    pub fn decode(b: &[u8]) -> Res<ClientMsg> {
        let mut r = Reader::new(b);
        let m = match r.u8()? {
            1 => ClientMsg::Hello { version: r.str(VERSION_CHARS)?, name: r.str(NAME_CHARS)?, colour: r.array()?, fp: Fingerprint::read(&mut r)?, horn: read_horn(&mut r)?, key: r.array()? },
            2 => ClientMsg::ListSessions,
            3 => ClientMsg::CreateSession { name: r.str(SESSION_NAME_CHARS)?, password: r.str(PASSWORD_CHARS)?, track: r.u8()?, laps: r.u8()?, min_players: r.u8()?, car: r.u8()?, strict: r.bool()?, extra_cars: r.bool()?, weather: WeatherPick::from_u8(r.u8()?)? },
            4 => ClientMsg::JoinSession { id: r.u16()?, password: r.str(PASSWORD_CHARS)?, car: r.u8()? },
            5 => ClientMsg::LeaveSession,
            6 => ClientMsg::SetCar(r.u8()?),
            7 => ClientMsg::SetReady(r.bool()?),
            8 => ClientMsg::SetTrack(r.u8()?),
            9 => ClientMsg::SetLaps(r.u8()?),
            10 => ClientMsg::Chat(r.str(CHAT_CHARS)?),
            11 => ClientMsg::Loaded,
            12 => ClientMsg::Lap { lap: r.u8()?, ms: r.u32()? },
            13 => ClientMsg::Finished { ms: r.u32()? },
            14 => ClientMsg::State(r.array()?),
            15 => ClientMsg::Ping { t: r.u32()?, rtt: r.u16()? },
            16 => ClientMsg::Kick(r.u16()?),
            17 => ClientMsg::SetPassword(r.str(PASSWORD_CHARS)?),
            18 => {
                let on = r.bool()?;
                let name = r.str(RECORD_NAME_CHARS)?;
                ClientMsg::SetRecord(on.then_some(name))
            }
            19 => ClientMsg::GetTape(r.u32()?),
            20 => ClientMsg::Rejoin { id: r.u16()?, token: r.u64()? },
            21 => ClientMsg::StartRun,
            22 => ClientMsg::EndRun,
            23 => ClientMsg::DailyTable { kind: TableKind::from_u8(r.u8()?)?, page: r.u16()? },
            24 => ClientMsg::SetExtraCars(r.bool()?),
            25 => ClientMsg::SetWeather(WeatherPick::from_u8(r.u8()?)?),
            26 => ClientMsg::Compiling,
            27 => ClientMsg::Profile(Profile::read(&mut r)?),
            _ => return Err(Bad),
        };
        r.end()?;
        Ok(m)
    }
}

impl ServerMsg {
    pub fn reliable(&self) -> bool {
        !matches!(self, ServerMsg::States(_) | ServerMsg::Pong { .. })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            ServerMsg::Welcome { player, server_name, record } => {
                w.u8(1).u16(*player).str(server_name, SERVER_NAME_CHARS).bool(*record);
            }
            ServerMsg::Refuse(why) => {
                w.u8(2).u8(*why as u8);
            }
            ServerMsg::Sessions { last, entries } => {
                let n = entries.len().min(SESSIONS_PER_MSG);
                w.u8(3).bool(*last).u8(n as u8);
                for e in &entries[..n] {
                    e.write(&mut w);
                }
            }
            ServerMsg::Room(room) => {
                let n = room.players.len().min(MAX_PLAYERS);
                w.u8(4).u16(room.id).str(&room.name, SESSION_NAME_CHARS).u8(room.track).u8(room.laps).u8(room.min_players).u16(room.owner);
                w.u8(room.phase as u8).u64(room.start_at.unwrap_or(NO_START)).bool(room.strict).bool(room.extra_cars).u16(room.cars).u8(room.weather as u8).u8(n as u8);
                for p in &room.players[..n] {
                    w.u16(p.id).str(&p.name, NAME_CHARS).u8(p.car).bytes(&p.colour).bool(p.ready).bool(p.racing).u16(p.ping).u8(p.flags).str(&horn_name(&p.horn), HORN_CHARS).u8(p.tier);
                }
                w.bool(room.record.is_some()).str(room.record.as_deref().unwrap_or(""), RECORD_NAME_CHARS);
            }
            ServerMsg::Left(why) => {
                w.u8(5).u8(*why as u8);
            }
            ServerMsg::Chat { from, text } => {
                w.u8(6).u16(from.unwrap_or(FROM_SERVER)).str(text, CHAT_CHARS);
            }
            ServerMsg::StartLoading { track, laps, weather, grid } => {
                let n = grid.len().min(MAX_PLAYERS);
                w.u8(7).u8(*track).u8(*laps).u8(*weather as u8).u8(n as u8);
                for g in &grid[..n] {
                    w.u16(g.player).u8(g.car);
                }
            }
            ServerMsg::StartAt { go_ms } => {
                w.u8(8).u64(*go_ms);
            }
            ServerMsg::LapDone { slot, lap, ms } => {
                w.u8(9).u8(*slot).u8(*lap).u32(*ms);
            }
            ServerMsg::CarFinished { slot, ms } => {
                w.u8(10).u8(*slot).u32(*ms);
            }
            ServerMsg::Out { slot } => {
                w.u8(11).u8(*slot);
            }
            ServerMsg::Results(rows) => {
                let n = rows.len().min(MAX_PLAYERS);
                w.u8(12).u8(n as u8);
                for row in &rows[..n] {
                    w.u8(row.slot).u16(row.player).str(&row.name, NAME_CHARS).u8(row.car).u8(row.outcome as u8).u32(row.ms).u8(row.laps).u32(row.best_lap_ms);
                }
            }
            ServerMsg::States(list) => {
                let n = list.len().min(STATES_MAX);
                w.u8(13).u8(n as u8);
                for (slot, body) in &list[..n] {
                    w.u8(*slot).bytes(body);
                }
            }
            ServerMsg::Pong { t, server_ms } => {
                w.u8(14).u32(*t).u64(*server_ms);
            }
            ServerMsg::TapeReady { id, bytes } => {
                w.u8(15).u32(*id).u32(*bytes);
            }
            ServerMsg::TapePart { id, offset, total, data } => {
                let n = data.len().min(TAPE_CHUNK);
                w.u8(16).u32(*id).u32(*offset).u32(*total).u16(n as u16).bytes(&data[..n]);
            }
            ServerMsg::TapeGone(id) => {
                w.u8(17).u32(*id);
            }
            ServerMsg::Seat { token } => {
                w.u8(18).u64(*token);
            }
            ServerMsg::Resync { player, track, laps, weather, go_ms, cars, own } => {
                let n = cars.len().min(MAX_PLAYERS);
                w.u8(19).u16(*player).u8(*track).u8(*laps).u8(*weather as u8).u64(go_ms.unwrap_or(NO_START)).u8(n as u8);
                for c in &cars[..n] {
                    w.u16(c.player).u8(c.car).str(&c.name, NAME_CHARS).bytes(&c.colour).bool(c.here).u8(c.laps).u32(c.last_lap_ms).u32(c.best_lap_ms).u32(c.finished_ms.unwrap_or(NOT_FINISHED));
                }
                w.bool(own.is_some()).bytes(own.as_ref().map_or(&[][..], |b| &b[..]));
            }
            ServerMsg::DailySummary(card) => {
                w.u8(20);
                card.write(&mut w);
            }
            ServerMsg::DailyRoster { last, rows } => {
                let n = rows.len().min(ROSTER_PER_MSG);
                w.u8(21).bool(*last).u8(n as u8);
                for row in &rows[..n] {
                    row.write(&mut w);
                }
            }
            ServerMsg::DailySeats(seats) => {
                let n = seats.len().min(MAX_PLAYERS);
                w.u8(22).u8(n as u8);
                for s in &seats[..n] {
                    s.write(&mut w);
                }
            }
            ServerMsg::DailyTable(t) => {
                let n = t.rows.len().min(TABLE_ROWS);
                w.u8(23).u8(t.kind as u8);
                write_week(&mut w, t.week);
                w.u32(t.day.unwrap_or(NONE_U32));
                write_week(&mut w, t.season);
                w.bool(t.closed).u16(t.page).u16(t.pages).u32(t.total).u8(n as u8);
                for row in &t.rows[..n] {
                    w.u32(row.place).str(&row.name, NAME_CHARS).u32(row.ms.unwrap_or(NONE_U32)).bool(row.official).u32(row.points).u8(row.tier).bool(row.me);
                }
            }
            ServerMsg::RunOver(run) => {
                let n = run.attempts.len().min(RUN_ATTEMPTS_MAX);
                w.u8(24).u8(run.why as u8).u8(run.laps).u8(run.laps_done).u8(n as u8);
                for a in &run.attempts[..n] {
                    a.write(&mut w);
                }
            }
            ServerMsg::DailyGhosts(rows) => {
                let n = rows.len().min(GHOSTS);
                w.u8(25).u8(n as u8);
                for g in &rows[..n] {
                    w.u8(g.kind as u8).str(&g.name, NAME_CHARS).bytes(&g.colour).u32(g.ms).bool(g.official).u32(g.place);
                }
            }
        }
        w.buf
    }

    pub fn decode(b: &[u8]) -> Res<ServerMsg> {
        let mut r = Reader::new(b);
        let m = match r.u8()? {
            1 => ServerMsg::Welcome { player: r.u16()?, server_name: r.str(SERVER_NAME_CHARS)?, record: r.bool()? },
            2 => ServerMsg::Refuse(reason(&mut r)?),
            3 => {
                let last = r.bool()?;
                let n = count(&mut r, SESSIONS_PER_MSG)?;
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    entries.push(SessionEntry::read(&mut r)?);
                }
                ServerMsg::Sessions { last, entries }
            }
            4 => {
                let (id, name, track, laps, min_players, owner) = (r.u16()?, r.str(SESSION_NAME_CHARS)?, r.u8()?, r.u8()?, r.u8()?, r.u16()?);
                let phase = Phase::from_u8(r.u8()?)?;
                let start = r.u64()?;
                let strict = r.bool()?;
                let extra_cars = r.bool()?;
                let cars = r.u16()?;
                let weather = WeatherPick::from_u8(r.u8()?)?;
                let n = count(&mut r, MAX_PLAYERS)?;
                let mut players = Vec::with_capacity(n);
                for _ in 0..n {
                    players.push(RoomPlayer { id: r.u16()?, name: r.str(NAME_CHARS)?, car: r.u8()?, colour: r.array()?, ready: r.bool()?, racing: r.bool()?, ping: r.u16()?, flags: r.u8()?, horn: read_horn(&mut r)?, tier: tier(&mut r)? });
                }
                let on = r.bool()?;
                let record = r.str(RECORD_NAME_CHARS)?;
                ServerMsg::Room(Room { id, name, track, laps, min_players, owner, phase, start_at: (start != NO_START).then_some(start), strict, extra_cars, cars, weather, players, record: on.then_some(record) })
            }
            5 => ServerMsg::Left(reason(&mut r)?),
            6 => {
                let from = r.u16()?;
                ServerMsg::Chat { from: (from != FROM_SERVER).then_some(from), text: r.str(CHAT_CHARS)? }
            }
            7 => {
                let (track, laps, weather) = (r.u8()?, r.u8()?, Weather::from_u8(r.u8()?)?);
                let n = count(&mut r, MAX_PLAYERS)?;
                let mut grid = Vec::with_capacity(n);
                for _ in 0..n {
                    grid.push(GridSlot { player: r.u16()?, car: r.u8()? });
                }
                ServerMsg::StartLoading { track, laps, weather, grid }
            }
            8 => ServerMsg::StartAt { go_ms: r.u64()? },
            9 => ServerMsg::LapDone { slot: r.u8()?, lap: r.u8()?, ms: r.u32()? },
            10 => ServerMsg::CarFinished { slot: r.u8()?, ms: r.u32()? },
            11 => ServerMsg::Out { slot: r.u8()? },
            12 => {
                let n = count(&mut r, MAX_PLAYERS)?;
                let mut rows = Vec::with_capacity(n);
                for _ in 0..n {
                    let (slot, player, name, car) = (r.u8()?, r.u16()?, r.str(NAME_CHARS)?, r.u8()?);
                    let outcome = match r.u8()? {
                        0 => Outcome::Finished,
                        1 => Outcome::Running,
                        2 => Outcome::Left,
                        _ => return Err(Bad),
                    };
                    rows.push(ResultRow { slot, player, name, car, outcome, ms: r.u32()?, laps: r.u8()?, best_lap_ms: r.u32()? });
                }
                ServerMsg::Results(rows)
            }
            13 => {
                let n = count(&mut r, STATES_MAX)?;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push((r.u8()?, r.array()?));
                }
                ServerMsg::States(list)
            }
            14 => ServerMsg::Pong { t: r.u32()?, server_ms: r.u64()? },
            15 => ServerMsg::TapeReady { id: r.u32()?, bytes: r.u32()? },
            16 => {
                let (id, offset, total) = (r.u32()?, r.u32()?, r.u32()?);
                let n = usize::from(r.u16()?);
                if n > TAPE_CHUNK {
                    return Err(Bad);
                }
                ServerMsg::TapePart { id, offset, total, data: r.bytes(n)?.to_vec() }
            }
            17 => ServerMsg::TapeGone(r.u32()?),
            18 => ServerMsg::Seat { token: r.u64()? },
            19 => {
                let (player, track, laps, weather, go) = (r.u16()?, r.u8()?, r.u8()?, Weather::from_u8(r.u8()?)?, r.u64()?);
                let n = count(&mut r, MAX_PLAYERS)?;
                let mut cars = Vec::with_capacity(n);
                for _ in 0..n {
                    let (player, car, name, colour, here, laps, last_lap_ms, best_lap_ms, fin) = (r.u16()?, r.u8()?, r.str(NAME_CHARS)?, r.array()?, r.bool()?, r.u8()?, r.u32()?, r.u32()?, r.u32()?);
                    cars.push(ResyncCar { player, car, name, colour, here, laps, last_lap_ms, best_lap_ms, finished_ms: (fin != NOT_FINISHED).then_some(fin) });
                }
                let own = if r.bool()? { Some(r.array()?) } else { None };
                ServerMsg::Resync { player, track, laps, weather, go_ms: (go != NO_START).then_some(go), cars, own }
            }
            20 => ServerMsg::DailySummary(DailyCard::read(&mut r)?),
            21 => {
                let last = r.bool()?;
                let n = count(&mut r, ROSTER_PER_MSG)?;
                let mut rows = Vec::with_capacity(n);
                for _ in 0..n {
                    rows.push(RosterRow::read(&mut r)?);
                }
                ServerMsg::DailyRoster { last, rows }
            }
            22 => {
                let n = count(&mut r, MAX_PLAYERS)?;
                let mut seats = Vec::with_capacity(n);
                for _ in 0..n {
                    seats.push(SeatRow::read(&mut r)?);
                }
                ServerMsg::DailySeats(seats)
            }
            23 => {
                let kind = TableKind::from_u8(r.u8()?)?;
                let (week, day, season) = (read_week(&mut r)?, opt_u32(&mut r)?, read_week(&mut r)?);
                let (closed, page, pages, total) = (r.bool()?, r.u16()?, r.u16()?, r.u32()?);
                let n = count(&mut r, TABLE_ROWS)?;
                let mut rows = Vec::with_capacity(n);
                for _ in 0..n {
                    rows.push(TableRow { place: r.u32()?, name: r.str(NAME_CHARS)?, ms: opt_u32(&mut r)?, official: r.bool()?, points: r.u32()?, tier: tier(&mut r)?, me: r.bool()? });
                }
                ServerMsg::DailyTable(TablePage { kind, week, day, season, closed, page, pages, total, rows })
            }
            24 => {
                let why = RunEnd::from_u8(r.u8()?)?;
                let (laps, laps_done) = (r.u8()?, r.u8()?);
                let n = count(&mut r, RUN_ATTEMPTS_MAX)?;
                let mut attempts = Vec::with_capacity(n);
                for _ in 0..n {
                    attempts.push(Attempt::read(&mut r)?);
                }
                ServerMsg::RunOver(RunResult { why, laps, laps_done, attempts })
            }
            25 => {
                let n = count(&mut r, GHOSTS)?;
                let mut rows = Vec::with_capacity(n);
                for _ in 0..n {
                    let kind = GhostKind::from_u8(r.u8()?)?;
                    rows.push(GhostRow { kind, name: r.str(NAME_CHARS)?, colour: r.array()?, ms: r.u32()?, official: r.bool()?, place: r.u32()? });
                }
                ServerMsg::DailyGhosts(rows)
            }
            _ => return Err(Bad),
        };
        r.end()?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MAX_MSG;
    use crate::wire::Rng;

    fn body(seed: u8) -> StateBody {
        let mut block = [seed; MDE_BYTES];
        for (i, v) in [10.5f32, -3.25, 800.0].iter().enumerate() {
            block[18 + 4 * i..22 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        StateBody { clock_ms: -1234.5 + f64::from(seed), block, vel: [1.0, -2.0, 55.5], ang: [0.1, 0.2, -0.3], respawns: 3, lap: 2, keys: 417, finished_ms: seed.is_multiple_of(2).then_some(98_765) }
    }

    fn fp(seed: u32) -> Fingerprint {
        let mut f = Fingerprint { tune: seed, ..Fingerprint::default() };
        for (i, v) in f.tracks.iter_mut().chain(&mut f.cars).enumerate() {
            *v = seed.wrapping_mul(0x9e37_79b9).wrapping_add(i as u32) | 1;
        }
        f
    }

    fn client_msgs() -> Vec<ClientMsg> {
        vec![
            ClientMsg::Hello { version: "0.9.3".into(), name: "Zażółć".into(), colour: [1, 2, 3], fp: Fingerprint::default(), horn: String::new(), key: NO_KEY },
            ClientMsg::Hello { version: "𝕎".repeat(VERSION_CHARS), name: "𝕎".repeat(NAME_CHARS), colour: [1, 2, 3], fp: fp(9), horn: "W".repeat(HORN_CHARS), key: std::array::from_fn(|i| 0xf0 | i as u8) },
            ClientMsg::ListSessions,
            ClientMsg::CreateSession { name: "Friday night".into(), password: "pw".into(), track: 2, laps: 3, min_players: 2, car: 9, strict: true, extra_cars: false, weather: WeatherPick::Random },
            ClientMsg::JoinSession { id: 513, password: String::new(), car: 14 },
            ClientMsg::LeaveSession,
            ClientMsg::SetCar(4),
            ClientMsg::SetReady(true),
            ClientMsg::SetTrack(8),
            ClientMsg::SetLaps(10),
            ClientMsg::Chat("gg".into()),
            ClientMsg::Loaded,
            ClientMsg::Compiling,
            ClientMsg::Profile(Profile { team: "𝕎".repeat(TEAM_CHARS), manual: true, controller: Controller::Wheel, paint: [[1, 2, 3], [255, 0, 128], [9, 8, 7]] }),
            ClientMsg::Profile(Profile { team: String::new(), manual: false, controller: Controller::Keyboard, paint: [[0; 3]; 3] }),
            ClientMsg::Lap { lap: 2, ms: 61_234 },
            ClientMsg::Finished { ms: 183_000 },
            ClientMsg::State(body(1).to_bytes()),
            ClientMsg::Ping { t: 0xffff_fff0, rtt: 48 },
            ClientMsg::Kick(65_000),
            ClientMsg::SetPassword("𝕎".repeat(PASSWORD_CHARS)),
            ClientMsg::SetPassword(String::new()),
            ClientMsg::SetRecord(Some("𝕎".repeat(RECORD_NAME_CHARS))),
            ClientMsg::SetRecord(Some(String::new())),
            ClientMsg::SetRecord(None),
            ClientMsg::SetExtraCars(true),
            ClientMsg::SetExtraCars(false),
            ClientMsg::SetWeather(WeatherPick::Dry),
            ClientMsg::SetWeather(WeatherPick::Random),
            ClientMsg::GetTape(0xdead_beef),
            ClientMsg::Rejoin { id: 65_535, token: u64::MAX - 1 },
            ClientMsg::StartRun,
            ClientMsg::EndRun,
            ClientMsg::DailyTable { kind: TableKind::AllTime, page: 65_535 },
            ClientMsg::DailyTable { kind: TableKind::Week, page: 0 },
        ]
    }

    fn player(id: u16) -> RoomPlayer {
        RoomPlayer { id, name: "𝕎".repeat(NAME_CHARS), car: 3, colour: [255, 128, 0], ready: id.is_multiple_of(2), racing: true, ping: 250, flags: id as u8 & 7, horn: "W".repeat(HORN_CHARS), tier: (id % 5) as u8 }
    }

    fn server_msgs() -> Vec<ServerMsg> {
        let entry = |id: u16| SessionEntry { id, name: "𝕎".repeat(SESSION_NAME_CHARS), track: 2, laps: 3, players: 5, max_players: 8, locked: id % 2 == 1, phase: Phase::Racing };
        let car = |slot: u8| ResyncCar { player: 30 + u16::from(slot), car: 1 + slot, name: "𝕎".repeat(NAME_CHARS), colour: [slot, 2, 3], here: slot % 3 != 1, laps: slot, last_lap_ms: 61_000, best_lap_ms: 59_000, finished_ms: slot.is_multiple_of(2).then_some(180_000) };
        let roster = |i: u16| RosterRow { id: 100 + i, name: "𝕎".repeat(NAME_CHARS), colour: [1, 2, 3], tier: (i % 5) as u8, spot: [DailySpot::Idle, DailySpot::Queued, DailySpot::Driving][usize::from(i) % 3], at: i as u8 };
        let seat = |i: u16| SeatRow { player: 1 + i, name: "𝕎".repeat(NAME_CHARS), colour: [3, 2, 1], horn: "W".repeat(HORN_CHARS), tier: 4, phase: [None, Some(Phase::Loading), Some(Phase::Countdown), Some(Phase::Racing)][usize::from(i) % 4], week: 53, laps_done: 98, laps: 99, best_ms: i.is_multiple_of(2).then_some(61_000) };
        let table_row = |i: u32| TableRow { place: 21 + i, name: "𝕎".repeat(NAME_CHARS), ms: (!i.is_multiple_of(3)).then_some(70_000 + i), official: i.is_multiple_of(2), points: 50, tier: (i % 5) as u8, me: i == 4 };
        let row = |slot: u8| ResultRow { slot, player: 40 + u16::from(slot), name: "𝕎".repeat(NAME_CHARS), car: 2, outcome: [Outcome::Finished, Outcome::Running, Outcome::Left][usize::from(slot) % 3], ms: 180_000, laps: 3, best_lap_ms: 59_000 };
        vec![
            ServerMsg::Welcome { player: 7, server_name: "sin's server".into(), record: true },
            ServerMsg::Welcome { player: 8, server_name: "𝕎".repeat(SERVER_NAME_CHARS), record: false },
            ServerMsg::Refuse(Reason::WrongPassword),
            ServerMsg::Sessions { last: true, entries: (0..SESSIONS_PER_MSG as u16).map(entry).collect() },
            ServerMsg::Sessions { last: false, entries: vec![] },
            ServerMsg::Room(Room { id: 3, name: "𝕎".repeat(SESSION_NAME_CHARS), track: 2, laps: 3, min_players: 2, owner: 2, phase: Phase::Lobby, start_at: Some(123_456), strict: true, extra_cars: false, cars: 0x03ff, weather: WeatherPick::Random, players: (1..=8).map(player).collect(), record: Some("𝕎".repeat(RECORD_NAME_CHARS)) }),
            ServerMsg::Room(Room { id: 3, name: "x".into(), track: 1, laps: 1, min_players: 1, owner: 2, phase: Phase::Finishing, start_at: None, strict: false, extra_cars: true, cars: ALL_CARS, weather: WeatherPick::Heavy, players: vec![], record: None }),
            ServerMsg::Room(Room { id: 4, name: "y".into(), track: 1, laps: 1, min_players: 1, owner: 2, phase: Phase::Lobby, start_at: None, strict: false, extra_cars: true, cars: 0x2a5, weather: WeatherPick::Dry, players: vec![], record: Some(String::new()) }),
            ServerMsg::Left(Reason::SessionClosed),
            ServerMsg::Chat { from: Some(3), text: "hello".into() },
            ServerMsg::Chat { from: None, text: "𝕎".repeat(CHAT_CHARS) },
            ServerMsg::StartLoading { track: 2, laps: 3, weather: Weather::Light, grid: (0..8).map(|i| GridSlot { player: 10 + i, car: 1 + i as u8 }).collect() },
            ServerMsg::StartAt { go_ms: 9_876_543_210 },
            ServerMsg::LapDone { slot: 3, lap: 1, ms: 60_000 },
            ServerMsg::CarFinished { slot: 3, ms: 180_000 },
            ServerMsg::Out { slot: 7 },
            ServerMsg::Results((0..8).map(row).collect()),
            ServerMsg::States((0..7).map(|i| (i, body(i).to_bytes())).collect()),
            ServerMsg::Pong { t: 5, server_ms: u64::MAX - 5 },
            ServerMsg::TapeReady { id: 3, bytes: 1_500_000 },
            ServerMsg::TapePart { id: 3, offset: 960, total: 1_500_000, data: (0..TAPE_CHUNK).map(|i| i as u8).collect() },
            ServerMsg::TapePart { id: 3, offset: 0, total: 0, data: vec![] },
            ServerMsg::TapeGone(9),
            ServerMsg::Seat { token: 0x0123_4567_89ab_cdef },
            ServerMsg::Resync { player: 9, track: 8, laps: 99, weather: Weather::Heavy, go_ms: Some(9_876_543_210), cars: (0..8).map(car).collect(), own: Some(body(3).to_bytes()) },
            ServerMsg::Resync { player: 9, track: 1, laps: 1, weather: Weather::Dry, go_ms: None, cars: vec![car(0)], own: None },
            ServerMsg::DailySummary(DailyCard { year: 2026, week: 47, track: 8, car: 14, weather: Weather::Heavy, per_day: 50, available: 350, used_today: 9, best_ms: Some(78_123), official: true, rank: Some(3), ranked: 1500, change: Some(-3), beaten_by: "𝕎".repeat(NAME_CHARS), leader_gap_ms: Some(1), ends_in_ms: 604_800_000, blind: true, on_track: 8, rep_season: 77, rep_total: 401, tier: 4 }),
            ServerMsg::DailySummary(DailyCard::default()),
            ServerMsg::DailyRoster { last: false, rows: (0..ROSTER_PER_MSG as u16).map(roster).collect() },
            ServerMsg::DailyRoster { last: true, rows: vec![] },
            ServerMsg::DailySeats((0..MAX_PLAYERS as u16).map(seat).collect()),
            ServerMsg::DailySeats(vec![SeatRow::default()]),
            ServerMsg::DailyTable(TablePage { kind: TableKind::Today, week: Some((2026, 53)), day: Some(20_410), season: None, closed: true, page: 3, pages: 9, total: 88, rows: (0..TABLE_ROWS as u32).map(table_row).collect() }),
            ServerMsg::DailyTable(TablePage { kind: TableKind::Season, week: None, day: None, season: Some((2026, 4)), closed: false, page: 0, pages: 1, total: 0, rows: vec![] }),
            ServerMsg::RunOver(RunResult { why: RunEnd::WeekOver, laps: LAPS_MAX, laps_done: LAPS_MAX, attempts: (0..RUN_ATTEMPTS_MAX as u8).map(|n| Attempt { n: n + 1, ms: 60_000 + u32::from(n), void: [None, Some(Void::Clock), Some(Void::Respawn), Some(Void::TooShort)][usize::from(n) % 4] }).collect() }),
            ServerMsg::RunOver(RunResult { why: RunEnd::LoadTimeout, laps: 11, laps_done: 0, attempts: vec![] }),
            // the 7 other seats and both ghosts in one message
            ServerMsg::States((0..7).chain([LEADER_SLOT, MY_BEST_SLOT]).map(|i| (i, body(i).to_bytes())).collect()),
            ServerMsg::DailyGhosts(GhostKind::ALL.iter().map(|&kind| GhostRow { kind, name: "𝕎".repeat(NAME_CHARS), colour: [1, 2, 3], ms: u32::MAX - 1, official: kind == GhostKind::Leader, place: 1500 }).collect()),
            ServerMsg::DailyGhosts(vec![]),
        ]
    }

    /// A horn name goes out ASCII and capped; a non-ASCII one coming in is refused (#560).
    #[test]
    fn horn_names_are_ascii() {
        assert_eq!(horn_name("Kidhorn1"), "Kidhorn1");
        assert_eq!(horn_name("Zażółć gęślą jaźń 1"), "Za gl ja 1");
        assert_eq!(horn_name(&"x".repeat(40)).len(), HORN_CHARS);
        let mut w = Writer::new();
        w.str("𝕎", HORN_CHARS);
        assert_eq!(read_horn(&mut Reader::new(&w.buf)), Err(Bad));
    }

    #[test]
    fn every_message_round_trips_and_fits_a_datagram() {
        for m in client_msgs() {
            let b = m.encode();
            assert!(b.len() <= MAX_MSG, "{m:?}");
            assert_eq!(ClientMsg::decode(&b), Ok(m));
        }
        for m in server_msgs() {
            let b = m.encode();
            assert!(b.len() <= MAX_MSG, "{} bytes: {m:?}", b.len());
            assert_eq!(ServerMsg::decode(&b), Ok(m));
        }
    }

    #[test]
    fn a_cut_or_padded_message_is_refused() {
        for b in client_msgs().iter().map(ClientMsg::encode) {
            for n in 0..b.len() {
                assert_eq!(ClientMsg::decode(&b[..n]), Err(Bad));
            }
            assert_eq!(ClientMsg::decode(&[&b[..], &[0]].concat()), Err(Bad));
        }
        for b in server_msgs().iter().map(ServerMsg::encode) {
            for n in 0..b.len() {
                assert_eq!(ServerMsg::decode(&b[..n]), Err(Bad));
            }
            assert_eq!(ServerMsg::decode(&[&b[..], &[0]].concat()), Err(Bad));
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut rng = Rng::new(7);
        let valid: Vec<Vec<u8>> = client_msgs().iter().map(ClientMsg::encode).chain(server_msgs().iter().map(ServerMsg::encode)).collect();
        for i in 0..300_000 {
            // pure noise, and valid messages with a few bytes changed (those get past the first checks)
            let b: Vec<u8> = if i % 2 == 0 {
                (0..rng.below(96)).map(|_| rng.next_u64() as u8).collect()
            } else {
                let mut b = valid[rng.below(valid.len() as u64) as usize].clone();
                for _ in 0..=rng.below(3) {
                    let at = rng.below(b.len() as u64) as usize;
                    b[at] = rng.next_u64() as u8;
                }
                b.truncate(b.len() - rng.below(3).min(b.len() as u64 - 1) as usize);
                b
            };
            let _ = ClientMsg::decode(&b);
            let _ = ServerMsg::decode(&b);
        }
    }

    #[test]
    fn the_state_body_is_seventy_bytes_and_exact() {
        for seed in 0..4 {
            let s = body(seed);
            assert_eq!(StateBody::from_bytes(&s.to_bytes()), s);
            assert!(s.is_finite());
        }
        let mut s = body(0);
        s.vel[1] = f32::NAN;
        assert!(!s.is_finite());
        let mut s = body(0);
        s.block[26..30].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(!s.is_finite());
        assert!(!StateBody { clock_ms: f64::NAN, ..body(0) }.is_finite());
    }

    #[test]
    fn reasons_have_stable_codes() {
        for v in 0..=255u8 {
            if let Some(r) = Reason::from_u8(v) {
                assert_eq!(r as u8, v);
                assert!(!r.text().is_empty());
            }
        }
        assert_eq!(Reason::from_u8(1), Some(Reason::Proto));
        assert_eq!(Reason::from_u8(18), Some(Reason::Protocol));
        assert_eq!(Reason::from_u8(0), None);
        assert_eq!(Reason::from_u8(19), Some(Reason::TooFast));
        assert_eq!(Reason::from_u8(21), Some(Reason::CarMissing));
        assert_eq!(Reason::from_u8(22), Some(Reason::NoRecording));
        assert_eq!(Reason::from_u8(23), Some(Reason::NoSeat));
        assert_eq!(Reason::from_u8(24), Some(Reason::NameTaken));
        assert_eq!(Reason::from_u8(25), Some(Reason::NoAttempts));
        assert_eq!(Reason::from_u8(26), Some(Reason::DailyOff));
        assert_eq!(Reason::from_u8(27), Some(Reason::CarNotAllowed));
        assert_eq!(Reason::from_u8(28), None);
    }

    /// #638: a weather code out of range is refused in every message that carries one.
    #[test]
    fn weather_codes_out_of_range_are_refused() {
        let mut b = ClientMsg::SetWeather(WeatherPick::Random).encode();
        b[1] = 4;
        assert_eq!(ClientMsg::decode(&b), Err(Bad));
        let mut b = ClientMsg::CreateSession { name: "x".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry }.encode();
        let last = b.len() - 1;
        b[last] = 4;
        assert_eq!(ClientMsg::decode(&b), Err(Bad));
        // a race's weather is never Random
        let mut b = ServerMsg::StartLoading { track: 2, laps: 3, weather: Weather::Heavy, grid: vec![] }.encode();
        assert_eq!(ServerMsg::decode(&b).map(|_| ()), Ok(()));
        b[3] = 3;
        assert_eq!(ServerMsg::decode(&b), Err(Bad));
        let mut b = ServerMsg::Resync { player: 1, track: 2, laps: 3, weather: Weather::Light, go_ms: None, cars: vec![], own: None }.encode();
        b[5] = 3;
        assert_eq!(ServerMsg::decode(&b), Err(Bad));
        let room = Room { id: 1, name: "x".into(), track: 2, laps: 3, min_players: 2, owner: 1, phase: Phase::Lobby, start_at: None, strict: false, extra_cars: true, cars: ALL_CARS, weather: WeatherPick::Random, players: vec![], record: None };
        let mut b = ServerMsg::Room(room).encode();
        // id 2, the name (2 + 1), track, laps, min players 3, owner 2, phase 1, start 8, strict, extra cars, the cars 2: then the weather
        let at = 1 + 2 + 3 + 3 + 2 + 1 + 8 + 2 + 2;
        assert_eq!(b[at], WeatherPick::Random as u8);
        b[at] = 4;
        assert_eq!(ServerMsg::decode(&b), Err(Bad));
    }

    /// #835: a profile's controller is 1..=3, and its team stays within `TEAM_CHARS`.
    #[test]
    fn profile_controller_out_of_range_is_refused() {
        let p = Profile { team: "AB".into(), manual: true, controller: Controller::Pad, paint: [[1, 2, 3]; 3] };
        let mut b = ClientMsg::Profile(p.clone()).encode();
        // tag, team (2 length bytes + 2), manual, then the controller
        let at = 1 + 2 + 2 + 1;
        assert_eq!(b[at], Controller::Pad as u8);
        for bad in [0u8, 4] {
            b[at] = bad;
            assert_eq!(ClientMsg::decode(&b), Err(Bad));
        }
        assert_eq!(p.gearbox(), "manual");
        assert_eq!((Controller::Wheel.name(), Controller::Pad.name()), ("wheel", "gamepad"));
    }

    /// #578: the weekly room's codes are strict: a tier, a spot, a run's end, a void, a table kind out of range is refused.
    #[test]
    fn weekly_codes_out_of_range_are_refused() {
        let bad_tier = ServerMsg::DailySummary(DailyCard { tier: TIERS, ..DailyCard::default() }).encode();
        assert_eq!(ServerMsg::decode(&bad_tier), Err(Bad));
        // #638: the card's weather (tag, year 2, week, track, car, then it) is a race's: never Random
        let mut b = ServerMsg::DailySummary(DailyCard { weather: Weather::Heavy, ..DailyCard::default() }).encode();
        assert_eq!(b[6], Weather::Heavy as u8);
        b[6] = 3;
        assert_eq!(ServerMsg::decode(&b), Err(Bad), "no such weather");
        let mut b = ClientMsg::DailyTable { kind: TableKind::AllTime, page: 0 }.encode();
        b[1] = 5;
        assert_eq!(ClientMsg::decode(&b), Err(Bad));
        let mut b = ServerMsg::RunOver(RunResult { why: RunEnd::WeekOver, laps: 2, laps_done: 2, attempts: vec![Attempt { n: 1, ms: 5, void: Some(Void::TooShort) }] }).encode();
        assert_eq!(ServerMsg::decode(&b).map(|_| ()), Ok(()));
        b[1] = 6;
        assert_eq!(ServerMsg::decode(&b), Err(Bad), "no such end");
        b[1] = 0;
        let last = b.len() - 1;
        b[last] = 4;
        assert_eq!(ServerMsg::decode(&b), Err(Bad), "no such void");
        let mut b = ServerMsg::DailyRoster { last: true, rows: vec![RosterRow { id: 1, name: "A".into(), colour: [0; 3], tier: 0, spot: DailySpot::Queued, at: 0 }] }.encode();
        let spot = b.len() - 2;
        b[spot] = 3;
        assert_eq!(ServerMsg::decode(&b), Err(Bad), "no such spot");
        let mut b = ServerMsg::DailyGhosts(vec![GhostRow { kind: GhostKind::MyBest, name: String::new(), colour: [0; 3], ms: 1, official: true, place: 1 }]).encode();
        assert_eq!(ServerMsg::decode(&b).map(|_| ()), Ok(()));
        b[2] = 2;
        assert_eq!(ServerMsg::decode(&b), Err(Bad), "no such ghost");
        // more ghosts than there are, or more cars than a race and the ghosts
        let mut b = ServerMsg::DailyGhosts(vec![]).encode();
        b[1] = GHOSTS as u8 + 1;
        assert_eq!(ServerMsg::decode(&b), Err(Bad));
        let mut b = ServerMsg::States(vec![]).encode();
        b[1] = STATES_MAX as u8 + 1;
        assert_eq!(ServerMsg::decode(&b), Err(Bad));
        assert_eq!((GhostKind::Leader.slot(), GhostKind::MyBest.slot()), (8, 9));
        // the room's id is never a session's, and the name fits the list
        assert_eq!(DAILY_ID, 0);
        assert!(DAILY_NAME.chars().count() <= SESSION_NAME_CHARS);
    }

    #[test]
    fn fingerprints_compare_what_both_sides_have() {
        let (a, none) = (fp(3), Fingerprint::default());
        assert!(a.reported() && !none.reported());
        assert_eq!((a.track(0), a.track(9), a.car(0), a.car(15)), (0, 0, 0, 0));
        assert!(a.has_car(14) && none.has_car(14));
        // an install without the patch 3.0 cars: the same game otherwise
        let mut plain = a;
        plain.cars[10..].fill(0);
        assert!(!plain.has_car(11) && plain.has_car(10));
        assert!(plain.same_as(&a) && a.same_as(&plain) && plain.same_files(&a, 2, 12));
        let mut track = a;
        track.tracks[1] ^= 4;
        assert!(!track.same_as(&a) && !track.same_files(&a, 2, 1) && track.same_files(&a, 3, 1));
        let mut car = a;
        car.cars[4] ^= 4;
        assert!(!car.same_as(&a) && !car.same_files(&a, 2, 5) && car.same_files(&a, 2, 6));
        assert!(!Fingerprint { tune: 8, ..a }.same_as(&a));
        assert_eq!(ClientMsg::Hello { version: String::new(), name: String::new(), colour: [0; 3], fp: a, horn: String::new(), key: NO_KEY }.encode().len(), 1 + 2 + 2 + 3 + Fingerprint::BYTES + 2 + KEY_BYTES);
    }
}
