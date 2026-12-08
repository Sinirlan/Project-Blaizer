//! The weekly challenge (#578, our design; nothing of it is in the original, whose DirectPlay had no such mode): one
//! track, car and weather (#638) for everybody for one UTC week, a few attempts a day, standings and reputation. Code and files say
//! `daily` (`DailyDir`, the config keys); the player reads WEEKLY.
//!
//! - Phase 1: the server's memory of it: who the players are and which names they hold (`store`), and the week's roll
//!   (`roll`) on the server's UTC clock (`calendar`, `Server::set_unix_ms`), all kept in `DailyDir`.
//! - Phase 2a: the room (`room`: seats, queue, runs, lap checks, the relay) and the week's results (`book`). `Daily`
//!   plans each run (the week, the day it counts for, the player's attempts: `store::Player::bank_on`), spends an
//!   attempt when its lap starts and books its time when it ends.
//! - Phase 2b: the standings and what a viewer sees of them (`standings`, `Daily::table`, blind Sunday), the card's
//!   `Summary` with the rank change since the last visit (`Daily::seen`), reputation awarded once a day is final, with
//!   seasons and tiers (`reputation`), and the pinned files an official time needs (`store::Reference`).
//! - Phase 4: the best-lap ghosts (`ghost`): every player's lap of the week kept as a tape (`Tapes`), a LEADER and a
//!   MY BEST ghost for each timed lap of a run (`Daily::pick`), and the admin's `daily replay`.
//!
//! **Midnight and Monday.** A run keeps the day it started on until it ends or until `DailyGrace` after that day ended;
//! then its laps count for today if it is still the same week, and it ends if the week is over (its spends always came
//! from its own day's bank, so an old-week run never takes from the new week's).
//!
//! `Daily` does no I/O: what it changes comes out of `drain_writes` as whole files and `drain_tapes`, and the server's
//! `daily_writer` thread writes them (`store::Job`). Two clocks come in: `now`, the server's own (`StartAt`, timeouts), and
//! `unix_ms`, UTC (days and weeks).

pub mod book;
pub mod calendar;
pub mod feed;
pub mod ghost;
pub mod reputation;
pub mod roll;
pub mod room;
pub mod standings;
pub mod store;

use std::collections::BTreeMap;
use std::path::PathBuf;

use std::sync::Arc;

use book::Book;
use calendar::{Day, Week};
use feed::Feed;
use ghost::{LapTape, Tapes};
use reputation::{Rep, Reputation, Season, Tier, REPUTATION_FILE};
use room::{Changes, Event, Member, Plan, Room, RunEnd, RunPhase, RunReport, Spot, MAX_RUN_ATTEMPTS};
use standings::{Kind, Row, See, Standing, Table};
use store::{KeyHash, Loaded, Players, Register, Reference, TapeWrite, WeekRoll, Write, WEEKS_KEPT};

use crate::proto::{ClientMsg, DailyCard, DailySpot, Fingerprint, GhostKind, GhostRow, Phase, PlayerId, PlayerKey, Profile, Reason, RosterRow, SeatRow, ServerMsg, SessionEntry, TablePage, TableRow, DAILY_ID, DAILY_NAME};
use crate::session::{Out, Timing};
use crate::weather::{Weather, RAIN_PERMILLE};

/// The weekly challenge's settings (the `Daily*` keys of `motorhead-server.cfg`, `config`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyCfg {
    /// the server has a weekly room (`Daily`)
    pub on: bool,
    /// where it keeps its files (`DailyDir`); needed while `on` (`Settings::check`)
    pub dir: Option<PathBuf>,
    /// the tracks and cars a week may roll (`DailyTracks`, `DailyCars`)
    pub tracks: Vec<u8>,
    pub cars: Vec<u8>,
    /// #638: a week rolls wet this often, in percent (`DailyRain`); RedRock never, 0 = always dry
    pub rain: u8,
    /// new attempts each UTC day (`DailyAttempts`)
    pub attempts: u32,
    /// the most attempts a player can have saved up (`DailyBank`), at least `attempts`
    pub bank: u32,
    /// the week's last 24 hours hide new top-10 times (`DailyBlind`)
    pub blind: bool,
    /// the most the best-lap tapes may take on disk, bytes (`DailyTapeMb`)
    pub tape_bytes: usize,
    /// players in the room at most (`DailyMax`)
    pub max: usize,
    /// a run that started before midnight or Monday counts for the old day or week this long (`DailyGrace`)
    pub grace_ms: u64,
    /// #784: the feed's file (`FeedFile`): what happens in the week is appended there as JSON lines, for `motorhead-discord`
    pub feed: Option<PathBuf>,
}

impl Default for DailyCfg {
    fn default() -> DailyCfg {
        DailyCfg { on: false, dir: None, tracks: (1..=8).collect(), cars: (1..=10).collect(), rain: (RAIN_PERMILLE / 10) as u8, attempts: 10, bank: 30, blind: true, tape_bytes: 64 << 20, max: 32, grace_ms: 30 * 60_000, feed: None }
    }
}

/// How a player's week rank moved since the last visit (`Daily::seen`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// places gained (negative: lost)
    pub places: i32,
    /// for a lost place: the player now ahead who improved last since the visit
    pub beaten_by: Option<String>,
}

/// The weekly challenge as one player sees it (the INTERNET tab's card, phase 3's `DailySummary`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub week: Week,
    pub track: u8,
    pub car: u8,
    /// #638: every run's weather this week
    pub weather: Weather,
    /// new attempts a day
    pub per_day: u32,
    /// attempts the player has now (a newcomer: one day's)
    pub available: u32,
    /// attempts used today
    pub used_today: u32,
    /// the player's own lap that counts this week (always shown to its owner) and whether it is official
    pub best: Option<(u32, bool)>,
    /// its place in THIS WEEK, of `ranked`
    pub rank: Option<u32>,
    pub ranked: u32,
    /// since the last visit this week; `None` without a rank then or now
    pub change: Option<Change>,
    /// the second place's time minus the leader's; `None` with fewer than two, or when blind Sunday hides either
    pub leader_gap_ms: Option<u32>,
    /// until the week ends (Monday 00:00 UTC)
    pub ends_in_ms: u64,
    /// blind Sunday is on now
    pub blind: bool,
    /// runs of this week on the track now
    pub on_track: u32,
    pub rep: Rep,
    pub tier: Tier,
}

