//! Network races on a game's side (#7 phase 3, our design; the original's DirectPlay protocol is not reused).
//! `NetPlayer` is one player's whole connection: it connects, opens or finds the session, readies up once, answers the
//! loading barrier, keeps the race clock on the server's, trades car states and reports laps and the finish; the
//! results come from the server. The game (`bin/motorhead/net.rs`) and the headless bot (`motornetbot`) share it, so
//! the race logic exists once. The shape follows `motor_net::fake::FakeRacer`, with a real `Race` in place of the
//! scripted circle.
//!
//! Per frame: `poll(now_ms)` on every screen (the notes say what to do: load, show the results, give up), then, while
//! a race is loaded, `race_frame(race, now_ms, dt)` before the race's own step, which takes the dt it returns.

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use motor_data::mde::CarState;
use motor_net::client::{Client, Event, Identity};
use motor_net::proto::*;
use motor_net::tape::Tape;
use motor_net::transport::LinkOptions;
use motor_sim::netcar::{NetCar, NetSample, NET_GHOST_PING, NET_SEND_HZ};
use motor_sim::replay::GhostPose;
use motor_sim::session::COUNTDOWN;
use motor_sim::Race;

motor_tune::tunable! {
    /// A race clock this far off the server's is set straight to it instead of being slewed (a hitch, a debugger,
    /// the first frames after the start time arrives).
    /// range: 50..2000
    /// unit: ms
    /// area: Multiplayer/Clock
    pub NET_CLOCK_SNAP_MS: f32 = 250.0;
    /// How much faster or slower than real time a race clock may run while it catches up with the server's, as a
    /// share of the frame.
    /// range: 0..0.5
    /// area: Multiplayer/Clock
    pub NET_CLOCK_SLEW: f32 = 0.1;
}

/// How often the browser is asked again while the session is not listed yet.
const LIST_EVERY_MS: u64 = 500;
/// States kept between two `race_frame`s (a frame that does not step the race, such as a pause screen).
const INBOX_MAX: usize = 256;

/// A car passes through the others again once its ping is back under this share of `NET_GHOST_PING`.
const GHOST_OFF: f32 = 0.8;

/// #578: a best-lap ghost whose newest state is this much older than the time it is drawn at is hidden: its lap is
/// over (the server sends nothing after a tape's end until the next lap; while it runs, a state every
/// `tape::TAPE_GAP_MS`).
const TAPE_STALE_MS: f64 = 300.0;

static FINGERPRINT: OnceLock<Fingerprint> = OnceLock::new();

/// What this game races with (#7 phase 6c): the hashes of the install's tracks and cars and of the changed physics
/// tunables, which the server compares between the players of a session. Computed once, on first use, from the files
/// of `root`; the first call reads them (a moment), so `fingerprint_warm` starts it on a thread when the Multi page
/// opens.
pub fn fingerprint(root: &Path) -> Fingerprint {
    *FINGERPRINT.get_or_init(|| {
        let h = motor_sim::fingerprint::compute(root);
        Fingerprint { tune: h.tune, tracks: h.tracks, cars: h.cars }
    })
}

/// Start `fingerprint` on a thread, so that the call that needs it finds it done.
pub fn fingerprint_warm(root: &Path) {
    if FINGERPRINT.get().is_none() {
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            fingerprint(&root);
        });
    }
}

/// A link that is too slow for cars to hit each other: above `limit`, and once it is, until it is back under
/// `GHOST_OFF` of it (so a ping hovering at the limit does not make the car flicker between solid and not).
pub fn too_slow(was: bool, ping_ms: f32, limit: f32) -> bool {
    if was { ping_ms >= limit * GHOST_OFF } else { ping_ms > limit }
}

/// A car sample as the wire carries it: the `.MDE` block quantises the angles and springs (`CarState::write`).
pub fn to_body(s: &NetSample) -> StateBody {
    let mut block = Vec::with_capacity(MDE_BYTES);
    s.state.write(&mut block);
    let mut b = [0u8; MDE_BYTES];
    b.copy_from_slice(&block[..MDE_BYTES]);
    StateBody {
        clock_ms: s.clock_ms,
        block: b,
        vel: s.vel.to_array(),
        ang: s.ang.to_array(),
        respawns: s.respawns as u8,
        lap: s.lap.min(255) as u8,
        keys: s.keys.min(u32::from(u16::MAX)) as u16,
        finished_ms: s.finished_ms,
    }
}

/// The other way; `respawns` is the full counter (`Respawns`), the body only has its low byte. `None` for a body
/// whose block does not decode (the server already dropped those with NaN in them).
pub fn from_body(b: &StateBody, respawns: u32) -> Option<NetSample> {
    Some(NetSample {
        state: CarState::parse(&b.block).ok()?,
        vel: b.vel.into(),
        ang: b.ang.into(),
        clock_ms: b.clock_ms,
        respawns,
        lap: u32::from(b.lap),
        keys: u32::from(b.keys),
        finished_ms: b.finished_ms,
    })
}

/// A respawn counter rebuilt from its wrapped low byte: every change of the byte counts (`NetCar` looks for changes
/// only), so 256 respawns between two received samples are the only thing it misses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Respawns {
    last: Option<u8>,
    count: u32,
}

impl Respawns {
    pub fn see(&mut self, byte: u8) -> u32 {
        match self.last {
            None => self.count = u32::from(byte),
            Some(l) => self.count = self.count.wrapping_add(u32::from(byte.wrapping_sub(l))),
        }
        self.last = Some(byte);
        self.count
    }
}

/// #578: the time a weekly run's best-lap ghosts are drawn at: the shared race clock (`Race::net_clock_ms`, which their
/// states carry) at the view time, up to a tick behind it as the other cars (#374). Not `demo::view_ms`: the demo
/// clock runs from the countdown's start.
pub fn tape_view_ms(race: &Race) -> f64 {
    race.net_clock_ms() - f64::from(race.view_lag()) * 1000.0
}

/// #554: how often a running race rewrites its seat file, ms.
const SEAT_TOUCH_MS: u64 = 5_000;

/// #554: a seat file older than this is not worth a rejoin: the longest hold the server can be set to (300 s) and the time
/// between two writes.
pub const SEAT_FRESH_MS: u64 = 310_000;

/// Who the player is and what they want: the debug flags of the game and the bot (`--net-*`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetPlan {
    pub server: SocketAddr,
    /// open the session (with track, laps and min_players) instead of joining it from the browser
    pub create: bool,
    pub session: String,
    pub password: String,
    /// the game's numbers (`--track`, `--car`)
    pub track: u8,
    pub laps: u8,
    pub min_players: u8,
    pub car: u8,
    /// a created session's weather (#638, `--net-weather`)
    pub weather: WeatherPick,
    /// a worse link, for tests (`--net-lag`, `--net-loss`)
    pub link: LinkOptions,
    /// the lobby drives the connection (#7 phase 5): after the welcome it only browses, `Sessions` notes come, and
    /// `create_session` / `join_session` start the session; a refused request leaves the connection as it is
    pub manual: bool,
    /// #554: come back into a running race after a restart: after the welcome the connection asks for this seat
    /// (`Rejoin`) instead of creating or finding a session; `server` is the seat's
    pub rejoin: Option<SeatFile>,
    /// #554: keep the seat file here while a race runs (`SeatFile`): written when a race loads, removed at its results,
    /// a leave (`close`), a kick, the loading barrier's drop or a refused rejoin. A game that vanishes leaves it behind.
    pub seat_file: Option<PathBuf>,
    /// #578: enter the weekly room (`DAILY_ID`) instead of a session; a plan's player (not manual) then starts one run
    /// by itself (`--net-daily`), as it readies up for one race
    pub daily: bool,
}

/// #578 (our design): the weekly room as this game knows it. The card and the tables come outside the room too.
#[derive(Debug, Clone, Default)]
pub struct DailyView {
    /// the challenge as the server sees this player (`DailySummary`)
    pub card: Option<DailyCard>,
    /// a member of the room: its last `DailyRoster` lists this player
    pub member: bool,
    /// the members in the order they came (the last whole `DailyRoster`)
    pub roster: Vec<RosterRow>,
    roster_next: Vec<RosterRow>,
    /// the 8 seats; the index is the grid slot of a run
    pub seats: Vec<SeatRow>,
    /// the newest page of each table that came
    pub tables: Vec<TablePage>,
    /// the best-lap ghosts of this player's run (`DailyGhosts`)
    pub ghosts: Vec<GhostRow>,
    /// how the last run ended
    pub run_over: Option<RunResult>,
}

impl DailyView {
    /// The newest page of `kind` that came.
    pub fn table(&self, kind: TableKind) -> Option<&TablePage> {
        self.tables.iter().find(|t| t.kind == kind)
    }

    /// The row of `ghost` in this player's run.
    pub fn ghost(&self, kind: GhostKind) -> Option<&GhostRow> {
        self.ghosts.iter().find(|g| g.kind == kind)
    }
}

/// #578 (our design): a best-lap ghost of a weekly run (`LEADER_SLOT`, `MY_BEST_SLOT`), a car of no racer posed from its
/// states like a network car. The server starts its lap again at the line of each timed lap, so a state after it was
/// hidden starts a fresh `NetCar` (no blend from where the last lap ended).
#[derive(Debug, Clone)]
struct TapeGhost {
    net: NetCar,
    /// metres rolled, for the wheels' turn
    roll: f32,
    last_t: Option<f64>,
    /// hidden: its lap is over (`TAPE_STALE_MS`)
    stale: bool,
}

impl TapeGhost {
    fn new(ride: f32) -> TapeGhost {
        TapeGhost { net: NetCar::new(ride), roll: 0.0, last_t: None, stale: false }
    }

    fn push(&mut self, s: NetSample) {
        if self.stale {
            self.net.restart();
            (self.stale, self.last_t) = (false, None);
        }
        self.net.push(s);
    }

    /// Where the ghost is at race time `t`; `None` once its lap is over (or before its first state).
    fn pose(&mut self, t: f64) -> Option<GhostPose> {
        let newest = self.net.latest()?.clock_ms;
        let p = self.net.pose_at(t).filter(|p| !p.held && newest >= t - TAPE_STALE_MS);
        let Some(p) = p else {
            self.stale = true;
            return None;
        };
        let dt = self.last_t.map_or(0.0, |l| ((t - l) / 1000.0).max(0.0) as f32);
        self.roll += p.vel.length() * dt;
        self.last_t = Some(t);
        Some(GhostPose { clock_ms: t, pos: p.pos, rot: p.rot, wheel_ext: p.state.spring, steer_smooth: p.state.steer, roll: self.roll })
    }
}

/// #554 (our design): the seat of a running race, kept beside settings.cfg (`rejoin.cfg`) so that a restarted game can
/// take it back (`NetPlan::rejoin`). Plain `Key value` lines: `Server` (address:port), `Session`, `Token` (the server's
/// `Seat` token), `Player` (the id the player had).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatFile {
    pub server: SocketAddr,
    pub session: SessionId,
    pub token: u64,
    pub player: PlayerId,
}

impl SeatFile {
    pub fn text(&self) -> String {
        format!("# Motorhead: the seat in a running multiplayer race, for a rejoin after a restart\nServer {}\nSession {}\nToken {}\nPlayer {}\n", self.server, self.session, self.token, self.player)
    }

