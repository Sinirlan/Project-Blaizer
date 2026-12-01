//! The game's network race (#7 phase 3, our design): until the lobby exists (phases 4-5) a race is set up with the
//! debug flags `--net-*` (`motorview::netplay::NetFlags`). `NetGame` is the connection, its clock and, for
//! `--net-host`, the server on a thread; front.rs polls it every frame on every screen (`Game::net_poll`), loads the
//! race the server starts and shows the results it sends.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use motor_net::proto::{GhostKind, GhostRow, PlayerKey, ResultRow, RunResult, NO_KEY};
use motor_sim::replay::GhostPose;
use motor_sim::sheet::LapEnds;
use motor_net::server::ServerHandle;
use motor_net::transport::LinkOptions;
use motorview::netplay::{NetFlags, NetPlan, NetPlayer, NetStage, SeatFile};

/// #578: the player key, read or made once at the interactive start (`init_player_key`); none for headless runs.
static PLAYER_KEY: OnceLock<PlayerKey> = OnceLock::new();

/// Read `player.key` (made on the first start; `hiscore::key_path`). A key that cannot be read or made is said on
/// stderr and the game goes on without one: every room but the weekly challenge works the same.
pub fn init_player_key(path: Option<PathBuf>) {
    let Some(path) = path else { return };
    match motor_net::client::player_key(&path) {
        Ok(key) => {
            let _ = PLAYER_KEY.set(key);
        }
        Err(e) => log::warn!(target: "data", "player key: {e} (the weekly challenge will not know this player)"),
    }
}

fn player_key() -> PlayerKey {
    PLAYER_KEY.get().copied().unwrap_or(NO_KEY)
}

/// The race the server started, as `race_plan` needs it.
#[derive(Debug, Clone)]
pub struct NetLoad {
    /// the .trk number
    pub track: u32,
    pub laps: u32,
    /// car ids by slot
    pub cars: Vec<u32>,
    pub me: usize,
    /// the players' names and colours by slot
    pub names: Vec<(String, [u8; 3])>,
    /// the room records this race (`Room::record`, #412): the R icon and the notice
    pub record: bool,
    /// the server's weather for every racer (#638, `StartLoading::weather`)
    pub weather: motor_sim::Weather,
}

/// The recording of the last race (#412) on its way to `Demos/`: offered by the server after the results, asked for
/// once the player has named it, written when it has come.
#[derive(Debug, Default)]
pub struct TapeState {
    /// the server offered recording `id`; the requester asks about it when the player is on a screen that has room
    /// for it. The name is the room's record name, offered as the file name.
    pub offer: Option<(u32, String)>,
    /// the player said yes: recording `id` is coming in as `name`, `pct` percent so far
    pub job: Option<TapeJob>,
}

#[derive(Debug)]
pub struct TapeJob {
    pub id: u32,
    pub name: String,
    pub pct: u32,
}

pub struct NetGame {
    pub player: NetPlayer,
    /// `--net-host`: the server on a thread; it stops when this is dropped
    _host: Option<ServerHandle>,
    epoch: Instant,
    /// the race being loaded or run
    pub load: Option<NetLoad>,
    /// the server's results of the race, until the race ends on them
    pub results: Option<Vec<ResultRow>>,
    /// REMASTER (#553): every car's laps as the server reported them (`LapDone`, `CarFinished`), by slot, for the
    /// Results screen's Laps and Race chart tabs
    pub laps: Vec<LapEnds>,
    /// the recording of the last race (#412)
    pub tape: TapeState,
    /// #554: a restarted game's rejoin that the player has not answered yet: the seat is taken and the race is known
    /// (`load`), but it loads only when the requester says yes
    pub offer: bool,
    /// #554: this game came back into a running race (`NetNote::Rejoin`): the loading screen and the race say so
    pub rejoined: bool,
    /// #578: the weekly run's end (`RunOver`), until the run ends on it
    pub run_over: Option<RunResult>,
}

/// #578 (our design): a weekly run as the race draws it, brought up to date by `drive` every frame.
#[derive(Debug, Clone, Default)]
pub struct DailyRun {
    /// the best-lap ghosts where the cars are drawn (the view time), with their kind
    pub ghosts: Vec<(GhostKind, GhostPose)>,
    /// who they are (`DailyGhosts`)
    pub rows: Vec<GhostRow>,
    /// the player's place in THIS WEEK and of how many (the card)
    pub rank: Option<u32>,
    pub ranked: u32,
    /// the run's best valid attempt (the seat, as the server last told it)
    pub best_ms: Option<u32>,
}

impl DailyRun {
    /// The frame's ghosts and numbers; `me` is the player's grid slot.
    pub fn update(&mut self, p: &mut NetPlayer, race: &motor_sim::Race, me: usize) {
        self.ghosts = p.tape_poses(motorview::netplay::tape_view_ms(race));
        let mine = p.client().player();
        let d = p.daily();
        self.rows.clone_from(&d.ghosts);
        (self.rank, self.ranked) = d.card.as_ref().map_or((None, 0), |c| (c.rank, c.ranked));
        self.best_ms = d.seats.get(me).filter(|s| Some(s.player) == mine).and_then(|s| s.best_ms);
    }
}

impl NetGame {
    /// A new race: no laps yet for `cars` slots.
    pub fn laps_reset(&mut self, cars: usize) {
        self.laps = vec![LapEnds::default(); cars];
    }