impl Summary {
    /// As the protocol sends it (`ServerMsg::DailySummary`).
    pub fn card(&self) -> DailyCard {
        let sat16 = |v: u32| v.min(u32::from(u16::MAX)) as u16;
        DailyCard {
            year: self.week.year.clamp(0, i64::from(u16::MAX)) as u16,
            week: self.week.week as u8,
            track: self.track,
            car: self.car,
            weather: self.weather,
            per_day: self.per_day.min(255) as u8,
            available: sat16(self.available),
            used_today: sat16(self.used_today),
            best_ms: self.best.map(|b| b.0),
            official: self.best.is_some_and(|b| b.1),
            rank: self.rank,
            ranked: self.ranked,
            change: self.change.as_ref().map(|c| c.places.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16),
            beaten_by: self.change.as_ref().and_then(|c| c.beaten_by.clone()).unwrap_or_default(),
            leader_gap_ms: self.leader_gap_ms,
            ends_in_ms: self.ends_in_ms.min(u64::from(u32::MAX)) as u32,
            blind: self.blind,
            on_track: self.on_track.min(255) as u8,
            rep_season: self.rep.season,
            rep_total: self.rep.total,
            tier: self.tier as u8,
        }
    }
}

/// `2d 4h`, `3h 12m`, `5m` for a time to come.
fn span_text(ms: u64) -> String {
    let m = ms / 60_000;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

/// A player's lap of the week for the admin's `daily replay`.
#[derive(Debug, Clone)]
pub struct Replay {
    /// what the admin is told
    pub line: String,
    /// the name the race archive gives it: `2026-W47-NAME`
    pub archive_name: String,
    pub ms: u32,
    /// the lap as a recording (`ghost::LapTape::encode`)
    pub tape: Arc<[u8]>,
}

/// The server's weekly challenge: its players, the weeks it rolled, their results and the room.
pub struct Daily {
    cfg: DailyCfg,
    seed: u64,
    /// the keys and name claims (#865: the server's, while the weekly is on)
    reg: Register,
    /// the newest `WEEKS_KEPT` rolls, oldest first
    weeks: Vec<WeekRoll>,
    /// their results
    books: BTreeMap<Week, Book>,
    rep: Reputation,
    reference: Reference,
    /// every player's lap of the week, the ghosts' tapes
    tapes: Tapes,
    room: Room,
    /// runs that ended, for their players (phase 3 sends `RunOver`)
    run_over: Vec<(PlayerId, RunReport)>,
    log: Vec<String>,
    /// files to write, one per file (the newest text)
    writes: Vec<Write>,
    /// #816: the official laps timed since `drain_laps`, for the server's records
    laps: Vec<WeeklyLap>,
    /// #835: official laps timed whose tape is still to come, by player and attempt (`Event::LapTaped`; `RunOver` lets
    /// the rest go without one)
    pending_uploads: Vec<(PlayerId, u8, WeeklyUpload)>,
    /// #835: official laps ready for the race report, since `drain_uploads`
    uploads: Vec<WeeklyUpload>,
    /// #784: what is told in the feed (`feed`)
    feed: Feed,
    /// the week whose blind Sunday was told since the start
    blind_sent: Option<Week>,
}

/// #816: an official weekly lap, for the records (`Daily::drain_laps`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeeklyLap {
    pub hash: KeyHash,
    pub name: String,
    pub track: u8,
    pub car: u8,
    pub wet: bool,
    pub ms: u32,
    /// ms since 1970, UTC
    pub at_ms: u64,
}

/// #835: an official weekly lap for the race report (`Daily::drain_uploads`), with its tape once that is final.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeeklyUpload {
    /// `at_ms` is when the lap ended: it started `ms` before
    pub lap: WeeklyLap,
    /// the player's colour and profile when the lap ended
    pub colour: [u8; 3],
    pub profile: Option<Profile>,
    /// the lap's ghost tape; none for a lap that was not taped (no states came, or over `ghost::LAP_STATES_MAX`)
    pub tape: Option<Arc<LapTape>>,
}

impl Daily {
    /// The weekly challenge as `store::open` read it (a test may start from `Loaded::default()`); `timing` is the
    /// sessions' (`ServerConfig::timing`): load and lap timeouts, the countdown, the lap time checks.
    pub fn new(cfg: DailyCfg, mut loaded: Loaded, timing: Timing) -> Daily {
        let seed = loaded.seed();
        let reg = Register::take(&mut loaded);
        let books = loaded.books.into_iter().map(|b| (b.week, b)).collect();
        let room = Room::new(timing, cfg.max);
        let tapes = Tapes::new(cfg.tape_bytes, loaded.tapes);
        let feed = Feed::new(cfg.feed.is_some(), std::mem::take(&mut loaded.feed_seen));
        let log = loaded.skipped.iter().map(|f| format!("weekly: {f} in DailyDir is not a lap tape: left out")).collect();
        Daily { cfg, seed, reg, weeks: loaded.weeks, books, rep: loaded.reputation, reference: loaded.reference, tapes, room, run_over: Vec::new(), log, writes: Vec::new(), laps: Vec::new(), pending_uploads: Vec::new(), uploads: Vec::new(), feed, blind_sent: None }
    }

    /// Runs that start from now on are watched by the telemetry, or not (#715, `Telemetry`).
    pub fn set_telemetry(&mut self, on: bool) {
        self.room.telemetry = on;
    }

    /// The laps kept for the ghosts.
    pub fn tapes(&self) -> &Tapes {
        &self.tapes
    }

    pub fn cfg(&self) -> &DailyCfg {
        &self.cfg
    }

    pub fn players(&self) -> &Players {
        &self.reg.players
    }

    /// The keys and name claims (#865).
    pub fn register(&self) -> &Register {
        &self.reg
    }

    /// The keys and name claims to change (#865 `name move`); `save_register` writes them.
    pub fn register_mut(&mut self) -> &mut Register {
        &mut self.reg
    }

    /// `players.txt` and `aliases.txt` as the register has them now.
    pub fn save_register(&mut self) {
        self.save_players();
        let w = self.reg.write_aliases();
        self.queue(w);
    }

    pub fn room(&self) -> &Room {
        &self.room
    }

    /// The newest week rolled (this week's, once `tick` has seen this week).
    pub fn week(&self) -> Option<&WeekRoll> {
        self.weeks.last()
    }

    /// The rolls kept in memory, oldest first.
    pub fn weeks(&self) -> &[WeekRoll] {
        &self.weeks
    }

    /// A kept week's results.
    pub fn book(&self, week: Week) -> Option<&Book> {
        self.books.get(&week)
    }