    pub fn parse(text: &str) -> Result<SeatFile, String> {
        let (mut server, mut session, mut token, mut player) = (None, None, None, None);
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (k, v) = line.split_once(char::is_whitespace).map_or((line, ""), |(k, v)| (k, v.trim()));
            let bad = || format!("bad {k} {v}");
            match k {
                "Server" => server = Some(v.parse::<SocketAddr>().map_err(|_| bad())?),
                "Session" => session = Some(v.parse::<SessionId>().map_err(|_| bad())?),
                "Token" => token = Some(v.parse::<u64>().map_err(|_| bad())?),
                "Player" => player = Some(v.parse::<PlayerId>().map_err(|_| bad())?),
                _ => {}
            }
        }
        match (server, session, token, player) {
            (Some(server), Some(session), Some(token), Some(player)) => Ok(SeatFile { server, session, token, player }),
            _ => Err("Server, Session, Token and Player are needed".into()),
        }
    }

    /// The seat in `path` if the file was written within `SEAT_FRESH_MS`: an older (or unreadable) one is removed, its seat is
    /// long gone. `None` when there is no file.
    pub fn read_fresh(path: &Path) -> Option<SeatFile> {
        let age = std::fs::metadata(path).ok()?.modified().ok()?.elapsed().unwrap_or_default();
        match SeatFile::read(path) {
            Ok(seat) if age.as_millis() as u64 <= SEAT_FRESH_MS => Some(seat),
            other => {
                if let Err(e) = other {
                    log::warn!(target: "net", "seat file: {e}");
                }
                SeatFile::remove(path);
                None
            }
        }
    }

    pub fn read(path: &Path) -> Result<SeatFile, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        SeatFile::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Written whole beside the file and renamed over it, so a crash while writing leaves the old seat or the new one.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(&tmp, path)
    }

    /// Gone (no file is fine).
    pub fn remove(path: &Path) {
        if let Err(e) = std::fs::remove_file(path) {
            if e.kind() != io::ErrorKind::NotFound {
                log::warn!(target: "net", "seat file {}: {e}", path.display());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetStage {
    Connecting,
    /// asking for the session list until the session shows up
    Browsing,
    InRoom,
    /// `StartLoading` came: the caller loads the race and says `loaded`
    Loading,
    /// loaded; from `StartAt` on the clock runs
    Racing,
    /// the results are in
    Done,
    Gone(Reason),
}

/// One racer on the loading screen (#552): has the game loaded the race, or is it still at it, or is it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadMark {
    Loaded,
    Loading,
    Gone,
}

/// #637: where a server is, for the log (never its address): this machine, the local network or the internet.
pub fn server_kind(addr: &SocketAddr) -> &'static str {
    match addr.ip() {
        ip if ip.is_loopback() || ip.is_unspecified() => "this machine",
        std::net::IpAddr::V4(v4) if v4.is_private() || v4.is_link_local() => "the local network",
        std::net::IpAddr::V6(v6) if (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80 => "the local network",
        _ => "the internet",
    }
}

/// What the caller has to act on (or may log).
#[derive(Debug, Clone, PartialEq)]
pub enum NetNote {
    Connected { server_name: String },
    /// load this race; `me` is the own slot; `names` are the players' names and colours by slot, as the room was;
    /// `weather` the server's for every racer (#638, `Race::set_weather`)
    Load { track: u8, laps: u8, cars: Vec<u8>, me: usize, names: Vec<(String, [u8; 3])>, weather: motor_sim::Weather },
    /// #554: the `Load` just before is a rejoin into the running race: this car has `laps_done` laps. Once the race
    /// is loaded and its clock is the server's, `race_frame` puts the car where it was last seen.
    Rejoin { laps_done: u8 },
    /// GO is at this server time
    Start { go_ms: u64 },
    LapDone { slot: u8, lap: u8, ms: u32 },
    CarFinished { slot: u8, ms: u32 },
    /// another car lost its player (it passes through the others from now on)
    Out { slot: u8 },
    /// the server gave up on this player for this race (the loading barrier): back to the room
    OutSelf,
    Results(Vec<ResultRow>),
    /// a chat line; `from` = the sender's name and colour as the room has them, `None` = the server says it
    Chat { from: Option<(String, [u8; 3])>, text: String },
    /// the session list, whole (manual plans only): every `LIST_EVERY_MS` while browsing
    Sessions(Vec<SessionEntry>),
    /// a request was refused; for a join by the plan this is the end, for a manual plan the connection stays
    Refused(Reason),
    /// manual plans: the player is out of the session (its own `leave_session` is `Reason::Left`; the owner's kick or
    /// the session's end are others) and browses again; the connection stays
    LeftRoom(Reason),
    /// the server kept a recording of the race that just ended (#412, after `Results`): `fetch_tape` asks for it
    TapeReady { id: u32, bytes: u32 },
    /// `got` of `total` bytes of recording `id` have come
    TapeProgress { id: u32, got: usize, total: usize },
    /// recording `id`, decoded; `own` is this player's slot in it (a header's player)
    Tape { id: u32, tape: Box<Tape>, own: usize },
    /// recording `id` did not come, or does not read
    TapeFailed(u32),
    /// this game has heard nothing from the server for a couple of seconds (true) or hears it again (false): the
    /// connection is held and looks for its way back, the race goes on
    Stalled(bool),
    /// the connection is over
    Gone(Reason),
    /// #578: this player's weekly run is over (the run's race ends: the results)
    RunOver(RunResult),
}

impl NetNote {
    /// #637: the note's kind, for the log (names, chat and addresses stay out of it).
    pub fn kind(&self) -> &'static str {
        match self {
            NetNote::Connected { .. } => "connected",
            NetNote::Load { .. } => "load",
            NetNote::Rejoin { .. } => "rejoin",
            NetNote::Start { .. } => "start",
            NetNote::LapDone { .. } => "lap done",
            NetNote::CarFinished { .. } => "car finished",
            NetNote::Out { .. } => "car out",
            NetNote::OutSelf => "out self",
            NetNote::Results(_) => "results",
            NetNote::Chat { .. } => "chat",
            NetNote::Sessions(_) => "session list",
            NetNote::Refused(_) => "refused",
            NetNote::LeftRoom(_) => "left room",
            NetNote::TapeReady { .. } => "tape ready",
            NetNote::TapeProgress { .. } => "tape progress",
            NetNote::Tape { .. } => "tape",
            NetNote::TapeFailed(_) => "tape failed",
            NetNote::Stalled(_) => "stalled",
            NetNote::Gone(_) => "gone",
            NetNote::RunOver(_) => "run over",
        }
    }
}

pub struct NetPlayer {
    client: Client,
    plan: NetPlan,
    stage: NetStage,
    grid: Vec<GridSlot>,
    me: Option<usize>,
    laps: u8,
    go_ms: Option<u64>,
    readied: bool,
    raced: bool,
    next_list_ms: u64,
    /// the `Sessions` messages of the list being received (a long list comes as several)
    listing: Vec<SessionEntry>,
    next_send_ms: u64,
    sent_laps: u8,
    sent_finish: bool,
    inbox: Vec<(u8, [u8; STATE_BYTES])>,
    /// by slot: the player is out of the race (it passes through the others for good)
    gone: [bool; MAX_PLAYERS],
    /// by slot: the player's ping is over `NET_GHOST_PING` (with `GHOST_OFF`'s hysteresis), and this game's own
    slow: [bool; MAX_PLAYERS],
    own_slow: bool,
    respawns: [Respawns; MAX_PLAYERS],
    /// the last recording the server offered: id and bytes (`TapeReady`)
    tape: Option<(u32, u32)>,
    /// #412: switch recording on (this name) as the room opens, before the plan readies (the bot's `--record`)
    record: Option<String>,
    /// #554: a rejoin's `Resync`, applied by the first `race_frame` that has the server's clock
    resume: Option<Rejoined>,
    /// #554: `resume` was applied (`took_resume`)
    resumed: bool,
    /// #554: the seat file is written again at this local time (its age says the seat is still fresh)
    seat_touch_ms: u64,
    /// #578: the weekly room
    daily: DailyView,
    /// #578: the race loaded is a weekly run
    run: bool,
    /// #578: a plan's player asked for its one run
    run_asked: bool,
    /// #578, in a run: who drives each seat as this game shows it (0 = nobody), and the seats whose car starts again
    /// at the next `race_frame` (a new driver, or none)
    seat_player: [PlayerId; MAX_PLAYERS],
    seat_reset: [bool; MAX_PLAYERS],
    /// #578: the ISO week number of the run (only runs of the same week share its track)
    run_week: Option<u8>,
    /// #578: the run's best-lap ghosts by `GhostKind`
    tape_ghosts: [Option<TapeGhost>; GHOSTS],
}

/// #554: where a rejoining car resumes: the server's count of its laps and its newest state.
#[derive(Debug, Clone, Copy)]
struct Rejoined {
    progress: motor_sim::race::Resume,
    own: Option<StateBody>,
}

impl NetPlayer {
    /// A player on its own UDP socket.
    /// `fp` is what the game races with (`fingerprint`; all zero for a bot without game data); `horn` the picked horn's
    /// name, which the others play when this car honks (#560); `key` the player key (`player.key`, #578; `NO_KEY` for none).
    pub fn connect(plan: NetPlan, name: &str, colour: [u8; 3], horn: &str, fp: Fingerprint, key: PlayerKey) -> io::Result<NetPlayer> {
        let client = Client::connect(plan.server, Identity { fp, horn: horn.to_owned(), key, ..Identity::new(name, colour) }, plan.link)?;
        Ok(NetPlayer::new(client, plan))
    }

    /// A player on any client (the tests' in-memory network).
    pub fn new(client: Client, plan: NetPlan) -> NetPlayer {
        NetPlayer {
            client,
            plan,
            stage: NetStage::Connecting,
            grid: Vec::new(),
            me: None,
            laps: 0,
            go_ms: None,
            readied: false,
            raced: false,
            next_list_ms: 0,
            listing: Vec::new(),
            next_send_ms: 0,
            sent_laps: 0,
            sent_finish: false,
            inbox: Vec::new(),
            gone: [false; MAX_PLAYERS],
            slow: [false; MAX_PLAYERS],
            own_slow: false,
            respawns: [Respawns::default(); MAX_PLAYERS],
            tape: None,
            record: None,
            resume: None,
            resumed: false,
            seat_touch_ms: 0,
            daily: DailyView::default(),
            run: false,
            run_asked: false,
            seat_player: [0; MAX_PLAYERS],
            seat_reset: [false; MAX_PLAYERS],
            run_week: None,
            tape_ghosts: Default::default(),
        }
    }

    pub fn stage(&self) -> NetStage {
        self.stage
    }

    pub fn plan(&self) -> &NetPlan {
        &self.plan
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The own grid slot of the race being loaded or run.
    pub fn me(&self) -> Option<usize> {
        self.me
    }

    /// Nothing heard from the server for a couple of seconds (`NetNote::Stalled`): the game is reconnecting.
    pub fn stalled(&self) -> bool {
        self.client.stalled()
    }

    /// #578: the weekly room as this game knows it.
    pub fn daily(&self) -> &DailyView {
        &self.daily
    }

    /// #578: the race loaded (or last loaded) is a weekly run.
    pub fn run(&self) -> bool {
        self.run
    }

    /// #578, manual plans: enter the weekly room (`DailyRoster` comes back, or `Refused`).
    pub fn join_daily(&mut self) {
        self.client.send(ClientMsg::JoinSession { id: DAILY_ID, password: String::new(), car: self.plan.car });
    }

    /// #578, in the weekly room: a run (`StartLoading` when a seat is free, else a place in the queue; or `Refused`).
    pub fn start_run(&mut self) {
        self.client.send(ClientMsg::StartRun);
    }

    /// #578: end the run (its lap in progress still uses its attempt); `RunOver` comes back.
    pub fn end_run(&mut self) {
        self.client.send(ClientMsg::EndRun);
    }

    /// #578: page `page` of a weekly table (`DailyTable` comes back, and again when it changes while in the room).
    pub fn ask_table(&mut self, kind: TableKind, page: u16) {
        self.client.send(ClientMsg::DailyTable { kind, page });
    }

    /// #578: the run's best-lap ghosts at race time `t` (the time the cars are drawn at: `tape_view_ms`), with their
    /// kind; a ghost whose lap is over is left out until its next lap.
    pub fn tape_poses(&mut self, t: f64) -> Vec<(GhostKind, GhostPose)> {
        if !self.run {
            return Vec::new();
        }
        GhostKind::ALL.iter().zip(self.tape_ghosts.iter_mut()).filter_map(|(&k, g)| Some((k, g.as_mut()?.pose(t)?))).collect()
    }

    /// The horn the player in grid slot `slot` picked (`RoomPlayer::horn`; None when it said none or left, #560; in a
    /// weekly run the seat's, #578).
    pub fn horn_of(&self, slot: usize) -> Option<&str> {
        if self.run {
            let row = self.daily.seats.get(slot).filter(|r| r.player != 0 && Some(&r.player) == self.seat_player.get(slot))?;
            return (!row.horn.is_empty()).then_some(row.horn.as_str());
        }
        let g = self.grid.get(slot)?;
        let p = self.client.room()?.players.iter().find(|p| p.id == g.player)?;
        (!p.horn.is_empty()).then_some(p.horn.as_str())
    }

    /// GO's server time, once `StartAt` came.
    pub fn go_ms(&self) -> Option<u64> {
        self.go_ms
    }

    /// The loading barrier by grid slot (#552): this game once it has said `loaded`, the others by the room's
    /// `LOADED` flag (the server sends a room whenever somebody loads). A player who is not in the room any more,
    /// or whose seat the server gave up (`Out`), is `Gone`. Once the start is set everybody that is left has loaded.
    pub fn load_marks(&self) -> Vec<LoadMark> {
        // #578: a weekly run waits for nobody: the others are on the track already, or their seats are empty
        if self.run {
            let me = if self.stage == NetStage::Loading { LoadMark::Loading } else { LoadMark::Loaded };
            return (0..self.grid.len()).map(|s| if Some(s) == self.me { me } else { LoadMark::Gone }).collect();
        }
        let room = self.client.room();
        self.grid
            .iter()
            .enumerate()
            .map(|(slot, g)| {
                let member = room.and_then(|r| r.players.iter().find(|p| p.id == g.player));
                if self.gone.get(slot).copied().unwrap_or(false) || member.is_none() {
                    LoadMark::Gone
                } else if self.me == Some(slot) && self.stage != NetStage::Loading || self.go_ms.is_some() || member.is_some_and(|p| p.loaded()) {
                    LoadMark::Loaded
                } else {
                    LoadMark::Loading
                }
            })
            .collect()
    }

    /// The race clock by the server's (ms since GO), once the start time and the clock estimate are known.
    pub fn race_clock(&self, now_ms: u64) -> Option<f64> {
        Some(self.client.server_now_ms(now_ms)? - self.go_ms? as f64)
    }

    /// Leave: the server is told, which counts as having left the race.
    pub fn close(&mut self, now_ms: u64) {
        self.client.close(now_ms);
        self.forget_seat();
        if !matches!(self.stage, NetStage::Gone(_)) {
            self.stage = NetStage::Gone(Reason::Left);
        }
    }

    /// Manual plans: ask for the session list again at once (it is asked every `LIST_EVERY_MS` while browsing).
    pub fn refresh(&mut self) {
        self.next_list_ms = 0;
    }

    /// Manual plans: open a session on the server and sit in its room (`Room` comes back, or `Refused`). `strict`:
    /// only games with the creator's track and car files and physics tuning may join. `extra_cars` (#705): the patch 3.0
    /// cars may be picked in it. `weather` (#638): the races' weather.
    #[allow(clippy::too_many_arguments)]
    pub fn create_session(&mut self, name: &str, password: &str, track: u8, laps: u8, min_players: u8, car: u8, strict: bool, extra_cars: bool, weather: WeatherPick) {
        self.plan.car = car;
        self.client.send(ClientMsg::CreateSession { name: name.to_owned(), password: password.to_owned(), track, laps, min_players, car, strict, extra_cars, weather });
    }

    /// Manual plans: join the session `id` of the last list.
    pub fn join_session(&mut self, id: SessionId, password: &str, car: u8) {
        self.plan.car = car;
        self.client.send(ClientMsg::JoinSession { id, password: password.to_owned(), car });
    }

    /// Manual plans, in a room: leave the session and browse again (`LeftRoom(Reason::Left)` comes back).
    pub fn leave_session(&mut self) {
        self.client.send(ClientMsg::LeaveSession);
    }

    /// The owner of the room: remove a player (`NotOwner` / `BadValue` come back as a refusal; the player gets
    /// `Left(Kicked)`, and the room does not take that address again).
    pub fn kick(&mut self, player: PlayerId) {
        self.client.send(ClientMsg::Kick(player));
    }

    /// The owner of the room, in any phase: the password of the room, empty for none. The ones inside stay; the
    /// room gets the line "PASSWORD CHANGED" / "PASSWORD REMOVED".
    pub fn set_password(&mut self, password: &str) {
        self.client.send(ClientMsg::SetPassword(password.chars().take(PASSWORD_CHARS).collect()));
    }

    /// In a room (the server refuses it during a race): ready, or not ready.
    pub fn set_ready(&mut self, on: bool) {
        self.client.send(ClientMsg::SetReady(on));
    }

    /// In a room, while not ready: the car (the game's `id`).
    pub fn set_car(&mut self, car: u8) {
        self.plan.car = car;
        self.client.send(ClientMsg::SetCar(car));
    }

    /// The owner of the room: the track (`.trk` number) and the laps. Everybody becomes un-ready.
    pub fn set_track(&mut self, track: u8) {
        self.client.send(ClientMsg::SetTrack(track));
    }

    pub fn set_laps(&mut self, laps: u8) {
        self.client.send(ClientMsg::SetLaps(laps));
    }

    /// The owner of the room, in the Lobby: record the next race (`Some(name)`, the name may be empty) or not (`None`).
    /// Everybody becomes un-ready (#412).
    pub fn set_record(&mut self, name: Option<&str>) {
        self.client.send(ClientMsg::SetRecord(name.map(|n| n.chars().take(RECORD_NAME_CHARS).collect())));
    }

    /// The owner of the room, in the Lobby: allow or keep out the patch 3.0 cars (#705). Everybody becomes un-ready.
    pub fn set_extra_cars(&mut self, on: bool) {
        self.client.send(ClientMsg::SetExtraCars(on));
    }

    /// The owner of the room, in the Lobby: the races' weather (#638). Everybody becomes un-ready.
    pub fn set_weather(&mut self, pick: WeatherPick) {
        self.client.send(ClientMsg::SetWeather(pick));
    }

    /// A player on a plan: switch recording on with this name when the room opens, before it readies (it has to be the
    /// owner, so the one that creates the session). Used by the bot.
    pub fn record_on_open(&mut self, name: &str) {
        self.record = Some(name.to_owned());
    }

    /// The recording of the last race (`NetNote::TapeReady`), if the server offered one.
    pub fn tape_offer(&self) -> Option<(u32, u32)> {
        self.tape
    }

    /// Ask the server for the recording it offered; `TapeProgress` notes, then `Tape` or `TapeFailed`. False when
    /// there is none to ask for.
    pub fn fetch_tape(&mut self) -> bool {
        let Some((id, _)) = self.tape else { return false };
        self.client.fetch_tape(id);
        true
    }

    /// A recording is coming in: its id and the bytes so far.
    pub fn fetching(&self) -> Option<(u32, usize)> {
        self.client.fetching()
    }

    /// A chat line to the room (the server cuts it at `CHAT_CHARS`).
    pub fn say(&mut self, text: &str) {
        self.client.send(ClientMsg::Chat(text.chars().take(CHAT_CHARS).collect()));
    }

    /// The race is loaded (the loading barrier).
    pub fn loaded(&mut self) {
        if self.stage == NetStage::Loading {
            self.client.send(ClientMsg::Loaded);
            self.stage = NetStage::Racing;
        }
    }

    /// Once per frame on every screen.
    pub fn poll(&mut self, now_ms: u64) -> Vec<NetNote> {
        let mut notes = Vec::new();
        for ev in self.client.poll(now_ms) {
            self.on_event(now_ms, ev, &mut notes);
        }
        if self.stage == NetStage::Browsing && now_ms >= self.next_list_ms {
            self.next_list_ms = now_ms + LIST_EVERY_MS;
            self.client.send(ClientMsg::ListSessions);
        }
        // the lobby's race is over and the room is back in its lobby phase: the room again (whichever of the results
        // and the room reached this game first)
        if self.plan.manual && self.stage == NetStage::Done && self.client.room().is_some_and(|r| r.phase == Phase::Lobby) {
            self.stage = NetStage::InRoom;
        }
        notes
    }

    fn on_event(&mut self, now_ms: u64, ev: Event, notes: &mut Vec<NetNote>) {
        match ev {
            Event::Connected { server_name, .. } => {
                let p = &self.plan;
                if let Some(seat) = p.rejoin {
                    // #554: the seat of the race this game was in before its restart
                    self.client.send(ClientMsg::Rejoin { id: seat.session, token: seat.token });
                } else if p.manual {
                    (self.stage, self.next_list_ms) = (NetStage::Browsing, now_ms);
                } else if p.daily {
                    // #578: the weekly room; its `DailyRoster` says this player is in
                    self.client.send(ClientMsg::JoinSession { id: DAILY_ID, password: String::new(), car: p.car });
                } else if p.create {
                    self.client.send(ClientMsg::CreateSession { name: p.session.clone(), password: p.password.clone(), track: p.track, laps: p.laps, min_players: p.min_players, car: p.car, strict: false, extra_cars: true, weather: p.weather });
                } else {
                    (self.stage, self.next_list_ms) = (NetStage::Browsing, now_ms);
                }
                notes.push(NetNote::Connected { server_name });
            }
            Event::Disconnected(why) => {
                if !matches!(self.stage, NetStage::Gone(_)) {
                    self.stage = NetStage::Gone(why);
                    notes.push(NetNote::Gone(why));
                }
            }
            // the connection is held and finds its own way back: the game shows "Reconnecting" meanwhile
            Event::Stalled(on) => notes.push(NetNote::Stalled(on)),
            Event::Msg(msg) => self.on_msg(msg, notes),
            // a recorded race (#412)
            Event::TapeProgress { id, got, total } => notes.push(NetNote::TapeProgress { id, got, total }),
            Event::Tape { id, data } => match Tape::decode(&data) {
                Ok(tape) => {
                    // the own slot: the car of this player, else the grid slot of the race it raced
                    let me = self.client.player();
                    let own = tape.cars.iter().position(|c| Some(c.player) == me).or(self.me).unwrap_or(0);
                    notes.push(NetNote::Tape { id, tape: Box::new(tape), own });
                }
                Err(_) => notes.push(NetNote::TapeFailed(id)),
            },
            Event::TapeFailed(id) => notes.push(NetNote::TapeFailed(id)),
        }
    }

    fn on_msg(&mut self, msg: ServerMsg, notes: &mut Vec<NetNote>) {
        match msg {
            ServerMsg::Sessions { last, entries } => {
                if self.plan.manual {
                    // #578: the weekly room gets its own card (phase 6); until then the browser does not list it
                    self.listing.extend(entries.into_iter().filter(|e| e.id != DAILY_ID));
                    if last {
                        notes.push(NetNote::Sessions(std::mem::take(&mut self.listing)));
                    }
                } else if let (NetStage::Browsing, Some(e)) = (self.stage, entries.iter().find(|e| e.id != DAILY_ID && e.name == self.plan.session)) {
                    self.client.send(ClientMsg::JoinSession { id: e.id, password: self.plan.password.clone(), car: self.plan.car });
                }
            }
            ServerMsg::Room(room) => {
                if matches!(self.stage, NetStage::Connecting | NetStage::Browsing) {
                    self.stage = NetStage::InRoom;
                }
                // the flags' players ready up once by themselves, one race per connection; the lobby's player does it
                // with `set_ready`
                if !self.plan.manual && room.phase == Phase::Lobby && !self.readied && !self.raced {
                    // #412: recording un-readies everybody, so it goes first
                    if let Some(name) = self.record.take() {
                        self.set_record(Some(&name));
                    }
                    self.readied = true;
                    self.client.send(ClientMsg::SetReady(true));
                }
            }
            ServerMsg::Refuse(why) => {
                notes.push(NetNote::Refused(why));
                // #554: the seat is not held any more (or not for this game's data): there is nothing to come back to
                if self.plan.rejoin.is_some() && self.stage == NetStage::Connecting {
                    self.plan.rejoin = None;
                    self.forget_seat();
                }
                // a create or join by the plan that fails leaves nothing to wait for; the lobby asks again. #578: so does a
                // plan's run that is refused (no attempts left)
                let run_refused = self.plan.daily && self.stage == NetStage::InRoom && self.run_asked && !self.raced;
                if !self.plan.manual && (matches!(self.stage, NetStage::Connecting | NetStage::Browsing) || run_refused) {
                    self.stage = NetStage::Gone(why);
                    notes.push(NetNote::Gone(why));
                }
            }
            ServerMsg::Left(why) if self.plan.manual => {
                self.forget_seat();
                self.daily.member = false;
                (self.stage, self.next_list_ms) = (NetStage::Browsing, 0);
                notes.push(NetNote::LeftRoom(why));
            }
            ServerMsg::Left(why) => {
                self.forget_seat();
                self.stage = NetStage::Gone(why);
                notes.push(NetNote::Gone(why));
            }
            ServerMsg::Chat { from, text } => {
                // #578: in the weekly room there is no `Room`: the sender is on its roster
                let from = from.map(|id| {
                    let room = self.client.room().and_then(|r| r.players.iter().find(|p| p.id == id).map(|p| (p.name.clone(), p.colour)));
                    let daily = || self.daily.roster.iter().find(|r| r.id == id).map(|r| (r.name.clone(), r.colour));
                    room.or_else(daily).unwrap_or_else(|| (format!("#{id}"), [255; 3]))
                });
                notes.push(NetNote::Chat { from, text });
            }
            ServerMsg::StartLoading { track, laps, weather, grid } => {
                let Some(me) = grid.iter().position(|g| Some(g.player) == self.client.player()) else { return };
                // #578: a member of the weekly room loads its run: no `Room` here, the seats name the drivers
                self.run = self.daily.member;
                let room = self.client.room();
                let names = if self.run {
                    grid.iter().enumerate().map(|(s, g)| self.daily.seats.get(s).filter(|r| g.player != 0 && r.player == g.player).map_or_else(|| (String::new(), [255; 3]), |r| (r.name.clone(), r.colour))).collect()
                } else {
                    grid.iter()
                        .map(|g| room.and_then(|r| r.players.iter().find(|p| p.id == g.player)).map_or_else(|| (format!("Player {}", g.player), [255; 3]), |p| (p.name.clone(), p.colour)))
                        .collect()
                };
                self.seat_player = std::array::from_fn(|s| grid.get(s).map_or(0, |g| g.player));
                self.seat_reset = [false; MAX_PLAYERS];
                (self.run_week, self.tape_ghosts) = (None, Default::default());
                self.daily.ghosts.clear();
                notes.push(NetNote::Load { track, laps, cars: grid.iter().map(|g| g.car).collect(), me, names, weather: sim_weather(weather) });
                (self.grid, self.me, self.laps, self.go_ms) = (grid, Some(me), laps, None);
                (self.sent_laps, self.sent_finish, self.raced) = (0, false, true);
                self.inbox.clear();
                self.tape = None;
                (self.gone, self.slow, self.own_slow) = ([false; MAX_PLAYERS], [false; MAX_PLAYERS], false);
                self.respawns = [Respawns::default(); MAX_PLAYERS];
                self.resume = None;
                self.stage = NetStage::Loading;
                self.keep_seat();
            }
            ServerMsg::Resync { player, track, laps, weather, go_ms, cars, own } => self.on_resync(player, (track, laps, weather), go_ms, &cars, own, notes),
            ServerMsg::StartAt { go_ms } => {
                self.go_ms = Some(go_ms);
                notes.push(NetNote::Start { go_ms });
            }
            ServerMsg::States(list) => {
                if self.inbox.len() + list.len() > INBOX_MAX {
                    let drop = (self.inbox.len() + list.len() - INBOX_MAX).min(self.inbox.len());
                    self.inbox.drain(..drop);
                }
                self.inbox.extend(list);
            }
            ServerMsg::LapDone { slot, lap, ms } => notes.push(NetNote::LapDone { slot, lap, ms }),
            ServerMsg::CarFinished { slot, ms } => notes.push(NetNote::CarFinished { slot, ms }),
            // #578: a run in another seat ended: its car goes
            ServerMsg::Out { slot } if self.run && usize::from(slot) < MAX_PLAYERS && Some(usize::from(slot)) != self.me => {
                let s = usize::from(slot);
                (self.seat_player[s], self.seat_reset[s], self.gone[s]) = (0, true, true);
                notes.push(NetNote::Out { slot });
            }
            ServerMsg::Out { slot } => {
                if Some(usize::from(slot)) == self.me && matches!(self.stage, NetStage::Loading | NetStage::Racing) {
                    self.forget_seat();
                    self.stage = NetStage::InRoom;
                    notes.push(NetNote::OutSelf);
                } else {
                    if let Some(g) = self.gone.get_mut(usize::from(slot)) {
                        *g = true;
                    }
                    notes.push(NetNote::Out { slot });
                }
            }
            ServerMsg::Results(rows) => {
                if self.raced {
                    self.forget_seat();
                    self.stage = NetStage::Done;
                    notes.push(NetNote::Results(rows));
                }
            }
            ServerMsg::Welcome { .. } | ServerMsg::Pong { .. } => {}
            ServerMsg::TapeReady { id, bytes } => {
                self.tape = Some((id, bytes));
                notes.push(NetNote::TapeReady { id, bytes });
            }
            // the parts are the client's own (`Event::Tape*`)
            ServerMsg::TapePart { .. } | ServerMsg::TapeGone(_) => {}
            // #554: the seat token is the client's (`Client::seat`); the seat file is written when the race loads, which
            // after a rejoin is after the new token came
            ServerMsg::Seat { .. } => {}
            // #578: the weekly room (its screens are phase 6's)
            ServerMsg::DailySummary(card) => self.daily.card = Some(card),
            ServerMsg::DailyRoster { last, rows } => {
                self.daily.roster_next.extend(rows);
                if last {
                    self.on_roster();
                }
            }
            ServerMsg::DailySeats(rows) => {
                self.daily.seats = rows;
                self.seats_changed();
            }
            ServerMsg::DailyTable(page) => {
                self.daily.tables.retain(|t| t.kind != page.kind);
                self.daily.tables.push(page);
            }
            ServerMsg::DailyGhosts(rows) => {
                for (k, g) in GhostKind::ALL.iter().zip(self.tape_ghosts.iter_mut()) {
                    if !rows.iter().any(|r| r.kind == *k) {
                        *g = None;
                    }
                }
                self.daily.ghosts = rows;
            }
            ServerMsg::RunOver(run) => {
                self.daily.run_over = Some(run.clone());
                if self.run && matches!(self.stage, NetStage::Loading | NetStage::Racing) {
                    self.stage = NetStage::InRoom;
                }
                notes.push(NetNote::RunOver(run));
            }
        }
    }

    /// #578: a whole `DailyRoster` came: this player is in the room or not; a plan's player starts its one run (as it
    /// readies up for one race).
    fn on_roster(&mut self) {
        self.daily.roster = std::mem::take(&mut self.daily.roster_next);
        let me = self.client.player();
        let spot = self.daily.roster.iter().find(|r| Some(r.id) == me).map(|r| r.spot);
        self.daily.member = spot.is_some();
        if self.daily.member && matches!(self.stage, NetStage::Connecting | NetStage::Browsing) {
            self.stage = NetStage::InRoom;
        }
        if self.plan.daily && !self.plan.manual && spot == Some(DailySpot::Idle) && !self.run_asked && self.stage == NetStage::InRoom {
            self.run_asked = true;
            self.start_run();
        }
    }

    /// #578, in a run: the seats changed. A seat is driven when its player is not 0 and its run is of this run's week;
    /// a seat whose driver changed starts its car again at the next `race_frame`.
    fn seats_changed(&mut self) {
        let (Some(me), true) = (self.me, self.run) else { return };
        let mine = self.daily.seats.get(me).filter(|r| Some(r.player) == self.client.player()).map(|r| r.week);
        self.run_week = mine.or(self.run_week).or(self.daily.card.as_ref().map(|c| c.week));
        for (s, row) in self.daily.seats.iter().enumerate().take(MAX_PLAYERS) {
            if s == me {
                continue;
            }
            let who = if row.player != 0 && self.run_week.is_none_or(|w| w == row.week) { row.player } else { 0 };
            if who != self.seat_player[s] {
                (self.seat_player[s], self.seat_reset[s], self.gone[s]) = (who, true, who == 0);
            }
        }
    }

    /// #578, in a run, before the samples go in: the seats' cars start again where their driver changed, an empty seat
    /// (or one whose driver has sent nothing yet) is `vacant`, and the drivers' names and colours are the seats'.
    fn apply_seats(&mut self, race: &mut Race, me: usize) {
        for s in 0..race.racers.len().min(MAX_PLAYERS) {
            if s == me {
                continue;
            }
            if std::mem::take(&mut self.seat_reset[s]) {
                race.reset_net(s);
                self.respawns[s] = Respawns::default();
            }
            let who = self.seat_player[s];
            let r = &mut race.racers[s];
            r.vacant = who == 0 || r.net.as_ref().is_none_or(|n| n.latest().is_none());
            if let Some(row) = self.daily.seats.get(s).filter(|row| who != 0 && row.player == who) {
                if r.driver.name != row.name {
                    (r.driver.name, r.driver.nick) = (row.name.clone(), row.name.clone());
                }
                r.driver.colour = row.colour;
            }
        }
    }

    /// #554: this game is back in the race it was in before its restart: the race as `StartLoading` would give it, and
    /// where its car was (applied by `race_frame` once the race is loaded and on the server's clock). The server's
    /// laps are the truth; the keys of the last sample count only if it was on the lap after them (a lap crossed just
    /// before the crash and not reported is driven again).
    /// `race`: the track, the laps and the weather.
    fn on_resync(&mut self, player: PlayerId, race: (u8, u8, Weather), go_ms: Option<u64>, cars: &[ResyncCar], own: Option<[u8; STATE_BYTES]>, notes: &mut Vec<NetNote>) {
        let (track, laps, weather) = race;
        let Some(me) = cars.iter().position(|c| c.player == player) else { return };
        let mine = &cars[me];
        notes.push(NetNote::Load { track, laps, cars: cars.iter().map(|c| c.car).collect(), me, names: cars.iter().map(|c| (c.name.clone(), c.colour)).collect(), weather: sim_weather(weather) });
        notes.push(NetNote::Rejoin { laps_done: mine.laps });
        self.grid = cars.iter().map(|c| GridSlot { player: c.player, car: c.car }).collect();
        (self.me, self.laps, self.go_ms) = (Some(me), laps, go_ms);
        (self.sent_laps, self.sent_finish, self.raced, self.readied) = (mine.laps, mine.finished_ms.is_some(), true, true);
        self.inbox.clear();
        self.tape = None;
        (self.gone, self.slow, self.own_slow) = ([false; MAX_PLAYERS], [false; MAX_PLAYERS], false);
        for (g, c) in self.gone.iter_mut().zip(cars) {
            *g = !c.here;
        }
        self.respawns = [Respawns::default(); MAX_PLAYERS];
        let own = own.map(|b| StateBody::from_bytes(&b));
        let lap = u32::from(mine.laps) + 1;
        let progress = motor_sim::race::Resume {
            lap,
            keys: own.filter(|b| u32::from(b.lap) == lap).map_or(0, |b| u32::from(b.keys)),
            lap_start_ms: mine.last_lap_ms,
            last_lap_ms: (mine.laps == 1).then_some(mine.last_lap_ms),
            best_lap_ms: (mine.best_lap_ms > 0).then_some(mine.best_lap_ms),
        };
        self.resume = Some(Rejoined { progress, own });
        self.stage = NetStage::Loading;
        self.keep_seat();
        if let Some(go_ms) = go_ms {
            notes.push(NetNote::Start { go_ms });
        }
    }

    /// #554: the rejoined car was put back this frame (once per rejoin): the game's lap and checkpoint messages start from
    /// the car's new lap, not from the race's first.
    pub fn took_resume(&mut self) -> bool {
        std::mem::take(&mut self.resumed)
    }

    /// #554: the seat as it is now, for a restarted game (`SeatFile`; `None` outside a session).
    pub fn seat(&self) -> Option<SeatFile> {
        let (token, room, player) = (self.client.seat()?, self.client.room()?, self.client.player()?);
        Some(SeatFile { server: self.plan.server, session: room.id, token, player })
    }

    /// The plan's seat file (#554), written as the race loads. Not for a weekly run (#578): a run is never held for a rejoin.
    fn keep_seat(&self) {
        if self.run {
            return;
        }
        let (Some(path), Some(seat)) = (&self.plan.seat_file, self.seat()) else { return };
        if let Err(e) = seat.write(path) {
            log::warn!(target: "net", "seat file {}: {e}", path.display());
        }
    }

    /// The seat is given up or over: its file goes.
    fn forget_seat(&self) {
        if let Some(path) = &self.plan.seat_file {
            SeatFile::remove(path);
        }
    }

    /// #554: put the rejoined car where it was last seen, once the race clock is the server's. In a race that has not
    /// started yet the car stays on its grid slot.
    fn resume_car(race: &mut Race, me: usize, back: Rejoined) {
        if !race.started() {
            return;
        }
        let (at, respawns) = match back.own.and_then(|b| from_body(&b, u32::from(b.respawns))) {
            Some(s) => (glam::Vec3::from(s.state.pos), s.respawns),
            None => (race.racers[me].car.model_pos(), race.racers[me].respawns),
        };
        race.resume_net(me, at, respawns, &back.progress);
    }

    /// Once per frame while the race is loaded, before it steps: the other cars' samples go in, the own car's goes
    /// out at `NET_SEND_HZ`, laps and the finish are reported, and the race clock is kept on the server's. Returns
    /// the dt to step the race with: 0 while it waits for the start, else `dt` slewed by at most `NET_CLOCK_SLEW`.
    pub fn race_frame(&mut self, race: &mut Race, now_ms: u64, dt: f32) -> f32 {
        let Some(me) = self.me.filter(|_| self.stage == NetStage::Racing || self.stage == NetStage::Done) else { return dt };
        if self.run {
            self.apply_seats(race, me);
        }
        for (slot, bytes) in std::mem::take(&mut self.inbox) {
            let s = usize::from(slot);
            if s >= MAX_PLAYERS {
                // #578: a best-lap ghost of the run, on its own clock already (the server moved it)
                let body = StateBody::from_bytes(&bytes);
                let ride = race.racers.get(me).map_or(0.0, |r| r.car.p.ride_height());
                if let (true, Some(g), Some(sample)) = (self.run, self.tape_ghosts.get_mut(s - MAX_PLAYERS), from_body(&body, u32::from(body.respawns))) {
                    g.get_or_insert_with(|| TapeGhost::new(ride)).push(sample);
                }
                continue;
            }
            // #578: nothing of an empty seat (late states of a driver who left)
            if s == me || s >= race.racers.len() || (self.run && self.seat_player[s] == 0) {
                continue;
            }
            let body = StateBody::from_bytes(&bytes);
            let respawns = self.respawns[s].see(body.respawns);
            if let Some(sample) = from_body(&body, respawns) {
                race.push_net_sample(s, sample);
            }
        }
        self.update_ghosts(race, me);
        let dt = self.keep_clock(race, now_ms, dt);
        if self.race_clock(now_ms).is_some() {
            if let Some(back) = self.resume.take() {
                Self::resume_car(race, me, back);
                self.resumed = true;
            }
        }
        if self.stage == NetStage::Racing {
            self.report(race, me, now_ms);
            // #554: the file's age tells a restarted game whether the seat can still be held (`SEAT_FRESH_MS`)
            if now_ms >= self.seat_touch_ms {
                self.seat_touch_ms = now_ms + SEAT_TOUCH_MS;
                self.keep_seat();
            }
        }
        dt
    }

    /// design choice (#7 phase 6c): a car passes through the others while its player is out of the race, away (the server
    /// has not heard from it) or on a ping over `NET_GHOST_PING`, and every car does while this game's own link is slow
    /// or silent: a contact with a position that is a guess is no contact. The room carries the pings and the away
    /// flags; each ping has to fall under `GHOST_OFF` of the limit before the car is solid again.
    fn update_ghosts(&mut self, race: &mut Race, me: usize) {
        let limit = NET_GHOST_PING.get();
        self.own_slow = too_slow(self.own_slow, self.client.ping_ms().map_or(0.0, |p| p as f32), limit);
        let own_bad = self.own_slow || self.client.stalled();
        for (s, g) in self.grid.iter().enumerate() {
            if s == me || s >= MAX_PLAYERS {
                continue;
            }
            let (ping, away) = self.client.room().and_then(|r| r.players.iter().find(|p| p.id == g.player)).map_or((0.0, false), |p| (f32::from(p.ping), p.away()));
            self.slow[s] = too_slow(self.slow[s], ping, limit);
            if let Some(n) = race.racers.get_mut(s).and_then(|r| r.net.as_mut()) {
                n.ghost = self.gone[s] || self.slow[s] || away || own_bad;
            }
        }
    }

    /// design choice (#7): the race clock follows the server's. Before the start time is known the race waits at the
    /// start of the fly-by; after it, the clock the frame ends on should be `server_now - go`. A small error is
    /// slewed away, a large one (or the wait for the start, where the countdown cannot be longer than `COUNTDOWN`)
    /// is set.
    fn keep_clock(&mut self, race: &mut Race, now_ms: u64, dt: f32) -> f32 {
        let Some(target) = self.race_clock(now_ms) else {
            race.set_net_clock(-f64::from(COUNTDOWN) * 1000.0);
            return 0.0;
        };
        // APPROX: on the fixed tick the race's clock is the latest tick's, up to a tick past the frame it was
        // stepped to (`alpha`); the frame's own clock is what follows the server's
        let behind = race.fixed_tick().map_or(0.0, |h| f64::from((1.0 - race.alpha()) * h) * 1000.0);
        let at = race.net_clock_ms() - behind;
        let err = target - (at + f64::from(dt) * 1000.0);
        if err.abs() > f64::from(NET_CLOCK_SNAP_MS.get()) {
            race.set_net_clock(target);
            return 0.0;
        }
        let slew = NET_CLOCK_SLEW.get() * dt;
        (dt + ((err / 1000.0) as f32).clamp(-slew, slew)).max(0.0)
    }

    fn report(&mut self, race: &Race, me: usize, now_ms: u64) {
        let Some(r) = race.racers.get(me) else { return };
        if self.go_ms.is_some() && now_ms >= self.next_send_ms {
            let every = (1000.0 / NET_SEND_HZ.get().max(1.0)) as u64;
            // a late frame does not send twice; the next one is due a period after this one
            self.next_send_ms = (self.next_send_ms + every).max(now_ms + every / 2);
            self.client.send_state(&to_body(&race.net_sample(me)));
        }
        let p = &r.progress;
        let done = if p.finished_ms.is_some() { p.laps } else { p.lap.saturating_sub(1) };
        while u32::from(self.sent_laps) < done.min(u32::from(self.laps)) {
            self.sent_laps += 1;
            let ms = if u32::from(self.sent_laps) == p.laps { p.finished_ms.unwrap_or(p.lap_start_ms) } else { p.lap_start_ms };
            self.client.send(ClientMsg::Lap { lap: self.sent_laps, ms });
        }
        if let (Some(ms), false) = (p.finished_ms, self.sent_finish) {
            self.sent_finish = true;
            self.client.send(ClientMsg::Finished { ms });
        }
    }
}

/// A network race's weather as the sim has it (#638): light rain is `LightRain`, heavy rain `Rain`.
pub fn sim_weather(w: Weather) -> motor_sim::Weather {
    match w {
        Weather::Dry => motor_sim::Weather::Dry,
        Weather::Light => motor_sim::Weather::LightRain,
        Weather::Heavy => motor_sim::Weather::Rain,
    }
}

/// The debug flags of the game and the bot (`--net-*`, until the lobby exists).
#[derive(Debug, Clone, Default)]
pub struct NetFlags {
    server: Option<String>,
    host: Option<u16>,
    /// `--net-lan`: the server is the LAN host that has the `--net-join` session (#411)
    lan: bool,
    create: Option<String>,
    join: Option<String>,
    password: String,
    track: Option<u8>,
    laps: Option<u8>,
    min_players: Option<u8>,
    /// `--net-weather` (#638): a created session's weather
    weather: WeatherPick,
    lag_ms: u32,
    loss_pct: f32,
    /// `--net-cut AT,LEN`: the link is dead from AT ms after connecting for LEN ms (a drop, to see the reconnect)
    cut: Option<(u64, u64)>,
    /// `--net-seat-file F` (#554): keep the seat of the running race in F (`NetPlan::seat_file`)
    seat_file: Option<PathBuf>,
    /// `--net-rejoin F` (#554): take the seat in F back (server and session come from the file)
    rejoin: Option<PathBuf>,
    /// `--net-daily` (#578): enter the weekly room and drive one run
    daily: bool,
}

impl NetFlags {
    pub const USAGE: &'static str = "(--net-server HOST[:PORT] | --net-host PORT | --net-lan) (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join NAME | --net-daily) [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--net-cut AT_MS,LEN_MS] [--net-seat-file F] | --net-rejoin F [--net-seat-file F]";

    /// Take `flag` if it is one of these; its value comes from `val`. False for any other flag.
    pub fn take(&mut self, flag: &str, val: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<bool, String> {
        fn num<T: std::str::FromStr>(flag: &str, v: String) -> Result<T, String> {
            v.parse().map_err(|_| format!("bad {flag} {v}"))
        }
        match flag {
            "--net-server" => self.server = Some(val(flag)?),
            "--net-host" => self.host = Some(num(flag, val(flag)?)?),
            "--net-lan" => self.lan = true,
            "--net-daily" => self.daily = true,
            "--net-create" => self.create = Some(val(flag)?),
            "--net-join" => self.join = Some(val(flag)?),
            "--net-password" => self.password = val(flag)?,
            "--net-track" => self.track = Some(num(flag, val(flag)?)?),
            "--net-laps" => self.laps = Some(num(flag, val(flag)?)?),
            "--net-min-players" => self.min_players = Some(num(flag, val(flag)?)?),
            "--net-weather" => {
                let v = val(flag)?;
                self.weather = WeatherPick::parse(&v).ok_or(format!("bad {flag} {v}: dry, light, heavy or random"))?;
            }
            "--net-lag" => self.lag_ms = num(flag, val(flag)?)?,
            "--net-loss" => self.loss_pct = num(flag, val(flag)?)?,
            "--net-seat-file" => self.seat_file = Some(val(flag)?.into()),
            "--net-rejoin" => self.rejoin = Some(val(flag)?.into()),
            "--net-cut" => {
                let v = val(flag)?;
                let (at, len) = v.split_once(',').ok_or(format!("bad {flag} {v}: AT_MS,LEN_MS"))?;
                self.cut = Some((num(flag, at.to_owned())?, num(flag, len.to_owned())?));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `--net-daily` (#578): the weekly room and one run; the game needs its player key for it.
    pub fn daily(&self) -> bool {
        self.daily
    }

    /// Any network flag given.
    pub fn wanted(&self) -> bool {
        self.wanted_other() || self.rejoin.is_some()
    }

    /// A flag that names a server or a session (`--net-rejoin` takes both from its file).
    fn wanted_other(&self) -> bool {
        self.server.is_some() || self.host.is_some() || self.lan || self.create.is_some() || self.join.is_some() || self.daily
    }

    /// The plan, and the server started on a thread for `--net-host` (it runs until its handle is dropped). `car`, `track` and `laps` are the defaults the flags override. `log` gets the hosted
    /// server's log lines.
    pub fn start(&self, car: u8, track: u8, laps: u8, log: impl FnMut(&motor_net::server::LogLine) + Send + 'static) -> Result<(NetPlan, Option<motor_net::server::ServerHandle>), String> {
        use std::net::{Ipv4Addr, ToSocketAddrs};
        let (cut_at_ms, cut_ms) = self.cut.unwrap_or_default();
        let link = LinkOptions { lag_ms: self.lag_ms, loss: self.loss_pct / 100.0, seed: u64::from(std::process::id()), cut_at_ms, cut_ms, ..LinkOptions::default() };
        if let Some(path) = &self.rejoin {
            if self.wanted_other() {
                return Err("--net-rejoin takes the server and the session from its file: no --net-server, --net-host, --net-lan, --net-create, --net-join or --net-daily".into());
            }
            let seat = SeatFile::read(path).map_err(|e| format!("--net-rejoin {e}"))?;
            let plan = NetPlan { server: seat.server, create: false, session: String::new(), password: String::new(), track, laps, min_players: 2, car, weather: WeatherPick::Dry, link, manual: false, rejoin: Some(seat), seat_file: self.seat_file.clone(), daily: false };
            return Ok((plan, None));
        }
        if usize::from(self.host.is_some()) + usize::from(self.server.is_some()) + usize::from(self.lan) > 1 {
            return Err("--net-host, --net-server and --net-lan: one of them".into());
        }
        let (server, handle) = match (self.host, &self.server) {
            (None, None) if self.lan => {
                let name = self.join.as_deref().ok_or("--net-lan finds a session to join: --net-join NAME")?;
                (lan_find(name, 5000)?, None)
            }
            (Some(port), _) => {
                let mut h = motor_net::server::spawn((Ipv4Addr::UNSPECIFIED, port).into(), motor_net::server::ServerConfig::default(), log).map_err(|e| format!("--net-host {port}: {e}"))?;
                // other games on the network find it by themselves (#411); without it, they type the address
                if let Err(e) = h.answer_lan(motor_net::lan::DISCOVERY_PORT) {
                    log::warn!(target: "net", "no LAN discovery (UDP {}): {e}", motor_net::lan::DISCOVERY_PORT);
                }
                ((Ipv4Addr::LOCALHOST, h.addr().port()).into(), Some(h))
            }
            (None, Some(s)) => {
                let full = if s.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { s.clone() } else { format!("{s}:{DEFAULT_PORT}") };
                let addr = full.to_socket_addrs().map_err(|e| format!("--net-server {s}: {e}"))?.next().ok_or(format!("--net-server {s}: no address"))?;
                (addr, None)
            }
            (None, None) => return Err("--net-server, --net-host or --net-lan is needed".into()),
        };
        let (create, session) = match (&self.create, &self.join, self.daily) {
            (Some(n), None, false) => (true, n.clone()),
            (None, Some(n), false) => (false, n.clone()),
            (None, None, true) => (false, String::new()),
            _ => return Err("--net-create NAME, --net-join NAME or --net-daily (one of them) is needed".into()),
        };
        let plan = NetPlan { server, create, session, password: self.password.clone(), track: self.track.unwrap_or(track), laps: self.laps.unwrap_or(laps), min_players: self.min_players.unwrap_or(2), car, weather: self.weather, link, manual: false, rejoin: None, seat_file: self.seat_file.clone(), daily: self.daily };
        Ok((plan, handle))
    }
}

/// `--net-lan`: search the network for up to `wait_ms` for a game that hosts a session called `session` (#411), and
/// give its game address. Every compatible host heard is logged.
pub fn lan_find(session: &str, wait_ms: u64) -> Result<std::net::SocketAddr, String> {
    let mut search = motor_net::lan::Search::new(motor_net::lan::DISCOVERY_PORT).map_err(|e| format!("--net-lan: {e}"))?;
    let start = std::time::Instant::now();
    let mut seen = std::collections::HashSet::new();
    loop {
        let now = start.elapsed().as_millis() as u64;
        for h in search.poll(now) {
            if seen.insert(h.host_id) {
                // the host's name, address and session names stay out of the log (#637)
                log::info!(target: "net", "LAN host found: {} session(s){}", h.sessions.len(), if h.compatible { "" } else { " (other version)" });
            }
            if h.compatible && h.sessions.iter().any(|s| s.name == session) {
                return Ok(h.addr);
            }
        }
        if now >= wait_ms {
            return Err(format!("--net-lan: no game on the network hosts \"{session}\""));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The test bench's rescue for a wedged car (motorrace's): under 5 km/h for 4 s after the start, unfinished ->
/// respawn. A human-parameter car driven by the autopilot has no stuck reset of its own (netsim, phase 1 of #7).
#[derive(Debug, Clone, Copy, Default)]
pub struct StuckRescue {
    secs: f32,
}

impl StuckRescue {
    /// True when it respawned the car.
    pub fn step(&mut self, race: &mut Race, slot: usize, dt: f32) -> bool {
        let r = &race.racers[slot];
        self.secs = if race.started() && r.telemetry.kmh.abs() < 5.0 && !r.progress.done() { self.secs + dt } else { 0.0 };
        if self.secs > 4.0 {
            self.secs = 0.0;
            race.respawn(slot);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use motor_net::proto::RoomPlayer;
    use motor_net::server::{Server, ServerConfig};
    use motor_net::session::Timing;
    use motor_net::transport::{Link, MemNet};

    #[test]
    fn a_sample_survives_the_wire_within_the_block_quantisation() {
        let state = CarState { spring: [0.5, 0.9, 1.1, 1.5], steer: 0.3, aux: [10.0, -5.0], rpm: 6250.0, slide: 2.5, gear: 3, fx: [0.2, 0.4, 0.0, 1.0], surf: [1, 2], bits: [true, false], flags: 0x5a5, w188: 1, w18c: 2, angles: [0.1, 2.0, 6.0], pos: [12.5, -3.0, 400.25] };
        let s = NetSample { state, vel: Vec3::new(1.0, 2.0, 3.0), ang: Vec3::new(0.1, -0.2, 0.3), clock_ms: 1234.5, respawns: 300, lap: 2, keys: 17, finished_ms: Some(99_000) };
        let b = StateBody::from_bytes(&to_body(&s).to_bytes());
        let mut rs = Respawns::default();
        let back = from_body(&b, rs.see(b.respawns)).unwrap();
        assert_eq!((back.vel, back.ang, back.clock_ms, back.lap, back.keys, back.finished_ms), (s.vel, s.ang, s.clock_ms, s.lap, s.keys, s.finished_ms));
        assert_eq!(back.state.pos, s.state.pos);
        assert_eq!((back.state.gear, back.state.flags, back.state.rpm), (3, 0x5a5, 6250.0));
        for (a, b) in back.state.angles.iter().zip(s.state.angles) {
            assert!((a - b).abs() <= 0.5 / 8192.0 + 1e-6, "{a} {b}");
        }
        for (a, b) in back.state.spring.iter().zip(s.state.spring) {
            assert!((a - b).abs() <= 0.5 / 15.0 + 1e-6, "{a} {b}");
        }
    }

    #[test]
    fn the_respawn_counter_counts_changes_of_its_byte() {
        let mut r = Respawns::default();
        assert_eq!(r.see(3), 3);
        assert_eq!(r.see(3), 3);
        assert_eq!(r.see(4), 4);
        assert_eq!(r.see(255), 255);
        assert_eq!(r.see(1), 257, "wraps on");
    }

    /// Two players with real races on the in-memory network, in virtual time: both load, start on the server's clock,
    /// see each other's car, finish one lap and get the same results. #638: the room is the creator's heavy rain, so both
    /// load and drive it wet.
    #[test]
    fn two_players_race_one_lap_through_a_server() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: if create { WeatherPick::Heavy } else { WeatherPick::Dry }, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
        let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
            .map(|n| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None, StuckRescue::default())
            })
            .collect();
        let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
        let mut seen_other = [false; 2];
        let mut loaded_wet = [false; 2];
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 6.0 * 60_000.0 && results.iter().any(Option::is_none) {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.step(now_ms);
            for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
                for note in p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, weather, .. } => {
                            // #638: the creator's heavy rain comes to both (the joiner's own plan said dry)
                            assert_eq!(weather, motor_sim::Weather::Rain, "player {i}");
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            r.set_weather(weather);
                            assert!(r.world.wet);
                            loaded_wet[i] = true;
                            r.autopilot = true;
                            r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            *race = Some(r);
                            p.loaded();
                        }
                        NetNote::Results(rows) => results[i] = Some(rows),
                        NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                        _ => {}
                    }
                }
                if let Some(r) = race.as_mut() {
                    let step = p.race_frame(r, now_ms, dt);
                    r.step(step, motor_sim::Input::default());
                    rescue.step(r, p.me().unwrap(), dt);
                    let other = 1 - p.me().unwrap();
                    seen_other[i] |= r.racers[other].net.as_ref().is_some_and(|n| n.latest().is_some());
                    if let Some(t) = p.race_clock(now_ms).filter(|t| *t > 1000.0) {
                        // the race clock follows the server's within a tick or two
                        assert!((r.net_clock_ms() - t).abs() < 40.0, "player {i}: race {} server {t}", r.net_clock_ms());
                    }
                }
            }
        }
        assert!(seen_other.iter().all(|&s| s), "each saw the other car");
        assert_eq!(loaded_wet, [true; 2], "both drove the room's rain");
        let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
        assert_eq!(a, b, "the same results for both");
        assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 1), "{a:?}");
    }

    /// A best-lap ghost's state: the car at `z` m along the z axis at `clock_ms`, at 20 m/s.
    fn tape_sample(clock_ms: f64, z: f32) -> NetSample {
        let state = CarState { spring: [1.0; 4], steer: 0.0, aux: [0.0; 2], rpm: 3000.0, slide: 0.0, gear: 2, fx: [0.0; 4], surf: [0; 2], bits: [false; 2], flags: 0, w188: 0, w18c: 0, angles: [0.0; 3], pos: [0.0, 0.0, z] };
        NetSample { state, vel: Vec3::new(0.0, 0.0, 20.0), ang: Vec3::ZERO, clock_ms, respawns: 0, lap: 2, keys: 0, finished_ms: None }
    }

    /// #578: a best-lap ghost drives its states, hides once its lap is over, and its next lap starts where its first
    /// state is, not blended from where the last one ended.
    #[test]
    fn a_best_lap_ghost_hides_after_its_lap_and_starts_fresh() {
        let mut g = TapeGhost::new(0.0);
        assert!(g.pose(0.0).is_none(), "nothing before its first state");
        // the states come as the run's clock reaches them
        for k in 0..=20 {
            let t = f64::from(k) * 50.0;
            g.push(tape_sample(t, k as f32));
            let p = g.pose(t).unwrap();
            assert!((p.pos.z - k as f32).abs() < 0.05, "{}", p.pos);
            assert!((p.roll - k as f32).abs() < 0.01, "the wheels roll with the car: {}", p.roll);
        }
        assert!(g.pose(1000.0 + TAPE_STALE_MS + 50.0).is_none(), "its lap is over");
        // the next lap starts at the line (0 m) at 5 s
        g.push(tape_sample(5000.0, 0.0));
        let p = g.pose(5000.0).unwrap();
        assert!(p.pos.z.abs() < 0.05, "at the line at once: {}", p.pos);
    }

    /// #578: in a run the seats say who drives: a seat shows its car once its driver's states come, an empty seat's
    /// late states are dropped, a new driver's car starts again (its old samples gone), a run of another week is not on
    /// this track, `Out` empties a seat, and the best-lap ghosts' states (slots 8 and 9) go to their own cars.
    #[test]
    fn a_runs_seats_show_their_drivers_only() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(1)));
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 2, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
        let mut p = NetPlayer::new(Client::with_link(link, MemNet::addr(0), Identity::new("Me", [1, 2, 3])), plan);
        let mut race = Race::load_net(&root, 2, &[1, 1, 1], 0, Some(2), None).unwrap();
        // this run in seat 0; seat 1 driven by player 7, seat 2 empty
        (p.me, p.run, p.stage) = (Some(0), true, NetStage::Racing);
        p.grid = [5, 7, 0].iter().map(|&player| GridSlot { player, car: 1 }).collect();
        p.seat_player[..3].copy_from_slice(&[5, 7, 0]);
        p.daily.card = Some(DailyCard { week: 47, ..Default::default() });
        let seat = |player: PlayerId, name: &str, week: u8| SeatRow { player, name: name.into(), colour: [9, 9, 9], week, ..Default::default() };
        p.daily.seats = vec![seat(5, "Me", 47), seat(7, "Ann", 47), SeatRow::default()];
        p.seats_changed();
        p.race_frame(&mut race, 1000, 1.0 / 60.0);
        assert!(race.racers[1].vacant && race.racers[2].vacant, "no states yet");
        assert_eq!(race.racers[1].driver.name, "Ann");
        // Ann's state comes, one of a driver who left seat 2, and the LEADER's
        let body = to_body(&race.net_sample(1)).to_bytes();
        p.inbox = vec![(1, body), (2, body), (LEADER_SLOT, body)];
        p.race_frame(&mut race, 1016, 1.0 / 60.0);
        p.race_frame(&mut race, 1033, 1.0 / 60.0);
        assert!(!race.racers[1].vacant && race.racers[2].vacant);
        assert!(race.racers[2].net.as_ref().unwrap().latest().is_none(), "the empty seat's state is dropped");
        assert!(p.tape_ghosts[0].is_some() && p.tape_ghosts[1].is_none(), "the LEADER's state is the LEADER's");
        assert!(race.racers.iter().all(|r| r.net.as_ref().is_none_or(|n| n.latest().is_none_or(|s| s.clock_ms == race.net_sample(1).clock_ms))));
        // Bob takes seat 1: the car starts again and hides until Bob's states come
        p.daily.seats[1] = seat(8, "Bob", 47);
        p.seats_changed();
        p.race_frame(&mut race, 1050, 1.0 / 60.0);
        assert!(race.racers[1].vacant && race.racers[1].net.as_ref().unwrap().latest().is_none());
        assert_eq!(race.racers[1].driver.name, "Bob");
        assert_eq!(p.horn_of(1), None, "Bob picked no horn");
        // a run of another week sits in seat 2: not on this track
        p.daily.seats[2] = seat(9, "Cid", 46);
        p.seats_changed();
        assert_eq!(p.seat_player[2], 0);
        // Bob's run ends
        let mut notes = Vec::new();
        p.on_msg(ServerMsg::Out { slot: 1 }, &mut notes);
        assert_eq!((p.seat_player[1], std::mem::take(&mut notes)), (0, vec![NetNote::Out { slot: 1 }]));
        // the LEADER is gone from the run
        p.on_msg(ServerMsg::DailyGhosts(Vec::new()), &mut notes);
        assert!(p.tape_ghosts[0].is_none());
    }

    /// #578: two weekly runs on one track, B's started 20 s after A's (real races, the in-memory network, virtual time and
    /// UTC): every state of A's car that B gets is on B's race clock (the server moved it) and is where A's car was at
    /// that moment; the cars never touch; A's Exit (`EndRun`) ends its run (`RunOver(Quit)`) and A is back in the room,
    /// its car gone from B's track.
    #[test]
    fn two_weekly_runs_share_the_track_from_their_own_starts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, daily, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        // Wednesday 2026-11-18, 10:00 UTC
        let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
        let player = |n: u16| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        };
        struct Run {
            p: NetPlayer,
            race: Option<Race>,
            rescue: StuckRescue,
            over: Option<RunResult>,
        }
        let mut runs = vec![Run { p: player(1), race: None, rescue: StuckRescue::default(), over: None }];
        // A's samples as sent: (A's race clock, model origin)
        let mut sent_a: Vec<(f64, [f32; 3])> = Vec::new();
        let (mut matched, mut last_b) = (0, f64::NEG_INFINITY);
        let mut quit_at: Option<u64> = None;
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 3.0 * 60_000.0 {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.set_unix_ms(utc + now_ms);
            server.step(now_ms);
            for (i, r) in runs.iter_mut().enumerate() {
                for note in r.p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, .. } => {
                            assert!(r.p.run(), "a run");
                            assert_eq!((track, laps, cars.len()), (2, 2, MAX_PLAYERS), "the week's track, the out lap and 1 attempt, 8 seats");
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut race = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            race.autopilot = true;
                            (race.solid_remote, race.remote_props) = (false, false);
                            race.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            r.race = Some(race);
                            r.p.loaded();
                        }
                        NetNote::RunOver(run) => r.over = Some(run),
                        NetNote::Gone(why) => panic!("run {i} gone: {why}"),
                        _ => {}
                    }
                }
                let Some(race) = r.race.as_mut().filter(|_| r.p.stage() == NetStage::Racing) else { continue };
                let me = r.p.me().unwrap();
                let step = r.p.race_frame(race, now_ms, dt);
                if i == 0 {
                    sent_a.push((race.net_clock_ms(), race.net_sample(me).state.pos));
                }
                race.step(step, motor_sim::Input::default());
                r.rescue.step(race, me, dt);
            }
            // B comes 20 s into A's run
            if runs.len() == 1 && runs[0].race.as_ref().is_some_and(|r| r.net_clock_ms() > 20_000.0) {
                runs.push(Run { p: player(2), race: None, rescue: StuckRescue::default(), over: None });
            }
            // every new state of A's car that B has: on B's clock, where A's car was then
            if let (Some(a), Some((Some(go_a), Some(go_b), Some(rb)))) = (runs[0].p.me(), runs.get(1).map(|b| (runs[0].p.go_ms(), b.p.go_ms(), b.race.as_ref()))) {
                if let Some(s) = rb.racers[a].net.as_ref().and_then(|n| n.latest()).filter(|s| s.clock_ms > last_b) {
                    last_b = s.clock_ms;
                    let at_a = s.clock_ms + go_b as f64 - go_a as f64;
                    let (_, pos) = sent_a.iter().find(|(c, _)| (c - at_a).abs() < 0.5).unwrap_or_else(|| panic!("no state of A at its clock {at_a}"));
                    assert!(glam::Vec3::from(*pos).distance(glam::Vec3::from(s.state.pos)) < 0.5, "B has A at {:?}, A was at {pos:?}", s.state.pos);
                    matched += 1;
                }
                // 15 s into B's run A ends its own
                if quit_at.is_none() && rb.net_clock_ms() > 15_000.0 {
                    assert!(!rb.racers[a].vacant, "A's car is on B's track");
                    quit_at = Some(now_ms);
                    runs[0].p.end_run();
                }
            }
            if runs[0].over.is_some() && quit_at.is_some_and(|q| now_ms > q + 1000) {
                break;
            }
        }
        assert!(matched > 100, "B saw A's states: {matched}");
        let a = runs[0].over.clone().expect("A's run is over");
        assert_eq!(a.why, RunEnd::Quit);
        assert_eq!(runs[0].p.stage(), NetStage::InRoom, "back in the room");
        assert!(runs[0].p.daily().member);
        let (ra, rb) = (runs[0].race.as_ref().unwrap(), runs[1].race.as_ref().unwrap());
        assert!(rb.racers[runs[0].p.me().unwrap()].vacant, "A's car is gone from B's track");
        assert_eq!((ra.car_contacts, rb.car_contacts), (0, 0), "the cars never touch");
        assert!(runs[1].over.is_none(), "B drives on");
    }

    /// #578 phase 6b: the weekly room has no `Room`, so a chat line's sender is found on its roster (a name and colour,
    /// not `#id`).
    #[test]
    fn a_chat_line_in_the_weekly_room_names_its_sender() {
        let net = MemNet::new();
        let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), daily, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
        let player = |n: u16| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], ..Identity::new(&format!("P{n}"), [n as u8, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        };
        let (mut a, mut b) = (player(1), player(2));
        let (mut now, mut joined, mut said) = (1000.0f64, false, None);
        while now < 20_000.0 && said.is_none() {
            now += 16.0;
            let now_ms = now as u64;
            server.set_unix_ms(utc + now_ms);
            server.step(now_ms);
            a.poll(now_ms);
            for note in b.poll(now_ms) {
                if let NetNote::Chat { from: Some(from), text } = note {
                    said = Some((from, text));
                }
            }
            // both in the room (the first whole roster has both), then A speaks
            if !joined && a.stage() == NetStage::Browsing && b.stage() == NetStage::Browsing && now_ms > 3000 {
                a.join_daily();
                b.join_daily();
                joined = true;
            }
            if joined && a.daily().roster.len() == 2 && b.daily().roster.len() == 2 && b.daily().member && a.daily().member && now_ms % 1000 < 16 {
                a.say("hello");
            }
        }
        let (from, text) = said.expect("B heard A");
        assert_eq!((from.0.as_str(), from.1, text.as_str()), ("P1", [1, 2, 3], "hello"));
    }

    /// #578: A's run sets an official lap; B's run, after it, gets A's lap as its LEADER ghost at the start of its first
    /// timed lap: the ghost starts at the line with B's car and drives on from there.
    #[test]
    fn a_weekly_run_drives_the_leaders_lap_as_a_ghost() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let daily = motor_net::daily::DailyCfg { on: true, tracks: vec![2], cars: vec![1], attempts: 1, bank: 3, ..Default::default() };
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, daily, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let utc = motor_net::daily::calendar::Day::parse("2026-11-18").unwrap().start_ms() + 10 * 3_600_000;
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: true };
        // the default tuning: official laps
        let fp = Fingerprint { tune: DEFAULT_TUNE, ..Fingerprint::default() };
        let player = |n: u16| {
            let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
            let id = Identity { version: "test".into(), key: [n as u8; KEY_BYTES], fp, ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
            NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
        };
        let mut runs: Vec<(NetPlayer, Option<Race>, StuckRescue, Option<RunResult>)> = vec![(player(1), None, StuckRescue::default(), None)];
        let (mut seen, mut near) = (0, 0);
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 8.0 * 60_000.0 && seen < 120 {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.set_unix_ms(utc + now_ms);
            server.step(now_ms);
            for (i, (p, race, rescue, over)) in runs.iter_mut().enumerate() {
                for note in p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, .. } => {
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            r.autopilot = true;
                            (r.solid_remote, r.remote_props) = (false, false);
                            r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            *race = Some(r);
                            p.loaded();
                        }
                        NetNote::RunOver(run) => *over = Some(run),
                        NetNote::Gone(why) => panic!("run {i} gone: {why}"),
                        _ => {}
                    }
                }
                let Some(r) = race.as_mut().filter(|_| p.stage() == NetStage::Racing) else { continue };
                let me = p.me().unwrap();
                let step = p.race_frame(r, now_ms, dt);
                r.step(step, motor_sim::Input::default());
                rescue.step(r, me, dt);
                // B on its first timed lap: the LEADER drives from the line with it
                if i == 1 && r.racers[me].progress.lap == 2 {
                    let ghosts = p.tape_poses(tape_view_ms(r));
                    if let Some((_, g)) = ghosts.iter().find(|(k, _)| *k == GhostKind::Leader) {
                        seen += 1;
                        near += usize::from(g.pos.distance(r.racers[me].car.pos) < 60.0);
                    }
                }
            }
            // B comes once A's run is over
            if runs.len() == 1 && runs[0].3.is_some() {
                let a = runs[0].3.clone().unwrap();
                assert!(a.attempts.len() == 1 && a.attempts[0].void.is_none(), "A's lap counts: {a:?}");
                runs.push((player(2), None, StuckRescue::default(), None));
            }
        }
        let b = &runs.get(1).expect("B ran").0;
        assert_eq!(b.daily().ghost(GhostKind::Leader).map(|g| g.name.as_str()), Some("P1"), "B's LEADER is A's lap: {:?}", b.daily().ghosts);
        assert!(seen >= 120, "B saw the LEADER ghost on {seen} frames");
        assert!(near * 10 >= seen * 9, "the LEADER drives along with B from the line: {near} of {seen} frames near");
    }

    #[test]
    fn a_seat_file_reads_back() {
        let seat = SeatFile { server: "192.168.1.5:27960".parse().unwrap(), session: 7, token: u64::MAX - 3, player: 41 };
        assert_eq!(SeatFile::parse(&seat.text()), Ok(seat));
        assert!(SeatFile::parse("Server 1.2.3.4:5\nSession 1\nToken 9").is_err(), "Player is missing");
        assert!(SeatFile::parse("Server nowhere\nSession 1\nToken 9\nPlayer 2").is_err());
    }

    /// #554: two players race two laps; the second one's game vanishes on lap 2 (no goodbye) and a new game takes its seat
    /// back from the seat file 5 s later. It is put where the car was last seen, on lap 2, and both finish with the same
    /// results; the seat file is gone after them.
    #[test]
    fn an_old_or_broken_seat_file_is_not_offered() {
        let dir = std::env::temp_dir().join(format!("motorhead-seat-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rejoin.cfg");
        assert_eq!(SeatFile::read_fresh(&file), None, "no file, no offer");
        let seat = SeatFile { server: "10.0.0.2:27960".parse().unwrap(), session: 3, token: 99, player: 5 };
        seat.write(&file).unwrap();
        assert_eq!(SeatFile::read_fresh(&file), Some(seat), "just written");
        // a file older than the longest hold the server can be set to
        let old = std::time::SystemTime::now() - std::time::Duration::from_millis(SEAT_FRESH_MS + 5_000);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        assert_eq!(SeatFile::read_fresh(&file), None);
        assert!(!file.exists(), "an old seat file is removed");
        std::fs::write(&file, "Server nowhere\n").unwrap();
        assert_eq!(SeatFile::read_fresh(&file), None);
        assert!(!file.exists(), "so is a broken one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restarted_game_rejoins_and_finishes_its_laps() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let file = std::env::temp_dir().join(format!("motorhead-rejoin-test-{}.cfg", std::process::id()));
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let id = |n: u16| Identity { version: "test".into(), ..Identity::new(if n == 1 { "P1" } else { "P2" }, [1, 2, 3]) };
        let plan = |create: bool, car: u8, rejoin: Option<SeatFile>| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 2, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin, seat_file: (!create).then(|| file.clone()), daily: false };
        let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16).map(|n| (NetPlayer::new(Client::with_link(Box::new(net.link(MemNet::addr(n))), MemNet::addr(0), id(n)), plan(n == 1, n as u8, None)), None, StuckRescue::default())).collect();
        let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
        let (mut vanished, mut back, mut rejoin_note) = (None::<(u64, glam::Vec3)>, None::<(glam::Vec3, u32)>, None);
        let mut restarted = false;
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 8.0 * 60_000.0 && results.iter().any(Option::is_none) {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.step(now_ms);
            // the second game vanishes 20 s into lap 2; 5 s later a new game (its own address) reads the seat file
            if vanished.is_none() {
                if let (Some(r), Some(me)) = (players[1].1.as_ref(), players[1].0.me()) {
                    let p = &r.racers[me].progress;
                    if p.lap == 2 && r.clock_ms > f64::from(p.lap_start_ms) + 20_000.0 {
                        vanished = Some((now_ms, r.racers[me].car.model_pos()));
                        players[1].1 = None;
                    }
                }
            }
            if !restarted && vanished.is_some_and(|v| now_ms >= v.0 + 5000) {
                restarted = true;
                let seat = SeatFile::read(&file).expect("the seat file was kept");
                players[1].0 = NetPlayer::new(Client::with_link(Box::new(net.link(MemNet::addr(3))), MemNet::addr(0), id(2)), plan(false, 2, Some(seat)));
            }
            for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
                // the vanished game says nothing until it is restarted
                if i == 1 && vanished.is_some() && !restarted {
                    continue;
                }
                for note in p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, .. } => {
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            r.autopilot = true;
                            r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            *race = Some(r);
                            p.loaded();
                        }
                        NetNote::Rejoin { laps_done } => rejoin_note = Some(laps_done),
                        NetNote::Results(rows) => results[i] = Some(rows),
                        NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                        _ => {}
                    }
                }
                if let Some(r) = race.as_mut() {
                    let step = p.race_frame(r, now_ms, dt);
                    let me = p.me().unwrap();
                    if i == 1 && vanished.is_some() && back.is_none() && r.started() {
                        back = Some((r.racers[me].car.model_pos(), r.racers[me].progress.lap));
                    }
                    r.step(step, motor_sim::Input::default());
                    rescue.step(r, me, dt);
                }
            }
        }
        let (_, last_seen) = vanished.expect("the second game vanished");
        assert_eq!(rejoin_note, Some(1), "back with one lap done");
        let (at, lap) = back.expect("the new game raced");
        assert_eq!(lap, 2, "on lap 2");
        // the server's newest state is at most a send period older than the vanished car's last position
        assert!(at.distance(last_seen) < 15.0, "back at {at}, last seen at {last_seen}");
        let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
        assert_eq!(a, b, "the same results for both");
        assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 2), "{a:?}");
        assert!(!file.exists(), "the seat file goes with the results");
    }

    /// #560: the first player's horn, tapped twice, comes through as two presses, and the other game knows its horn.
    #[test]
    fn a_horn_press_reaches_the_other_player() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
        let mut players: Vec<(NetPlayer, Option<Race>)> = (1..=2u16)
            .map(|n| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let horn = if n == 1 { "Kidhorn1" } else { "" };
                let id = Identity { version: "test".into(), horn: horn.into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None)
            })
            .collect();
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 60_000.0 && !players[1].1.as_ref().is_some_and(|r| r.clock_ms > 4000.0) {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.step(now_ms);
            for (i, (p, race)) in players.iter_mut().enumerate() {
                for note in p.poll(now_ms) {
                    if let NetNote::Load { track, laps, cars, me, .. } = note {
                        let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                        let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                        r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                        *race = Some(r);
                        p.loaded();
                    }
                }
                if let Some(r) = race.as_mut() {
                    let step = p.race_frame(r, now_ms, dt);
                    if i == 0 {
                        // two taps of a frame each (the game's latch keeps them on for `HORN_LATCH`)
                        let t = r.clock_ms;
                        r.racers[p.me().unwrap()].car.horn = r.started() && ((1000.0..1100.0).contains(&t) || (2000.0..2100.0).contains(&t));
                    }
                    r.step(step, motor_sim::Input::default());
                }
            }
        }
        let (p2, race2) = (&players[1].0, players[1].1.as_ref().expect("the second race"));
        let other = 1 - p2.me().unwrap();
        assert_eq!(race2.racers[other].net.as_ref().unwrap().honks, 2, "two presses heard");
        assert_eq!(p2.horn_of(other), Some("Kidhorn1"));
        assert_eq!(players[0].0.horn_of(p2.me().unwrap()), None, "the second said no horn");
    }

    /// #412: the owner records, every racer is offered the tape after the results, one fetches it and gets an `.MDE`
    /// of both cars that parses back. #638: in a light-rain room, and the `.MDE` says so.
    #[test]
    fn a_recorded_race_comes_back_as_an_mde() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Light, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
        let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
            .map(|n| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [10 * n as u8, 2, 3]) };
                let mut p = NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8));
                if n == 1 {
                    p.record_on_open("night");
                }
                (p, None, StuckRescue::default())
            })
            .collect();
        let mut offered = [false; 2];
        let mut got = None;
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 6.0 * 60_000.0 && got.is_none() {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.step(now_ms);
            for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
                for note in p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, weather, .. } => {
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            r.set_weather(weather);
                            r.autopilot = true;
                            r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            *race = Some(r);
                            p.loaded();
                        }
                        NetNote::TapeReady { .. } => {
                            offered[i] = true;
                            // the second player is the one that downloads
                            if i == 1 {
                                assert!(p.fetch_tape());
                            }
                        }
                        NetNote::Tape { tape, own, .. } => got = Some((tape, own)),
                        NetNote::TapeFailed(id) => panic!("recording {id} failed"),
                        NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                        _ => {}
                    }
                }
                if let Some(r) = race.as_mut() {
                    let step = p.race_frame(r, now_ms, dt);
                    r.step(step, motor_sim::Input::default());
                    rescue.step(r, p.me().unwrap(), dt);
                }
            }
        }
        assert_eq!(offered, [true, true], "both racers are offered the tape");
        let (tape, own) = got.expect("the tape came");
        assert_eq!((tape.name.as_str(), tape.cars.len(), tape.weather), ("night", 2, Weather::Light));
        let mde = crate::nettape::mde_from_tape(&root, &tape, own, None).expect("an .MDE");
        // the header: the game's names, the downloader's slot as the player, a colour per player
        assert_eq!((mde.header.track.as_str(), mde.header.count, mde.header.laps), ("NolbyHills", 2, 1));
        assert_eq!(players[1].0.me(), Some(own));
        assert_eq!(mde.header.player as usize, own);
        // #638: a light-rain room's recording plays back in light rain
        assert!(mde.header.rain() && mde.header.light_rain());
        assert!(mde.header.cars.iter().filter(|c| c.active).all(|c| c.control == 3 && c.team.is_empty() && !c.car.is_empty()));
        assert!(mde.seconds() > 30.0, "{}", mde.seconds());
        let back = motor_data::mde::Mde::parse(&mde.to_bytes()).unwrap();
        assert_eq!(back.records.len(), mde.records.len());
    }

    #[test]
    fn a_link_is_slow_above_the_limit_and_stays_so_until_well_under_it() {
        assert!(!too_slow(false, 250.0, 250.0), "the limit itself is fine");
        assert!(too_slow(false, 251.0, 250.0));
        assert!(too_slow(true, 249.0, 250.0), "still slow just under the limit");
        assert!(too_slow(true, 200.0, 250.0), "and at exactly 80 %");
        assert!(!too_slow(true, 199.0, 250.0), "solid again under 80 %");
        assert!(!too_slow(false, 0.0, 250.0));
    }

    #[test]
    fn the_flags_make_a_cut_plan() {
        let mut f = NetFlags::default();
        let mut val = |_: &str| Ok("20000,15000".to_owned());
        assert_eq!(f.take("--net-cut", &mut val), Ok(true));
        assert_eq!(f.cut, Some((20_000, 15_000)));
        let mut bad = |_: &str| Ok("20000".to_owned());
        assert!(f.take("--net-cut", &mut bad).is_err(), "needs both numbers");
    }

    /// Two players with real races; the second one's link is dead for 8 s mid-race (a cable pulled, a router busy). The
    /// first sees its car pass through (the server calls it away), the second is told it is stalled and that it is back,
    /// and both finish with the same results: the seat was held and the laps count.
    #[test]
    fn a_player_whose_link_drops_mid_race_is_ghosted_then_back() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        use motor_net::transport::Conditioner;
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = |create: bool, car: u8| NetPlan { server: MemNet::addr(0), create, session: "t".into(), password: String::new(), track: 2, laps: 1, min_players: 2, car, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: None, seat_file: None, daily: false };
        let (cut_at, cut_len) = (1000 + 30_000, 8_000);
        let mut players: Vec<(NetPlayer, Option<Race>, StuckRescue)> = (1..=2u16)
            .map(|n| {
                let mut link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                if n == 2 {
                    link = Box::new(Conditioner::new(link, LinkOptions { cut_at_ms: cut_at, cut_ms: cut_len, ..LinkOptions::default() }));
                }
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                (NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan(n == 1, n as u8)), None, StuckRescue::default())
            })
            .collect();
        let mut results: Vec<Option<Vec<ResultRow>>> = vec![None, None];
        let (mut ghost_while_cut, mut solid_before, mut solid_after) = (false, false, false);
        let mut stalled_notes = Vec::new();
        let dt = 1.0 / 60.0;
        let mut now = 1000.0f64;
        while now < 1000.0 + 6.0 * 60_000.0 && results.iter().any(Option::is_none) {
            now += f64::from(dt) * 1000.0;
            let now_ms = now as u64;
            server.step(now_ms);
            for (i, (p, race, rescue)) in players.iter_mut().enumerate() {
                for note in p.poll(now_ms) {
                    match note {
                        NetNote::Load { track, laps, cars, me, .. } => {
                            let ids: Vec<u32> = cars.iter().map(|&c| u32::from(c)).collect();
                            let mut r = Race::load_net(&root, u32::from(track), &ids, me, Some(u32::from(laps)), None).unwrap();
                            r.autopilot = true;
                            r.set_fixed_tick(Some(motor_sim::session::PHYSICS_HZ.get()));
                            *race = Some(r);
                            p.loaded();
                        }
                        NetNote::Results(rows) => results[i] = Some(rows),
                        NetNote::Stalled(on) => stalled_notes.push((i, on, now_ms)),
                        NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                        _ => {}
                    }
                }
                if let Some(r) = race.as_mut() {
                    let step = p.race_frame(r, now_ms, dt);
                    r.step(step, motor_sim::Input::default());
                    rescue.step(r, p.me().unwrap(), dt);
                    if i == 0 && p.race_clock(now_ms).is_some_and(|t| t > 2000.0) {
                        let other = 1 - p.me().unwrap();
                        let ghost = r.racers[other].net.as_ref().is_some_and(|n| n.ghost);
                        if now_ms < cut_at {
                            solid_before |= !ghost;
                            assert!(!ghost, "a car that is heard from is solid (clock {:?})", p.race_clock(now_ms));
                        } else if now_ms < cut_at + cut_len {
                            ghost_while_cut |= ghost;
                        } else if now_ms > cut_at + cut_len + 6_000 && results[0].is_none() {
                            solid_after |= !ghost;
                        }
                    }
                }
            }
        }
        assert!(solid_before, "the first player saw the second one solid before the drop");
        assert!(ghost_while_cut, "the first player saw the quiet car pass through");
        assert!(solid_after, "and solid again after it was back");
        let for_p2: Vec<(bool, u64)> = stalled_notes.iter().filter(|n| n.0 == 1).map(|n| (n.1, n.2)).collect();
        assert!(matches!(for_p2.as_slice(), [(true, a), (false, b)] if *a >= cut_at && *b > cut_at + cut_len - 1000), "stalled, then back: {stalled_notes:?}");
        assert!(stalled_notes.iter().all(|n| n.0 == 1), "only the cut player stalled: {stalled_notes:?}");
        let (a, b) = (results[0].clone().expect("results 0"), results[1].clone().expect("results 1"));
        assert_eq!(a, b, "the same results for both");
        assert!(a.iter().all(|r| r.outcome == Outcome::Finished && r.laps == 1), "{a:?}");
    }

    /// A strict session keeps out a game whose files differ from the creator's, a warning one lets it in and flags it; the
    /// owner removes a player.
    #[test]
    fn a_strict_room_refuses_a_differing_game_and_the_owner_removes_a_player() {
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
        let fp = |tune: u32| Fingerprint { tune, tracks: [11; 8], cars: [22; 14] };
        let mut players: Vec<NetPlayer> = [(1u16, fp(5)), (2, fp(6)), (3, fp(5))]
            .into_iter()
            .map(|(n, f)| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let id = Identity { version: "test".into(), fp: f, ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
            })
            .collect();
        let events: std::cell::RefCell<Vec<(usize, String)>> = Default::default();
        let mut now = 1000u64;
        let mut run = |players: &mut Vec<NetPlayer>, ms: u64| {
            for _ in 0..ms / 10 {
                now += 10;
                server.step(now);
                for (i, p) in players.iter_mut().enumerate() {
                    for note in p.poll(now) {
                        match note {
                            NetNote::Refused(why) => events.borrow_mut().push((i, format!("refused {why:?}"))),
                            NetNote::LeftRoom(why) => events.borrow_mut().push((i, format!("left {why:?}"))),
                            NetNote::Sessions(_) | NetNote::Connected { .. } | NetNote::Chat { .. } => {}
                            other => panic!("player {i}: {other:?}"),
                        }
                    }
                }
            }
        };
        run(&mut players, 1500);
        players[0].create_session("Strict", "", 2, 3, 2, 4, true, true, WeatherPick::Dry);
        run(&mut players, 1500);
        assert!(players[0].client().room().is_some_and(|r| r.strict));
        let id = players[0].client().room().unwrap().id;
        players[1].join_session(id, "", 5);
        run(&mut players, 1000);
        assert_eq!(*events.borrow(), [(1, "refused DataDiffers".to_owned())], "the differing tuning is refused");
        players[2].join_session(id, "", 5);
        run(&mut players, 1000);
        let room = players[0].client().room().unwrap().clone();
        assert_eq!(room.players.len(), 2, "the same game joins");
        assert!(room.players.iter().all(|p| p.flags & (RoomPlayer::DATA | RoomPlayer::TUNE) == 0));
        // the owner removes it: it is told, and the room is the owner's again
        let other = room.players.iter().find(|p| p.id != room.owner).unwrap().id;
        players[0].kick(other);
        run(&mut players, 1000);
        assert!(events.borrow().contains(&(2, "left Kicked".to_owned())), "{:?}", events.borrow());
        assert_eq!(players[0].client().room().map(|r| r.players.len()), Some(1));
    }

    /// A manual plan (the lobby's) browses without joining anything by itself, creates a session on request, and
    /// keeps its connection after a refusal (a wrong password); another one lists it and joins.
    /// The loading barrier as the loading screen sees it (#552): who has loaded, and a player who leaves is gone.
    #[test]
    fn the_loading_screen_knows_who_has_loaded() {
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), timing: Timing { ready_delay_ms: 100, ..Timing::default() }, ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
        let mut players: Vec<NetPlayer> = (1..=2u16)
            .map(|n| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
            })
            .collect();
        let mut now = 1000u64;
        let mut run = |players: &mut Vec<NetPlayer>, ms: u64| {
            for _ in 0..ms / 10 {
                now += 10;
                server.step(now);
                players.iter_mut().for_each(|p| drop(p.poll(now)));
            }
        };
        run(&mut players, 1500);
        players[0].create_session("Room", "", 2, 3, 2, 4, false, true, WeatherPick::Dry);
        run(&mut players, 1000);
        let id = players[0].client().room().unwrap().id;
        players[1].join_session(id, "", 5);
        run(&mut players, 1000);
        assert_eq!(players[1].stage(), NetStage::InRoom);
        players.iter_mut().for_each(|p| p.set_ready(true));
        run(&mut players, 1000);
        assert!(players.iter().all(|p| p.stage() == NetStage::Loading), "{:?}", players.iter().map(NetPlayer::stage).collect::<Vec<_>>());
        let me = |p: &NetPlayer| p.me().unwrap();
        // nobody has loaded
        assert!(players.iter().all(|p| p.load_marks().iter().all(|m| *m == LoadMark::Loading)));
        // P1 loads: both see one tick, at P1's slot
        players[0].loaded();
        run(&mut players, 300);
        for p in &players {
            let marks = p.load_marks();
            assert_eq!((marks[me(&players[0])], marks[me(&players[1])]), (LoadMark::Loaded, LoadMark::Loading));
        }
        // P2 leaves the race: it is gone for P1, and the barrier is down for the one that is left
        players[1].leave_session();
        run(&mut players, 300);
        let marks = players[0].load_marks();
        assert_eq!((marks[me(&players[0])], marks[me(&players[1])]), (LoadMark::Loaded, LoadMark::Gone));
        assert!(players[0].go_ms().is_some());
    }

    #[test]
    fn a_manual_player_browses_creates_and_joins() {
        let net = MemNet::new();
        let cfg = ServerConfig { version: "test".into(), seed: Some(1), ..Default::default() };
        let mut server = Server::new(Box::new(net.link(MemNet::addr(0))), cfg);
        let plan = NetPlan { server: MemNet::addr(0), create: false, session: String::new(), password: String::new(), track: 2, laps: 1, min_players: 2, car: 3, weather: WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file: None, daily: false };
        let mut players: Vec<NetPlayer> = (1..=2u16)
            .map(|n| {
                let link: Box<dyn Link> = Box::new(net.link(MemNet::addr(n)));
                let id = Identity { version: "test".into(), ..Identity::new(&format!("P{n}"), [1, 2, 3]) };
                NetPlayer::new(Client::with_link(link, MemNet::addr(0), id), plan.clone())
            })
            .collect();
        let mut lists: Vec<Vec<SessionEntry>> = vec![Vec::new(), Vec::new()];
        let mut refused = Vec::new();
        let said: std::cell::RefCell<Vec<(usize, Option<String>, String)>> = Default::default();
        let left: std::cell::RefCell<Vec<(usize, Reason)>> = Default::default();
        let mut now = 1000u64;
        let mut run = |players: &mut Vec<NetPlayer>, lists: &mut Vec<Vec<SessionEntry>>, refused: &mut Vec<Reason>, ms: u64| {
            for _ in 0..ms / 10 {
                now += 10;
                server.step(now);
                for (i, p) in players.iter_mut().enumerate() {
                    for note in p.poll(now) {
                        match note {
                            NetNote::Sessions(l) => lists[i] = l,
                            NetNote::Refused(why) => refused.push(why),
                            NetNote::Chat { from, text } => said.borrow_mut().push((i, from.map(|f| f.0), text)),
                            NetNote::LeftRoom(why) => left.borrow_mut().push((i, why)),
                            NetNote::Gone(why) => panic!("player {i} gone: {why}"),
                            _ => {}
                        }
                    }
                }
            }
        };
        run(&mut players, &mut lists, &mut refused, 1500);
        assert!(players.iter().all(|p| p.stage() == NetStage::Browsing), "nobody joins by itself");
        assert!(lists.iter().all(Vec::is_empty) && refused.is_empty());
        players[0].create_session("Room", "pw", 2, 3, 2, 4, false, true, WeatherPick::Dry);
        run(&mut players, &mut lists, &mut refused, 1500);
        assert_eq!(players[0].stage(), NetStage::InRoom);
        assert_eq!(lists[1].len(), 1, "the other one sees the session");
        let id = lists[1][0].id;
        assert!(lists[1][0].locked);
        players[1].join_session(id, "wrong", 5);
        run(&mut players, &mut lists, &mut refused, 1000);
        assert_eq!(refused, [Reason::WrongPassword]);
        assert_eq!(players[1].stage(), NetStage::Browsing, "a refusal keeps the connection browsing");
        players[1].join_session(id, "pw", 5);
        run(&mut players, &mut lists, &mut refused, 1000);
        assert_eq!(players[1].stage(), NetStage::InRoom);
        assert_eq!(players[1].client().room().map(|r| r.players.len()), Some(2));
        // nobody readies by itself in the lobby's room
        assert!(players.iter().all(|p| p.client().room().is_some_and(|r| r.players.iter().all(|m| !m.ready))));
        // the room: the owner's track and laps, a car, ready, chat
        players[0].set_track(5);
        players[0].set_laps(4);
        players[1].set_car(7);
        run(&mut players, &mut lists, &mut refused, 500);
        players[1].set_ready(true);
        players[0].say("hello room");
        run(&mut players, &mut lists, &mut refused, 500);
        let room = players[1].client().room().unwrap().clone();
        assert_eq!((room.track, room.laps), (5, 4));
        assert!(room.players.iter().any(|m| m.name == "P2" && m.car == 7 && m.ready) && room.players.iter().any(|m| m.name == "P1" && !m.ready));
        assert!(said.borrow().iter().any(|(i, who, text)| *i == 1 && who.as_deref() == Some("P1") && text == "hello room"), "{:?}", said.borrow());
        // a player that is not the owner may not change the track; the refusal keeps it in the room
        players[1].set_track(2);
        run(&mut players, &mut lists, &mut refused, 500);
        assert_eq!(refused.last(), Some(&Reason::NotOwner));
        assert_eq!(players[1].stage(), NetStage::InRoom);
        // leaving: back to browsing on the same connection, and the list shows the session again
        players[1].leave_session();
        run(&mut players, &mut lists, &mut refused, 1500);
        assert_eq!(*left.borrow(), [(1, Reason::Left)]);
        assert_eq!(players[1].stage(), NetStage::Browsing);
        assert!(players[1].client().room().is_none());
        assert_eq!(lists[1].len(), 1);
        assert_eq!(lists[1][0].players, 1);
    }
}