    /// The server booked lap `lap` of `slot` at race time `ms`.
    pub fn lap_done(&mut self, slot: u8, lap: u8, ms: u32) {
        if let Some(l) = self.laps.get_mut(usize::from(slot)) {
            l.lap_done(lap, ms);
        }
    }

    /// The server booked `slot`'s finish at `ms` of the race's `laps` laps.
    pub fn car_finished(&mut self, slot: u8, ms: u32) {
        let laps = self.load.as_ref().map_or(0, |l| l.laps.min(255) as u8);
        if let Some(l) = self.laps.get_mut(usize::from(slot)) {
            l.finished(laps, ms);
        }
    }

    /// Connect (and host) as the flags say; `car`, `track` and `laps` are the defaults they override.
    #[allow(clippy::too_many_arguments)]
    pub fn start(flags: &NetFlags, root: &std::path::Path, car: u8, track: u8, laps: u8, name: &str, colour: [u8; 3], horn: &str) -> Result<NetGame, String> {
        let (plan, host) = flags.start(car, track, laps, |l| {
            if !l.verbose {
                // the local server's lines carry names and addresses: the log gets them at debug, redacted like every line
                log::debug!(target: "net", "[server] {}", l.text);
            }
        })?;
        match plan.rejoin {
            Some(_) => log::info!(target: "net", "rejoining a session on {}", motorview::netplay::server_kind(&plan.server)),
            None if plan.daily => log::info!(target: "net", "entering the weekly challenge on {}", motorview::netplay::server_kind(&plan.server)),
            None => log::info!(target: "net", "{} a session on {}", if plan.create { "opening" } else { "joining" }, motorview::netplay::server_kind(&plan.server)),
        }
        // a name the server takes (empty is refused)
        let name = if name.trim().is_empty() { "Player" } else { name };
        let player = NetPlayer::connect(plan, name, colour, horn, motorview::netplay::fingerprint(root), player_key()).map_err(|e| format!("multiplayer: {e}"))?;
        Ok(NetGame { player, _host: host, epoch: Instant::now(), load: None, results: None, laps: Vec::new(), tape: TapeState::default(), offer: false, rejoined: false, run_over: None })
    }

    /// The lobby's connection (#7 phase 5): a manual plan that only browses until the page creates or joins a session.
    /// `host` is Host on this PC's server, which stops with this. `seat_file` (#554): where a race keeps its seat for a
    /// rejoin after a restart; none for Host on this PC (the server ends with the game, there is nothing to come back to).
    pub fn lobby(server: std::net::SocketAddr, root: &std::path::Path, name: &str, colour: [u8; 3], horn: &str, host: Option<ServerHandle>, seat_file: Option<std::path::PathBuf>) -> Result<NetGame, String> {
        let seat_file = seat_file.filter(|_| host.is_none());
        let plan = NetPlan { server, create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: motor_net::proto::WeatherPick::Dry, link: LinkOptions::default(), manual: true, rejoin: None, seat_file, daily: false };
        let name = if name.trim().is_empty() { "Player" } else { name };
        let player = NetPlayer::connect(plan, name, colour, horn, motorview::netplay::fingerprint(root), player_key()).map_err(|e| format!("multiplayer: {e}"))?;
        Ok(NetGame { player, _host: host, epoch: Instant::now(), load: None, results: None, laps: Vec::new(), tape: TapeState::default(), offer: false, rejoined: false, run_over: None })
    }

    /// #554: ask the server for the seat in `seat` (a restarted game, `SeatFile::read_fresh`). The connection takes the seat
    /// at once; the race it answers with waits for the player's yes (`offer`), and the seat file stays up to date as in any race.
    pub fn rejoin(seat: SeatFile, seat_file: std::path::PathBuf, root: &std::path::Path, name: &str, colour: [u8; 3], horn: &str) -> Result<NetGame, String> {
        let plan = NetPlan { server: seat.server, create: false, session: String::new(), password: String::new(), track: 1, laps: 1, min_players: 2, car: 1, weather: motor_net::proto::WeatherPick::Dry, link: LinkOptions::default(), manual: false, rejoin: Some(seat), seat_file: Some(seat_file), daily: false };
        let name = if name.trim().is_empty() { "Player" } else { name };
        let player = NetPlayer::connect(plan, name, colour, horn, motorview::netplay::fingerprint(root), player_key()).map_err(|e| format!("multiplayer: {e}"))?;
        Ok(NetGame { player, _host: None, epoch: Instant::now(), load: None, results: None, laps: Vec::new(), tape: TapeState::default(), offer: true, rejoined: false, run_over: None })
    }

    /// The local clock the connection runs on, ms.
    pub fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Leave (the server counts it as leaving the race).
    pub fn close(&mut self) {
        let now = self.now_ms();
        self.player.close(now);
    }
}

impl NetGame {
    /// #554: the connection is in a race with a seat file: ending the game now keeps the seat for a rejoin.
    pub fn keeps_seat(&self) -> bool {
        // #578: never a weekly run (the server holds no run for a rejoin)
        self.player.plan().seat_file.is_some() && !self.player.run() && matches!(self.player.stage(), NetStage::Loading | NetStage::Racing)
    }
}

impl Drop for NetGame {
    /// A game that ends in a running race (the window closed) says no goodbye, like a crash: the server holds the seat
    /// for `RejoinTimeout` (#554). A real leave (`Game::net_leave_race`) calls `close` first.
    fn drop(&mut self) {
        if !self.keeps_seat() {
            self.close();
        }
    }
}