    /// Everybody's reputation.
    pub fn reputation(&self) -> &Reputation {
        &self.rep
    }

    /// The files an official time needs.
    pub fn reference(&self) -> &Reference {
        &self.reference
    }

    /// The hash the server knows player key `key` by; `None` for no key.
    pub fn hash_key(&self, key: &PlayerKey) -> Option<KeyHash> {
        self.reg.hash_key(key)
    }

    /// A lap on `track` with `car` is official with the default physics tuning and an allowed install's or the pinned files
    /// (`Reference::official`).
    pub fn official(&self, fp: &Fingerprint, track: u8, car: u8) -> bool {
        self.reference.official(fp, track, car)
    }

    /// Pin the track and car files of `fp`, the game of the trusted player `name` (the admin's `daily pin`): from the
    /// next run on, a time with them is official too, besides the allowed installs' (#864). `false` (nothing pinned) for a game that reported no files.
    pub fn pin(&mut self, fp: &Fingerprint, name: &str, unix_ms: u64) -> bool {
        if !fp.reported() {
            return false;
        }
        self.reference = Reference::of(fp, name, unix_ms);
        let w = self.reference.write();
        self.queue(w);
        self.log.push(format!("weekly: the track and car files of {name}'s game are pinned; other files than these and the allowed installs' make a time unofficial"));
        true
    }

    /// #838: the admin's `daily unpin`: no files are pinned any more, so only the allowed installs' files are official (#864).
    /// `false` when nothing was pinned.
    pub fn unpin(&mut self) -> bool {
        if self.reference.pinned.is_none() {
            return false;
        }
        self.reference = Reference::default();
        let w = self.reference.write();
        self.queue(w);
        self.log.push("weekly: the pinned track and car files are gone; only the allowed installs' files are official".into());
        true
    }

    /// The admin's `daily strike NAME`: the laps of the player holding `name` no longer count this week (the attempts stay
    /// used; a run still on the track goes on, and its later laps count). A day already final gives its points again
    /// without them: the struck player's go, the players who move up get theirs. The answer is a line for the admin.
    pub fn strike(&mut self, name: &str, unix_ms: u64) -> Result<String, String> {
        let today = Day::from_unix_ms(unix_ms);
        let week = Week::of(today);
        let p = self.reg.players.holder(name, today).ok_or_else(|| format!("nobody holds the name \"{name}\" in the weekly challenge"))?;
        let (hash, name) = (p.hash, p.name.clone());
        let Some(before) = self.books.get(&week).cloned() else { return Err(format!("{name} has no time this week")) };
        let days = self.book_mut(week).strike(&hash);
        if days.is_empty() {
            return Err(format!("{name} has no time this week"));
        }
        // nobody chases a struck lap
        self.tapes.remove(week, &hash);
        let mut changed = false;
        let final_days: Vec<Day> = days.iter().copied().filter(|d| self.day_final(*d)).collect();
        for d in final_days {
            let (old, new) = (standings::day_awards(&before, d), self.books.get(&week).map(|b| standings::day_awards(b, d)).unwrap_or_default());
            let who: std::collections::BTreeSet<KeyHash> = old.keys().chain(new.keys()).copied().collect();
            for h in who {
                let delta = i64::from(new.get(&h).copied().unwrap_or(0)) - i64::from(old.get(&h).copied().unwrap_or(0));
                changed |= self.rep.adjust(h, delta, Season::of_day(d));
            }
        }
        self.save_week(week);
        if changed {
            let text = self.rep.render();
            self.queue(Write { file: REPUTATION_FILE.into(), text });
        }
        let days: Vec<String> = days.iter().map(Day::to_string).collect();
        Ok(format!("{name}'s times of {week} are struck ({}){}", days.join(", "), if changed { "; the days already final gave their points again" } else { "" }))
    }

    /// The admin's `daily reroll`: this week gets another track and car (and the new track's weather), avoiding the ones it has (and the last weeks'
    /// tracks when the pool allows). Only before anybody used an attempt this week and while no run of it is on the
    /// track, so nobody loses one.
    pub fn reroll(&mut self, unix_ms: u64) -> Result<String, String> {
        let week = Week::of_unix_ms(unix_ms);
        let i = self.weeks.iter().position(|w| w.week == week).ok_or("this week is not rolled yet")?;
        let used = self.books.get(&week).is_some_and(|b| b.entries().any(|(_, _, e)| e.used > 0));
        if used || self.room.runs().any(|(_, r)| r.plan.week == week) {
            return Err("too late: attempts of this week have been used (a reroll is for a week nobody has driven yet)".into());
        }
        let old = self.weeks[i].clone();
        // this week's track first, then the weeks before, newest first
        let recent: Vec<u8> = std::iter::once(old.track).chain(self.weeks[..i].iter().rev().filter(|w| w.week.index() >= week.index() - roll::AVOID_WEEKS as i64).map(|w| w.track)).collect();
        let (track, car) = roll::roll(week, &self.cfg.tracks, &self.cfg.cars, &recent, Some(old.car), self.seed.rotate_left(17));
        let weather = roll::weather(week, track, self.cfg.rain, self.seed.rotate_left(17));
        self.weeks[i] = WeekRoll { track, car, weather, rolled_ms: unix_ms / 1000 * 1000, ..old.clone() };
        self.save_week(week);
        self.feed_roll(unix_ms);
        let text = format!("weekly challenge {week} rerolled: track {track}, car {car}, weather {} (was track {}, car {}, weather {})", weather.name(), old.track, old.car, old.weather.name());
        self.log.push(text.clone());
        Ok(text)
    }

    /// The weekly challenge in one line, for the admin's `daily`.
    pub fn status(&self, unix_ms: u64) -> String {
        let Some(roll) = self.weeks.last().filter(|w| w.week == Week::of_unix_ms(unix_ms)) else { return "the weekly challenge has not rolled this week yet".into() };
        let today = Day::from_unix_ms(unix_ms);
        let book = self.books.get(&roll.week);
        let top = |rows: Vec<Standing>| if rows.is_empty() { "nobody".to_owned() } else { format!("{} drivers, {}", rows.len(), self.podium(&rows)) };
        let runs: Vec<String> = self.room.runs().map(|(s, r)| format!("{} (seat {s}, lap {}/{})", r.name, r.laps_done + 1, r.laps)).collect();
        let pinned = self.reference.pinned.as_ref().map_or_else(|| "no files pinned".to_owned(), |(n, ms)| format!("files pinned from {n}'s game on {}", Day::from_unix_ms(*ms)));
        format!(
            "weekly challenge {}: track {}, car {}, weather {}, {} attempts a day (bank {}), ends in {}; room {} of {}, on track: {}; {} queued; this week: {}; today: {}; {} players known; {pinned}; {} best-lap tapes, {:.1} of {} MB",
            roll.week,
            roll.track,
            roll.car,
            roll.weather.name(),
            roll.attempts,
            self.cap(roll.attempts),
            span_text(roll.week.ends_at_ms().saturating_sub(unix_ms)),
            self.room.members().len(),
            self.cfg.max,
            if runs.is_empty() { "nobody".into() } else { runs.join(", ") },
            self.room.queue().len(),
            top(book.map(standings::week).unwrap_or_default()),
            top(book.map(|b| standings::day(b, today)).unwrap_or_default()),
            self.reg.players.len(),
            self.tapes.len(),
            self.tapes.bytes() as f64 / f64::from(1 << 20),
            self.tapes.cap() >> 20,
        )
    }

    /// The admin's `daily replay NAME`: this week's lap of the player holding `name`, to look at before a strike.
    pub fn replay(&self, name: &str, unix_ms: u64) -> Result<Replay, String> {
        let today = Day::from_unix_ms(unix_ms);
        let week = Week::of(today);
        let p = self.reg.players.holder(name, today).ok_or_else(|| format!("nobody holds the name \"{name}\" in the weekly challenge"))?;
        let lap = self.tapes.tape(week, &p.hash).ok_or_else(|| format!("{} has no lap of {week} kept", p.name))?;
        let line = format!("{}'s lap of {week}: {} ({}), {} states, kept in DailyDir as {}", p.name, room::clock_text(lap.ms), if lap.official { "official" } else { "unofficial" }, lap.states.len(), LapTape::file(week, &p.hash));
        Ok(Replay { line, archive_name: format!("{week}-{}", p.name), ms: lap.ms, tape: lap.encode().into() })
    }

    /// Player `hash`'s reputation tier, as the protocol sends it.
    pub fn tier_of(&self, hash: &KeyHash) -> u8 {
        Tier::of(self.rep.get(hash).total) as u8
    }

    /// The weekly room's line in the session list.
    pub fn entry(&self) -> SessionEntry {
        let runs = self.room.runs().count();
        SessionEntry {
            id: DAILY_ID,
            name: DAILY_NAME.into(),
            track: self.weeks.last().map_or(0, |w| w.track),
            laps: 0,
            players: self.room.members().len().min(255) as u8,
            max_players: self.cfg.max.min(255) as u8,
            locked: false,
            phase: if runs > 0 { Phase::Racing } else { Phase::Lobby },
        }
    }

    /// Who is in the room, as `DailyRoster` lists them.
    pub fn roster(&self) -> Vec<RosterRow> {
        self.room
            .members()
            .iter()
            .map(|m| {
                let (spot, at) = match m.spot {
                    Spot::Idle => (DailySpot::Idle, 0),
                    Spot::Queued => (DailySpot::Queued, self.room.queue().iter().position(|&p| p == m.id).unwrap_or(0).min(255) as u8),
                    Spot::Seat(s) => (DailySpot::Driving, s),
                };
                RosterRow { id: m.id, name: m.name.clone(), colour: m.colour, tier: self.tier_of(&m.hash), spot, at }
            })
            .collect()
    }

    /// The 8 seats, as `DailySeats` sends them.
    pub fn seats(&self) -> Vec<SeatRow> {
        (0..room::SEATS)
            .map(|s| {
                let Some(r) = self.room.seat(s) else { return SeatRow::default() };
                let m = self.room.member(r.player);
                let phase = match r.phase {
                    RunPhase::Loading { .. } => Phase::Loading,
                    RunPhase::Countdown => Phase::Countdown,
                    RunPhase::Driving => Phase::Racing,
                };
                SeatRow {
                    player: r.player,
                    name: r.name.clone(),
                    colour: m.map_or([0; 3], |m| m.colour),
                    horn: m.map_or_else(String::new, |m| m.horn.clone()),
                    tier: self.tier_of(&r.hash),
                    phase: Some(phase),
                    week: r.plan.week.week as u8,
                    laps_done: r.laps_done,
                    laps: r.laps,
                    best_ms: r.attempts.iter().filter(|a| a.void.is_none()).map(|a| a.ms).min(),
                }
            })
            .collect()
    }

    /// Page `page` of table `kind` as `see` may see it, as `DailyTable` sends it (`table`).
    pub fn page(&self, kind: Kind, page: u32, see: See, unix_ms: u64) -> TablePage {
        let t = self.table(kind, page, see, unix_ms);
        let me = |h: &KeyHash| matches!(see, See::Player(m) if m == *h);
        let week = |w: Week| (w.year.clamp(0, i64::from(u16::MAX)) as u16, w.week as u8);
        TablePage {
            kind,
            week: t.week.map(week),
            day: t.day.map(|d| d.0.clamp(0, i64::from(u32::MAX - 1)) as u32),
            season: t.season.map(|s| (s.year.clamp(0, i64::from(u16::MAX)) as u16, s.quarter)),
            closed: t.closed,
            page: t.page.min(u32::from(u16::MAX)) as u16,
            pages: t.pages.min(u32::from(u16::MAX)) as u16,
            total: t.total,
            rows: t.rows.iter().map(|r| TableRow { place: r.place, name: r.name.clone(), ms: r.ms, official: r.official, points: r.points, tier: r.tier as u8, me: me(&r.hash) }).collect(),
        }
    }

    /// The timers: runs whose day's grace is over; the room's own timers; reputation for the days that are final; at a
    /// new week its roll; free seats for the queue. The answer is the log lines since the last call (also the room's).
    pub fn tick(&mut self, now: u64, unix_ms: u64, out: &mut Out) -> Vec<String> {
        self.grace(unix_ms, out);
        self.room.tick(now, out);
        self.apply(unix_ms, out);
        // before the roll, which may drop the oldest week's results
        self.award(unix_ms);
        self.roll(unix_ms);
        self.feed_blind(unix_ms);
        self.settle(now, unix_ms, out);
        let mut lines = std::mem::take(&mut self.log);
        lines.append(&mut self.room.log);
        lines.append(&mut self.tapes.log);
        lines
    }

    /// A new week rolls its track, car and weather. A week rolled before (also by an earlier run of the server) stays as it was,
    /// even when the pools have changed since.
    fn roll(&mut self, unix_ms: u64) {
        let week = Week::of_unix_ms(unix_ms);
        if self.weeks.last().is_some_and(|w| w.week >= week) {
            return;
        }
        // the tracks of the weeks just before this one, newest first, and last week's car
        let recent: Vec<u8> = self.weeks.iter().rev().filter(|w| w.week.index() >= week.index() - roll::AVOID_WEEKS as i64).map(|w| w.track).collect();
        let last_car = self.weeks.last().filter(|w| w.week.index() == week.index() - 1).map(|w| w.car);
        let (track, car) = roll::roll(week, &self.cfg.tracks, &self.cfg.cars, &recent, last_car, self.seed);
        let weather = roll::weather(week, track, self.cfg.rain, self.seed);
        self.weeks.push(WeekRoll { week, track, car, weather, attempts: self.cfg.attempts, rolled_ms: unix_ms / 1000 * 1000 });
        if self.weeks.len() > WEEKS_KEPT {
            self.weeks.remove(0);
        }
        let first = self.weeks[0].week;
        self.books.retain(|w, _| *w >= first);
        self.tapes.unload_before(first);
        self.books.insert(week, Book::new(week));
        self.save_week(week);
        let ends = Day::from_unix_ms(week.ends_at_ms());
        self.log.push(format!("weekly challenge {week}: track {track}, car {car}, weather {}, {} attempts a day, until Monday {ends} 00:00 UTC", weather.name(), self.cfg.attempts));
        self.feed_roll(unix_ms);
    }

    /// Runs whose day ended `grace_ms` ago: on this week they count for today from now on, an old week's end.
    fn grace(&mut self, unix_ms: u64, out: &mut Out) {
        let today = Day::from_unix_ms(unix_ms);
        let grace = self.cfg.grace_ms;
        let due: Vec<(usize, Week, Day, String)> = self.room.runs().filter(|(_, r)| r.plan.day < today && unix_ms >= Day(r.plan.day.0 + 1).start_ms() + grace).map(|(s, r)| (s, r.plan.week, r.plan.day, r.name.clone())).collect();
        for (seat, week, day, name) in due {
            if week == Week::of(today) {
                self.room.redate(seat, today);
                self.log.push(format!("weekly: {name}'s run outlasted {day} and its grace: its laps count for {today}"));
            } else {
                self.room.end(seat, RunEnd::WeekOver, out);
            }
        }
    }

    /// The last day awarded is `day` or later.
    pub fn day_final(&self, day: Day) -> bool {
        self.rep.done.is_some_and(|d| d >= day)
    }

    /// The week's results can no longer change: its Sunday is awarded.
    pub fn week_final(&self, week: Week) -> bool {
        self.day_final(Day(week.monday().0 + 6))
    }

    /// Reputation for every day that is final (over, and no run of it is left: `grace` moves a run on once its day's
    /// grace is over), in order, from the day after the last one awarded; the season of the first day left.
    fn award(&mut self, unix_ms: u64) {
        let today = Day::from_unix_ms(unix_ms);
        let mut next = match self.rep.done {
            Some(d) => Day(d.0 + 1),
            None => self.weeks.first().map_or(today, |w| w.week.monday()),
        };
        let mut changed = false;
        while next < today && !self.room.runs().any(|(_, r)| r.plan.day == next) {
            let week = Week::of(next);
            let season = self.rep.season;
            // #784: the tiers before the week's last day gives its points
            let tiers = if next.weekday() == 6 { self.feed_tiers(week) } else { BTreeMap::new() };
            changed |= self.rep.award(next, self.books.get(&week));
            if season.is_some_and(|s| Some(s) != self.rep.season) {
                self.log_season(season.unwrap_or(Season::of(week)), unix_ms);
            }
            self.log_day(next);
            if next.weekday() == 6 {
                self.feed_final(week, &tiers, unix_ms);
                self.finalise_tapes(week);
            }
            next = Day(next.0 + 1);
        }
        let season = self.rep.season;
        if self.rep.turn(Season::of_day(next)) {
            changed = true;
            self.log_season(season.unwrap_or(Season::of_day(next)), unix_ms);
        }
        if changed {
            let text = self.rep.render();
            self.queue(Write { file: REPUTATION_FILE.into(), text });
        }
    }

    fn name(&self, hash: &KeyHash) -> String {
        self.reg.players.get(hash).map_or_else(|| "?".into(), |p| p.name.clone())
    }

    /// The top 3 of `rows` for the log: `1. Ann 1:18.000, 2. ...`.
    fn podium(&self, rows: &[Standing]) -> String {
        rows.iter().take(3).enumerate().map(|(i, s)| format!("{}. {} {}{}", i + 1, self.name(&s.hash), room::clock_text(s.lap.ms), if s.official { "" } else { " (unofficial)" })).collect::<Vec<_>>().join(", ")
    }

    /// A day that was awarded, for the log (a day without laps says nothing); its week too on a Sunday.
    fn log_day(&mut self, day: Day) {
        let Some(book) = self.books.get(&Week::of(day)) else { return };
        let rows = standings::day(book, day);
        if !rows.is_empty() {
            let line = format!("weekly: {day} is final: {} ({} drivers)", self.podium(&rows), rows.len());
            self.log.push(line);
        }
        let rows = standings::week(book);
        if day.weekday() == 6 && !rows.is_empty() {
            let line = format!("weekly: {} is final: {} ({} drivers)", book.week, self.podium(&rows), rows.len());
            self.log.push(line);
        }
    }

    /// A season that ended, for the log.
    fn log_season(&mut self, season: Season, unix_ms: u64) {
        if let Some((s, top)) = self.rep.last_season().filter(|(s, _)| *s == season) {
            let line = format!("weekly: season {s} is over: {}", top.iter().enumerate().map(|(i, h)| format!("{}. {}", i + 1, self.name(h))).collect::<Vec<_>>().join(", "));
            self.log.push(line);
        }
        self.feed_season(season, unix_ms);
    }

    /// Whether blind Sunday hides from `see` the time of `s`, at `place` in a table of `week`.
    fn hidden(&self, week: Week, s: &Standing, place: u32, see: See) -> bool {
        self.cfg.blind && !self.week_final(week) && place <= standings::BLIND_TOP && s.lap.at_ms >= standings::blind_from_ms(week) && !see.sees(&s.hash)
    }

    /// Page `page` (from 0) of table `kind` at `unix_ms`, as `see` may see it (`standings`).
    pub fn table(&self, kind: Kind, page: u32, see: See, unix_ms: u64) -> Table {
        let today = Day::from_unix_ms(unix_ms);
        let this = Week::of(today);
        let tier = |h: &KeyHash| Tier::of(self.rep.get(h).total);
        match kind {
            Kind::Week | Kind::Today | Kind::LastWeek => {
                let week = if kind == Kind::LastWeek { Week::from_index(this.index() - 1) } else { this };
                let (rows, points) = match self.books.get(&week) {
                    None => (Vec::new(), Vec::new()),
                    Some(b) if kind == Kind::Today => {
                        let rows = standings::day(b, today);
                        let points = standings::place_points(&rows, &standings::DAY_POINTS).into_iter().zip(&rows).map(|(p, s)| if s.official { p + standings::DAY_LAP_POINT } else { 0 }).collect();
                        (rows, points)
                    }
                    Some(b) if kind == Kind::Week => {
                        let rows = standings::week(b);
                        let points = standings::place_points(&rows, &standings::WEEK_POINTS);
                        (rows, points)
                    }
                    Some(b) => {
                        let (rows, total) = (standings::week(b), standings::week_total(b));
                        let points = rows.iter().map(|s| total.get(&s.hash).copied().unwrap_or(0)).collect();
                        (rows, points)
                    }
                };
                let rows = rows
                    .iter()
                    .zip(points)
                    .enumerate()
                    .map(|(i, (s, points))| {
                        let place = i as u32 + 1;
                        Row { place, hash: s.hash, name: self.name(&s.hash), ms: (!self.hidden(week, s, place, see)).then_some(s.lap.ms), official: s.official, points, tier: tier(&s.hash) }
                    })
                    .collect();
                let mut t = Table::paged(kind, rows, page);
                t.week = Some(week);
                t.day = (kind == Kind::Today).then_some(today);
                t.closed = kind != Kind::Today && self.week_final(week);
                t
            }
            Kind::Season | Kind::AllTime => {
                let all = kind == Kind::AllTime;
                let rows = self
                    .rep
                    .ranking(all)
                    .into_iter()
                    .enumerate()
                    .map(|(i, (h, r))| Row { place: i as u32 + 1, hash: h, name: self.name(&h), ms: None, official: true, points: if all { r.total } else { r.season }, tier: tier(&h) })
                    .collect();
                let mut t = Table::paged(kind, rows, page);
                t.season = (!all).then(|| self.rep.season.unwrap_or(Season::of(this)));
                t
            }
        }
    }

    /// The weekly challenge as player `hash` sees it at `unix_ms`; `None` before this week is rolled.
    pub fn summary(&self, hash: &KeyHash, unix_ms: u64) -> Option<Summary> {
        let today = Day::from_unix_ms(unix_ms);
        let roll = self.weeks.last().filter(|w| w.week == Week::of(today))?;
        let week = roll.week;
        let book = self.books.get(&week);
        let rows = book.map(standings::week).unwrap_or_default();
        let mine = rows.iter().position(|s| s.hash == *hash);
        let rank = mine.map(|i| i as u32 + 1);
        let see = See::Player(*hash);
        let change = book.and_then(|b| b.seen(hash)).and_then(|seen| {
            let (was, now) = (seen.rank?, rank?);
            let places = was as i32 - now as i32;
            // who passed: of those ahead now, the one that improved last since the visit
            let beaten_by = (places < 0).then(|| rows[..now as usize - 1].iter().filter(|s| s.lap.at_ms >= seen.at_ms).max_by_key(|s| s.lap.at_ms).map(|s| self.name(&s.hash))).flatten();
            Some(Change { places, beaten_by })
        });
        let leader_gap_ms = match rows.as_slice() {
            [a, b, ..] if !self.hidden(week, a, 1, see) && !self.hidden(week, b, 2, see) => Some(b.lap.ms - a.lap.ms),
            _ => None,
        };
        let cap = self.cap(roll.attempts);
        let available = self.reg.players.get(hash).map_or(roll.attempts.min(cap), |p| p.bank_on(today, roll.attempts, cap));
        let rep = self.rep.get(hash);
        Some(Summary {
            week,
            track: roll.track,
            car: roll.car,
            weather: roll.weather,
            per_day: roll.attempts,
            available,
            used_today: book.and_then(|b| b.entry(today, hash)).map_or(0, |e| e.used),
            best: mine.map(|i| (rows[i].lap.ms, rows[i].official)),
            rank,
            ranked: rows.len() as u32,
            change,
            leader_gap_ms,
            ends_in_ms: week.ends_at_ms().saturating_sub(unix_ms),
            blind: self.cfg.blind && unix_ms >= standings::blind_from_ms(week),
            on_track: self.room.runs().filter(|(_, r)| r.plan.week == week).count() as u32,
            rep,
            tier: Tier::of(rep.total),
        })
    }

    /// Player `hash` has seen this week's standings at `unix_ms` (phase 3: after the visit's first `Summary`): the next
    /// visit's rank change counts from here. Only for a known player of a rolled week.
    pub fn seen(&mut self, hash: &KeyHash, unix_ms: u64) {
        let week = Week::of_unix_ms(unix_ms);
        if self.reg.players.get(hash).is_none() || !self.weeks.iter().any(|w| w.week == week) {
            return;
        }
        let rank = self.books.get(&week).and_then(|b| standings::week(b).iter().position(|s| s.hash == *hash)).map(|i| i as u32 + 1);
        if self.book_mut(week).set_seen(*hash, rank, unix_ms) {
            self.save_week(week);
        }
    }

    /// Player `hash` comes to the weekly room as `name` at `unix_ms` (`Players::claim`).
    pub fn claim(&mut self, hash: KeyHash, name: &str, unix_ms: u64) -> Result<(), Reason> {
        if self.reg.claim(hash, name, Day::from_unix_ms(unix_ms), self.cfg.attempts)? {
            self.save_players();
        }
        Ok(())
    }

    /// #865: player `hash` connects as `name` at `unix_ms` to a server with `ReserveNames On` (`Register::reserve`).
    pub fn reserve(&mut self, hash: KeyHash, name: &str, unix_ms: u64) -> Result<(), Reason> {
        if self.reg.reserve(hash, name, Day::from_unix_ms(unix_ms), self.cfg.attempts)? {
            self.save_players();
        }
        Ok(())
    }

    /// Free `name` (an admin's `daily release`). Whether somebody held it.
    pub fn release(&mut self, name: &str, unix_ms: u64) -> bool {
        let done = self.reg.players.release(name, Day::from_unix_ms(unix_ms));
        if done {
            self.save_players();
        }
        done
    }

    /// `m` enters the weekly room: there is room, its key is not in it already, and the name is its own (`claim`).
    pub fn join(&mut self, m: Member, unix_ms: u64) -> Result<(), Reason> {
        if let Some(why) = self.room.refuses(&m) {
            return Err(why);
        }
        self.claim(m.hash, &m.name, unix_ms)?;
        self.room.join(m)
    }

    /// The member is gone from the room (or the server): its run ends.
    pub fn leave(&mut self, player: PlayerId, now: u64, unix_ms: u64, out: &mut Out) {
        self.room.leave(player, out);
        self.settle(now, unix_ms, out);
    }

    /// The member wants a run (`StartRun`): it gets a seat now or waits for one. `DailyOff` before the first roll,
    /// `NotNow` for a member that is not idle, `NoAttempts` with none left today.
    pub fn start_run(&mut self, player: PlayerId, now: u64, unix_ms: u64, out: &mut Out) -> Result<(), Reason> {
        let m = self.room.member(player).filter(|m| m.spot == Spot::Idle).ok_or(Reason::NotNow)?;
        let (hash, fp) = (m.hash, m.fp);
        // the attempts are there; the run's own plan is made when its seat comes up
        self.plan(&hash, &fp, unix_ms)?;
        self.room.enqueue(player)?;
        self.settle(now, unix_ms, out);
        Ok(())
    }

    /// The member ends its run or its wait (`EndRun`).
    pub fn end_run(&mut self, player: PlayerId, now: u64, unix_ms: u64, out: &mut Out) {
        self.room.end_run(player, out);
        self.settle(now, unix_ms, out);
    }

    /// A message of member `from` (`Room::on_msg`).
    pub fn on_msg(&mut self, from: PlayerId, msg: ClientMsg, now: u64, unix_ms: u64, out: &mut Out) {
        self.room.on_msg(from, msg, now, out);
        self.settle(now, unix_ms, out);
    }

    /// The runs' states to each other and their ghosts' at server time `now` (`Room::relay`).
    pub fn relay(&mut self, now: u64, out: &mut Out) {
        self.room.relay(now, out);
    }

    /// What changed for the members since the last call.
    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.room.changes)
    }

    /// The runs that ended since the last call, with their players.
    pub fn drain_run_over(&mut self) -> Vec<(PlayerId, RunReport)> {
        std::mem::take(&mut self.run_over)
    }

    /// The bank's cap for a week of `per_day` attempts a day.
    fn cap(&self, per_day: u32) -> u32 {
        self.cfg.bank.max(per_day)
    }

    /// A run for player `hash` now: this week's track, car and weather, today, the attempts the bank has (brought up to today).
    fn plan(&mut self, hash: &KeyHash, fp: &Fingerprint, unix_ms: u64) -> Result<Plan, Reason> {
        let roll = self.weeks.last().cloned().ok_or(Reason::DailyOff)?;
        if roll.week != Week::of_unix_ms(unix_ms) {
            // the new week rolls at the next tick
            return Err(Reason::NotNow);
        }
        let today = Day::from_unix_ms(unix_ms);
        if self.reg.players.refill(hash, today, roll.attempts, self.cap(roll.attempts)) {
            self.save_players();
        }
        let attempts = self.reg.players.get(hash).map_or(0, |p| p.bank);
        if attempts == 0 {
            return Err(Reason::NoAttempts);
        }
        Ok(Plan { week: roll.week, track: roll.track, car: roll.car, weather: roll.weather, day: today, per_day: roll.attempts, attempts: attempts.min(MAX_RUN_ATTEMPTS), official: self.official(fp, roll.track, roll.car) })
    }

    /// After the room moved: its attempts and laps into the bank and the books, then the queue into free seats.
    fn settle(&mut self, now: u64, unix_ms: u64, out: &mut Out) {
        self.apply(unix_ms, out);
        while self.room.free_seat().is_some() {
            let Some(&player) = self.room.queue().front() else { break };
            let Some((hash, fp)) = self.room.member(player).map(|m| (m.hash, m.fp)) else {
                self.room.unqueue(player);
                continue;
            };
            match self.plan(&hash, &fp, unix_ms) {
                Ok(plan) => {
                    self.room.begin(plan, now, out);
                }
                Err(why) => {
                    self.room.unqueue(player);
                    out.push((player, ServerMsg::Refuse(why)));
                }
            }
        }
    }

    fn apply(&mut self, unix_ms: u64, out: &mut Out) {
        for e in self.room.drain_events() {
            match e {
                Event::AttemptStarted { hash, week, day, per_day } => {
                    if self.reg.players.spend(&hash, day, per_day, self.cap(per_day)) {
                        self.save_players();
                    }
                    self.book_mut(week).spend(day, hash);
                    self.save_week(week);
                    // a timed lap starts: its ghosts start at the line with it
                    let seat = self.room.runs().find(|(_, r)| r.hash == hash).map(|(s, _)| s);
                    if let Some(seat) = seat {
                        self.give_ghosts(seat, &GhostKind::ALL, out);
                    }
                }
                Event::LapTaped { player, n, lap } => {
                    let (week, hash) = (lap.week, lap.hash);
                    // #835: the report of an official lap waited for this tape
                    if let Some(i) = self.pending_uploads.iter().position(|(p, k, u)| (*p, *k, u.lap.hash) == (player, n, hash)) {
                        let (_, _, mut u) = self.pending_uploads.remove(i);
                        u.tape = Some(Arc::new(lap.clone()));
                        self.uploads.push(u);
                    }
                    let top: Vec<KeyHash> = self.books.get(&week).map(standings::week).unwrap_or_default().iter().take(3).map(|s| s.hash).collect();
                    // a new lap of the player's still on the track is its MY BEST at once (its lap started a moment ago)
                    let seat = self.room.runs().find(|(_, r)| r.player == player && r.hash == hash && r.plan.week == week).map(|(s, _)| s);
                    if let (true, Some(seat)) = (self.tapes.offer(lap, &top), seat) {
                        self.give_ghosts(seat, &[GhostKind::MyBest], out);
                    }
                }
                Event::LapTimed { player, hash, week, day, attempt, official } => {
                    // #784: the week's standings from before the lap, for the feed
                    let before = (self.feed.on() && attempt.void.is_none()).then(|| self.books.get(&week).map(standings::week).unwrap_or_default());
                    if attempt.void.is_none() && self.book_mut(week).lap(day, hash, attempt.ms, official, unix_ms) {
                        self.save_week(week);
                    }
                    if let Some(before) = before {
                        self.feed_lap(week, hash, &before, unix_ms);
                    }
                    // #816: an official lap is a record, whether or not it is the player's best of the week
                    let roll = self.weeks.iter().find(|w| w.week == week).map(|w| (w.track, w.car, w.weather));
                    if let (None, true, Some((track, car, weather))) = (attempt.void, official, roll) {
                        let lap = WeeklyLap { hash, name: self.name(&hash), track, car, wet: weather != Weather::Dry, ms: attempt.ms, at_ms: unix_ms / 1000 * 1000 };
                        // #835: and a race report, once its tape is final (`LapTaped`, or the run's end)
                        let (colour, profile) = self.room.member(player).map_or(([0; 3], None), |m| (m.colour, m.profile.clone()));
                        self.pending_uploads.push((player, attempt.n, WeeklyUpload { lap: lap.clone(), colour, profile, tape: None }));
                        self.laps.push(lap);
                    }
                    // any lap keeps the name's claim alive
                    if self.reg.players.note_lap(&hash, day) {
                        self.save_players();
                    }
                }
                Event::RunOver { player, hash, report } => {
                    // #835: the run's tapes are all out (`Room::end` flushes the recorder first): a lap still waiting has none
                    let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending_uploads).into_iter().partition(|(p, _, u)| *p == player && u.lap.hash == hash);
                    self.pending_uploads = keep;
                    self.uploads.extend(gone.into_iter().map(|(_, _, u)| u));
                    self.run_over.push((player, report));
                }
            }
        }
    }

    /// The ghost of `kind` for player `viewer`'s run of `week` (see `ghost`): LEADER is the fastest official lap of the
    /// week whose time the viewer may see (blind Sunday), none when that is the viewer's own; MY BEST is the viewer's lap.
    pub fn pick(&self, week: Week, viewer: &KeyHash, kind: GhostKind) -> Option<(Arc<LapTape>, GhostRow)> {
        let rows = self.books.get(&week).map(standings::week).unwrap_or_default();
        let row = |place: usize, lap: &Arc<LapTape>| GhostRow { kind, name: self.name(&lap.hash), colour: lap.colour, ms: lap.ms, official: lap.official, place: place as u32 + 1 };
        match kind {
            GhostKind::Leader => {
                for (i, s) in rows.iter().enumerate() {
                    if !s.official || self.hidden(week, s, i as u32 + 1, See::Player(*viewer)) {
                        continue;
                    }
                    // a lap whose tape is not kept (a write lost in a crash) is passed over
                    let Some(lap) = self.tapes.tape(week, &s.hash).filter(|t| t.official && t.ms == s.lap.ms) else { continue };
                    return (s.hash != *viewer).then(|| (lap.clone(), row(i, lap)));
                }
                None
            }
            GhostKind::MyBest => {
                let lap = self.tapes.tape(week, viewer)?;
                let place = rows.iter().position(|s| s.hash == *viewer).unwrap_or(rows.len());
                Some((lap.clone(), row(place, lap)))
            }
        }
    }

    /// Ghosts `kinds` of the run in `seat` anew from the start of its lap in progress; its player is told when they
    /// changed (`DailyGhosts`).
    fn give_ghosts(&mut self, seat: usize, kinds: &[GhostKind], out: &mut Out) {
        let Some((player, week, hash)) = self.room.seat(seat).map(|r| (r.player, r.plan.week, r.hash)) else { return };
        let mut changed = false;
        for &kind in kinds {
            let pick = self.pick(week, &hash, kind);
            changed |= self.room.set_ghost(seat, kind, pick);
        }
        if changed {
            let rows = self.room.seat(seat).map(room::Run::ghost_rows).unwrap_or_default();
            out.push((player, ServerMsg::DailyGhosts(rows)));
        }
    }

    /// `week` is final: its 3 best official laps stay as a record, the other tapes go.
    fn finalise_tapes(&mut self, week: Week) {
        let keep: Vec<KeyHash> = match self.books.get(&week) {
            Some(b) => standings::week(b).iter().filter(|s| s.official).take(3).map(|s| s.hash).collect(),
            // its results are no longer in memory (the server was off for weeks): the 3 fastest official tapes
            None => {
                let mut laps: Vec<(u32, KeyHash)> = self.tapes.iter().filter(|(w, _, k)| *w == week && k.official).map(|(_, h, k)| (k.ms, *h)).collect();
                laps.sort();
                laps.iter().take(3).map(|(_, h)| *h).collect()
            }
        };
        let gone = self.tapes.finalise(week, &keep);
        if gone > 0 {
            self.log.push(format!("weekly: {week} is final: {} best laps kept as a record, {gone} other tapes removed", keep.len()));
        }
    }

    fn book_mut(&mut self, week: Week) -> &mut Book {
        self.books.entry(week).or_insert_with(|| Book::new(week))
    }

    fn save_week(&mut self, week: Week) {
        if let (Some(roll), Some(book)) = (self.weeks.iter().find(|w| w.week == week), self.books.get(&week)) {
            let w = roll.write_with(book);
            self.queue(w);
        }
    }

    fn save_players(&mut self) {
        let w = self.reg.write();
        self.queue(w);
    }

    fn queue(&mut self, w: Write) {
        self.writes.retain(|q| q.file != w.file);
        self.writes.push(w);
    }

    /// #816: the official laps timed since the last call, for the server's records.
    pub fn drain_laps(&mut self) -> Vec<WeeklyLap> {
        std::mem::take(&mut self.laps)
    }

    /// #835: the official laps whose report can be written since the last call (their tapes final).
    pub fn drain_uploads(&mut self) -> Vec<WeeklyUpload> {
        std::mem::take(&mut self.uploads)
    }

    /// #835: member `player`'s game told its profile (`ClientMsg::Profile`); its next laps' reports carry it.
    pub fn set_profile(&mut self, player: PlayerId, profile: Profile) {
        self.room.set_profile(player, profile);
    }

    /// The files to write since the last call (at most one per file, its newest text).
    pub fn drain_writes(&mut self) -> Vec<Write> {
        std::mem::take(&mut self.writes)
    }

    /// The tapes to write or remove since the last call (at most one per file, the newest).
    pub fn drain_tapes(&mut self) -> Vec<TapeWrite> {
        self.tapes.drain_writes()
    }
}

impl std::fmt::Debug for Daily {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Daily").field("weeks", &self.weeks).field("players", &self.reg.players.len()).field("members", &self.room.members().len()).finish()
    }
}

#[cfg(test)]
mod tests;
