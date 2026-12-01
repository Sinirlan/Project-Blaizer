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
use ghost::{LapTape, Tapes};
use reputation::{Rep, Reputation, Season, Tier, REPUTATION_FILE};
use room::{Changes, Event, Member, Plan, Room, RunEnd, RunPhase, RunReport, Spot, MAX_RUN_ATTEMPTS};
use standings::{Kind, Row, See, Standing, Table};
use store::{KeyHash, KeyHasher, Loaded, Players, Reference, TapeWrite, WeekRoll, Write, PLAYERS_FILE, WEEKS_KEPT};

use crate::proto::{ClientMsg, DailyCard, DailySpot, Fingerprint, GhostKind, GhostRow, Phase, PlayerId, PlayerKey, Reason, RosterRow, SeatRow, ServerMsg, SessionEntry, TablePage, TableRow, DAILY_ID, DAILY_NAME};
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
}

impl Default for DailyCfg {
    fn default() -> DailyCfg {
        DailyCfg { on: false, dir: None, tracks: (1..=8).collect(), cars: (1..=10).collect(), rain: (RAIN_PERMILLE / 10) as u8, attempts: 10, bank: 30, blind: true, tape_bytes: 64 << 20, max: 32, grace_ms: 30 * 60_000 }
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
    hasher: KeyHasher,
    seed: u64,
    players: Players,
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
}

impl Daily {
    /// The weekly challenge as `store::open` read it (a test may start from `Loaded::default()`); `timing` is the
    /// sessions' (`ServerConfig::timing`): load and lap timeouts, the countdown, the lap time checks.
    pub fn new(cfg: DailyCfg, loaded: Loaded, timing: Timing) -> Daily {
        let seed = loaded.seed();
        let books = loaded.books.into_iter().map(|b| (b.week, b)).collect();
        let room = Room::new(timing, cfg.max);
        let tapes = Tapes::new(cfg.tape_bytes, loaded.tapes);
        let log = loaded.skipped.iter().map(|f| format!("weekly: {f} in DailyDir is not a lap tape: left out")).collect();
        Daily { cfg, hasher: KeyHasher::new(loaded.salt), seed, players: loaded.players, weeks: loaded.weeks, books, rep: loaded.reputation, reference: loaded.reference, tapes, room, run_over: Vec::new(), log, writes: Vec::new() }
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
        &self.players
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
        self.hasher.hash(key)
    }

    /// A lap on `track` with `car` is official with the default physics tuning and the pinned files
    /// (`Reference::official`).
    pub fn official(&self, fp: &Fingerprint, track: u8, car: u8) -> bool {
        self.reference.official(fp, track, car)
    }

    /// Pin the track and car files of `fp`, the game of the trusted player `name` (the admin's `daily pin`): from the
    /// next run on, a time needs them to be official. `false` (nothing pinned) for a game that reported no files.
    pub fn pin(&mut self, fp: &Fingerprint, name: &str, unix_ms: u64) -> bool {
        if !fp.reported() {
            return false;
        }
        self.reference = Reference::of(fp, name, unix_ms);
        let w = self.reference.write();
        self.queue(w);
        self.log.push(format!("weekly: the track and car files of {name}'s game are pinned; other files make a time unofficial"));
        true
    }

    /// The admin's `daily strike NAME`: the laps of the player holding `name` no longer count this week (the attempts stay
    /// used; a run still on the track goes on, and its later laps count). A day already final gives its points again
    /// without them: the struck player's go, the players who move up get theirs. The answer is a line for the admin.
    pub fn strike(&mut self, name: &str, unix_ms: u64) -> Result<String, String> {
        let today = Day::from_unix_ms(unix_ms);
        let week = Week::of(today);
        let p = self.players.holder(name, today).ok_or_else(|| format!("nobody holds the name \"{name}\" in the weekly challenge"))?;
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
            self.players.len(),
            self.tapes.len(),
            self.tapes.bytes() as f64 / f64::from(1 << 20),
            self.tapes.cap() >> 20,
        )
    }

    /// The admin's `daily replay NAME`: this week's lap of the player holding `name`, to look at before a strike.
    pub fn replay(&self, name: &str, unix_ms: u64) -> Result<Replay, String> {
        let today = Day::from_unix_ms(unix_ms);
        let week = Week::of(today);
        let p = self.players.holder(name, today).ok_or_else(|| format!("nobody holds the name \"{name}\" in the weekly challenge"))?;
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
            changed |= self.rep.award(next, self.books.get(&week));
            if season.is_some_and(|s| Some(s) != self.rep.season) {
                self.log_season(season.unwrap_or(Season::of(week)));
            }
            self.log_day(next);
            if next.weekday() == 6 {
                self.finalise_tapes(week);
            }
            next = Day(next.0 + 1);
        }
        let season = self.rep.season;
        if self.rep.turn(Season::of_day(next)) {
            changed = true;
            self.log_season(season.unwrap_or(Season::of_day(next)));
        }
        if changed {
            let text = self.rep.render();
            self.queue(Write { file: REPUTATION_FILE.into(), text });
        }
    }

    fn name(&self, hash: &KeyHash) -> String {
        self.players.get(hash).map_or_else(|| "?".into(), |p| p.name.clone())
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
    fn log_season(&mut self, season: Season) {
        if let Some((s, top)) = self.rep.last_season().filter(|(s, _)| *s == season) {
            let line = format!("weekly: season {s} is over: {}", top.iter().enumerate().map(|(i, h)| format!("{}. {}", i + 1, self.name(h))).collect::<Vec<_>>().join(", "));
            self.log.push(line);
        }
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
        let available = self.players.get(hash).map_or(roll.attempts.min(cap), |p| p.bank_on(today, roll.attempts, cap));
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
        if self.players.get(hash).is_none() || !self.weeks.iter().any(|w| w.week == week) {
            return;
        }
        let rank = self.books.get(&week).and_then(|b| standings::week(b).iter().position(|s| s.hash == *hash)).map(|i| i as u32 + 1);
        if self.book_mut(week).set_seen(*hash, rank, unix_ms) {
            self.save_week(week);
        }
    }

    /// Player `hash` comes to the weekly room as `name` at `unix_ms` (`Players::claim`).
    pub fn claim(&mut self, hash: KeyHash, name: &str, unix_ms: u64) -> Result<(), Reason> {
        if self.players.claim(hash, name, Day::from_unix_ms(unix_ms), self.cfg.attempts)? {
            self.save_players();
        }
        Ok(())
    }

    /// Free `name` (an admin's `daily release`). Whether somebody held it.
    pub fn release(&mut self, name: &str, unix_ms: u64) -> bool {
        let done = self.players.release(name, Day::from_unix_ms(unix_ms));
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
        if self.players.refill(hash, today, roll.attempts, self.cap(roll.attempts)) {
            self.save_players();
        }
        let attempts = self.players.get(hash).map_or(0, |p| p.bank);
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
                    if self.players.spend(&hash, day, per_day, self.cap(per_day)) {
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
                Event::LapTaped { player, lap } => {
                    let (week, hash) = (lap.week, lap.hash);
                    let top: Vec<KeyHash> = self.books.get(&week).map(standings::week).unwrap_or_default().iter().take(3).map(|s| s.hash).collect();
                    // a new lap of the player's still on the track is its MY BEST at once (its lap started a moment ago)
                    let seat = self.room.runs().find(|(_, r)| r.player == player && r.hash == hash && r.plan.week == week).map(|(s, _)| s);
                    if let (true, Some(seat)) = (self.tapes.offer(lap, &top), seat) {
                        self.give_ghosts(seat, &[GhostKind::MyBest], out);
                    }
                }
                Event::LapTimed { hash, week, day, attempt, official } => {
                    if attempt.void.is_none() && self.book_mut(week).lap(day, hash, attempt.ms, official, unix_ms) {
                        self.save_week(week);
                    }
                    // any lap keeps the name's claim alive
                    if self.players.note_lap(&hash, day) {
                        self.save_players();
                    }
                }
                Event::RunOver { player, report, .. } => self.run_over.push((player, report)),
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
        let text = self.players.render();
        self.queue(Write { file: PLAYERS_FILE.into(), text });
    }

    fn queue(&mut self, w: Write) {
        self.writes.retain(|q| q.file != w.file);
        self.writes.push(w);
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
        f.debug_struct("Daily").field("weeks", &self.weeks).field("players", &self.players.len()).field("members", &self.room.members().len()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::DEFAULT_TUNE;
    use calendar::DAY_MS;

    const T: Timing = Timing { ready_delay_ms: 5000, load_timeout_ms: 60_000, start_lead_ms: 13_000, finish_timeout_ms: 60_000, race_timeout_ms: 1_800_000, min_lap_ms: 5000, late_ms: 35_000 };

    fn at(day: &str) -> u64 {
        Day::parse(day).unwrap().start_ms()
    }

    fn daily(weeks: Vec<WeekRoll>) -> Daily {
        Daily::new(DailyCfg { on: true, ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks, ..Loaded::default() }, T)
    }

    /// The log lines of a tick at `unix_ms` (the server's clock does not matter here).
    fn tick(d: &mut Daily, unix_ms: u64) -> Vec<String> {
        d.tick(0, unix_ms, &mut Out::new())
    }

    #[test]
    fn a_week_is_rolled_once_and_kept() {
        let mut d = daily(Vec::new());
        let lines = tick(&mut d, at("2026-11-18") + 3_723_456);
        let w = d.week().unwrap().clone();
        assert_eq!((w.week.to_string(), w.attempts, w.rolled_ms), ("2026-W47".into(), 10, at("2026-11-18") + 3_723_000));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("weekly challenge 2026-W47: track ") && lines[0].ends_with("until Monday 2026-11-23 00:00 UTC"), "{lines:?}");
        let writes = d.drain_writes();
        assert_eq!(writes, vec![w.write()]);
        // the rest of the week: nothing new, also on Sunday night
        assert!(tick(&mut d, at("2026-11-22") + DAY_MS - 1).is_empty());
        assert!(d.drain_writes().is_empty());
        // a restart from the files and a changed pool keep the week
        let mut again = Daily::new(DailyCfg { on: true, tracks: vec![w.track % 8 + 1], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![w.clone()], ..Loaded::default() }, T);
        assert!(tick(&mut again, at("2026-11-20")).is_empty());
        assert_eq!(again.week(), Some(&w));
        // Monday rolls the next week, on another track
        assert_eq!(tick(&mut again, at("2026-11-23")).len(), 1);
        let next = again.week().unwrap();
        assert_eq!(next.week.to_string(), "2026-W48");
        assert_ne!(next.track, w.track);
    }

    #[test]
    fn the_roll_avoids_the_last_three_weeks_only() {
        let roll = |week: &str, track: u8, car: u8| WeekRoll { week: Week::parse(week).unwrap(), track, car, weather: Weather::Dry, attempts: 10, rolled_ms: 0 };
        // 3 weeks before W47 had 1, 2, 3; a pool of 1-4 leaves 4, and the car is not last week's
        let mut d = Daily::new(DailyCfg { on: true, tracks: vec![1, 2, 3, 4], cars: vec![5, 6], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![roll("2026-W44", 1, 5), roll("2026-W45", 2, 5), roll("2026-W46", 3, 5)], ..Loaded::default() }, T);
        tick(&mut d, at("2026-11-16"));
        assert_eq!((d.week().unwrap().track, d.week().unwrap().car), (4, 6));
        assert_eq!(d.weeks().len(), 4);
        // the server was off for weeks: what is older than 3 weeks no longer counts
        let mut d = Daily::new(DailyCfg { on: true, tracks: vec![1, 2], ..DailyCfg::default() }, Loaded { salt: [7; 16], weeks: vec![roll("2026-W41", 1, 5), roll("2026-W44", 2, 5)], ..Loaded::default() }, T);
        tick(&mut d, at("2026-11-16"));
        assert_eq!(d.week().unwrap().track, 1, "W44's track is avoided, W41's is not");
        // five weeks in a row keep the four newest, and their books
        for i in 1..=5 {
            tick(&mut d, at("2026-11-16") + i * 7 * DAY_MS);
        }
        assert_eq!(d.weeks().len(), WEEKS_KEPT);
        assert_eq!(d.week().unwrap().week.to_string(), "2026-W52");
        assert_eq!(d.books.keys().copied().collect::<Vec<_>>(), d.weeks().iter().map(|w| w.week).collect::<Vec<_>>());
    }

    #[test]
    fn claims_queue_the_players_file() {
        let mut d = daily(Vec::new());
        let key: PlayerKey = [9; 16];
        let hash = d.hash_key(&key).unwrap();
        assert_eq!(d.hash_key(&crate::proto::NO_KEY), None);
        let now = at("2026-11-18");
        assert_eq!(d.claim(hash, "Ann", now), Ok(()));
        assert_eq!(d.claim(hash, "Ann", now), Ok(()));
        let other = d.hash_key(&[8; 16]).unwrap();
        assert_eq!(d.claim(other, "ann", now), Err(Reason::NameTaken));
        let writes = d.drain_writes();
        assert_eq!(writes.len(), 1, "one file, the newest text");
        assert_eq!(Players::parse(&writes[0].text).unwrap(), *d.players());
        assert!(d.release("Ann", now));
        assert_eq!(d.claim(other, "ann", now), Ok(()));
        assert_eq!(d.drain_writes().len(), 1);
    }

    // ---- the room (phase 2a), in virtual time: `unix` is the UTC time, the server's clock is `unix - BASE` ----

    /// The server started at 2026-11-16 00:00 UTC (a Monday): its clock is ms since then.
    const BASE: &str = "2026-11-16";

    struct World {
        d: Daily,
        out: Out,
    }

    fn h(n: u16) -> KeyHash {
        KeyHash([n as u8; 16])
    }

    fn tuned(tune: u32) -> Fingerprint {
        Fingerprint { tune, ..Fingerprint::default() }
    }

    impl World {
        /// A server with the weekly challenge, rolled at `day` 00:00, players 1..=n in its room.
        fn new(day: &str, n: u16) -> World {
            let mut w = World { d: Daily::new(DailyCfg { on: true, ..DailyCfg::default() }, Loaded { salt: [7; 16], ..Loaded::default() }, T), out: Out::new() };
            w.tick(at(day));
            for id in 1..=n {
                w.d.join(Member::new(id, h(id), &format!("P{id}"), [1, 2, 3], tuned(DEFAULT_TUNE)), at(day)).unwrap();
            }
            w
        }

        fn now(unix: u64) -> u64 {
            unix - at(BASE)
        }

        fn tick(&mut self, unix: u64) -> Vec<String> {
            self.d.tick(World::now(unix), unix, &mut self.out)
        }

        fn msg(&mut self, from: PlayerId, m: ClientMsg, unix: u64) {
            self.d.on_msg(from, m, World::now(unix), unix, &mut self.out);
        }

        fn start(&mut self, player: PlayerId, unix: u64) -> Result<(), Reason> {
            self.d.start_run(player, World::now(unix), unix, &mut self.out)
        }

        /// The laps of the newest `StartLoading` to `player` (since the last `take`).
        fn loading(&self, player: PlayerId) -> Option<u8> {
            self.out.iter().rev().find_map(|(p, m)| match m {
                ServerMsg::StartLoading { laps, .. } if *p == player => Some(*laps),
                _ => None,
            })
        }

        /// `player`'s run, loaded at `unix`: GO 13 s later. The answer is GO as UTC time.
        fn load(&mut self, player: PlayerId, unix: u64) -> u64 {
            self.msg(player, ClientMsg::Loaded, unix);
            let go = unix + T.start_lead_ms;
            self.tick(go);
            go
        }

        /// Lap `k` of the run that went at `go` ends `ms` into it (reported at once; a tick there too).
        fn lap(&mut self, player: PlayerId, go: u64, k: u8, ms: u32) {
            self.tick(go + u64::from(ms));
            self.msg(player, ClientMsg::Lap { lap: k, ms }, go + u64::from(ms));
        }

        fn bank(&self, n: u16) -> u32 {
            self.d.players().get(&h(n)).unwrap().bank
        }

        fn entry(&self, day: &str, n: u16) -> book::Entry {
            let day = Day::parse(day).unwrap();
            self.d.book(Week::of(day)).and_then(|b| b.entry(day, &h(n)).copied()).unwrap_or_default()
        }
    }

    #[test]
    fn ten_attempts_a_day_over_two_visits() {
        let wed = at("2026-11-18") + 10 * 3_600_000;
        let mut w = World::new("2026-11-18", 1);
        // visit 1: the out lap, 3 attempts, and out halfway through the 4th: 4 used
        w.start(1, wed).unwrap();
        assert_eq!(w.loading(1), Some(11), "the out lap and 10 attempts");
        let go = w.load(1, wed + 5000);
        w.lap(1, go, 1, 60_000);
        for (k, ms) in [(2, 140_000), (3, 219_000), (4, 300_000)] {
            w.lap(1, go, k, ms);
        }
        assert_eq!(w.bank(1), 6);
        w.d.end_run(1, World::now(go + 340_000), go + 340_000, &mut w.out);
        let over = w.d.drain_run_over();
        assert_eq!((over.len(), over[0].1.why, over[0].1.attempts.len()), (1, RunEnd::Quit, 3));
        assert_eq!(w.bank(1), 6, "the 4th attempt was used when it started");
        let e = w.entry("2026-11-18", 1);
        assert_eq!((e.used, e.official.map(|r| r.ms), e.unofficial), (4, Some(79_000), None));
        // the files: players.txt and the week's, with its Lap line
        let writes = w.d.drain_writes();
        let week_file = writes.iter().find(|x| x.file == "weeks/2026-W47.txt").unwrap();
        assert!(week_file.text.contains(&format!("Lap 2026-11-18 {} used=4 official=79000@", h(1))), "{}", week_file.text);
        assert!(writes.iter().any(|x| x.file == PLAYERS_FILE && x.text.contains("bank=6 ")));
        // visit 2, later that day: 6 attempts, all driven
        let later = wed + 4 * 3_600_000;
        w.start(1, later).unwrap();
        assert_eq!(w.loading(1), Some(7));
        let go = w.load(1, later);
        w.lap(1, go, 1, 50_000);
        for k in 2..=7u8 {
            w.lap(1, go, k, 50_000 + 78_000 * u32::from(k - 1));
        }
        assert_eq!(w.d.drain_run_over()[0].1.why, RunEnd::Done);
        let e = w.entry("2026-11-18", 1);
        assert_eq!((w.bank(1), e.used, e.official.map(|r| r.ms)), (0, 10, Some(78_000)));
        // the 11th is refused that day
        assert_eq!(w.start(1, later + 3_600_000), Err(Reason::NoAttempts));
        assert_eq!(w.d.room().member(1).unwrap().spot, Spot::Idle);
        // the next day 10 more
        let thu = at("2026-11-19") + 60_000;
        w.tick(thu);
        w.start(1, thu).unwrap();
        assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
    }

    #[test]
    fn the_bank_holds_three_days_and_starts_again_on_monday() {
        let mut w = World::new("2026-11-16", 1);
        let thu = at("2026-11-19") + 3_600_000;
        w.tick(thu);
        // joined Monday, nothing driven: Monday 10, Tuesday 20, Wednesday 30, Thursday still 30
        w.start(1, thu).unwrap();
        assert_eq!(w.loading(1), Some(31));
        let go = w.load(1, thu);
        w.lap(1, go, 1, 60_000);
        w.lap(1, go, 2, 140_000);
        w.d.end_run(1, World::now(go + 150_000), go + 150_000, &mut w.out);
        assert_eq!(w.bank(1), 28);
        // the next Monday starts again at 10, whatever was left
        let mon = at("2026-11-23") + 3_600_000;
        w.tick(mon);
        w.start(1, mon).unwrap();
        assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
    }

    #[test]
    fn an_unofficial_time_is_booked_apart() {
        let mut w = World::new("2026-11-18", 0);
        let wed = at("2026-11-18") + 3_600_000;
        w.d.join(Member::new(5, h(5), "Mod", [0; 3], tuned(0x1234)), wed).unwrap();
        w.start(5, wed).unwrap();
        let go = w.load(5, wed);
        w.lap(5, go, 1, 60_000);
        w.lap(5, go, 2, 130_000);
        let e = w.entry("2026-11-18", 5);
        assert_eq!((e.used, e.official, e.unofficial.map(|r| r.ms)), (2, None, Some(70_000)));
    }

    #[test]
    fn the_door_start_and_end() {
        let wed = at("2026-11-18");
        let mut w = World::new("2026-11-18", 1);
        // the same key again, another key with a taken name
        assert_eq!(w.d.join(Member::new(2, h(1), "P1", [0; 3], tuned(DEFAULT_TUNE)), wed), Err(Reason::NotNow));
        assert_eq!(w.d.join(Member::new(2, h(2), "p1", [0; 3], tuned(DEFAULT_TUNE)), wed), Err(Reason::NameTaken));
        assert!(w.d.room().member(2).is_none());
        // a run while one runs; no roll yet
        w.start(1, wed).unwrap();
        assert_eq!(w.start(1, wed), Err(Reason::NotNow));
        let mut fresh = World { d: daily(Vec::new()), out: Out::new() };
        fresh.d.join(Member::new(1, h(1), "A", [0; 3], tuned(DEFAULT_TUNE)), wed).unwrap();
        assert_eq!(fresh.start(1, wed), Err(Reason::DailyOff));
    }

    #[test]
    fn a_queued_player_gets_a_run_planned_when_its_seat_comes() {
        let mut w = World::new("2026-11-18", 9);
        let late = at("2026-11-19") - 120_000;
        for id in 1..=9 {
            w.start(id, late).unwrap();
        }
        assert_eq!((w.d.room().runs().count(), w.d.room().queue().len(), w.loading(9)), (8, 1, None));
        // a seat frees after midnight: 9 has Wednesday's 10 and Thursday's 10
        let thu = at("2026-11-19") + 30_000;
        w.d.end_run(3, World::now(thu), thu, &mut w.out);
        assert_eq!(w.loading(9), Some(21));
        assert_eq!(w.d.room().member(9).unwrap().spot, Spot::Seat(2));
    }

    #[test]
    fn a_run_over_midnight_keeps_its_day_until_the_grace_is_over() {
        let mut w = World::new("2026-11-18", 1);
        let start = at("2026-11-19") - 10 * 60_000;
        w.start(1, start).unwrap();
        let go = w.load(1, start);
        // 5-minute laps: the out lap ends 23:50:13 + 1 min, then attempt k ends 5 k min later
        let lap_end = |k: u32| 60_000 + 300_000 * k;
        w.lap(1, go, 1, lap_end(0));
        for k in 1..=10u32 {
            // attempt 3 (Wednesday's) and attempt 9 (Thursday's) are the days' best
            let ms = lap_end(k) - [0, 0, 1000, 0, 0, 0, 0, 0, 2000, 0][k as usize - 1];
            w.lap(1, go, k as u8 + 1, ms);
            if k == 2 {
                assert!(go + u64::from(ms) > at("2026-11-19"), "attempt 2 ends after midnight, still Wednesday's");
            }
        }
        // Wednesday: attempts 1-8 started before the grace ended (00:30), 1-7 ended before it; Thursday the rest
        let (wed, thu) = (w.entry("2026-11-18", 1), w.entry("2026-11-19", 1));
        assert_eq!((wed.used, thu.used), (8, 2));
        assert_eq!((wed.official.map(|r| r.ms), thu.official.map(|r| r.ms)), (Some(299_000), Some(298_000)));
        assert_eq!(w.d.drain_run_over()[0].1.why, RunEnd::Done);
        // the bank: 8 of Wednesday's 10, then Thursday's 10 came, 2 of them used
        assert_eq!(w.bank(1), 10);
    }

    // ---- standings, reputation, seasons, blind Sunday (phase 2b) ----

    /// Players 1..=n hold the names P1..Pn from `day`.
    fn players(d: &mut Daily, n: u16, day: &str) {
        for id in 1..=n {
            d.claim(h(id), &format!("P{id}"), at(day)).unwrap();
        }
    }

    /// Player `n` drove a lap of `ms` on `day`, `s` seconds into it (booked as a run would, the week file queued).
    fn book_lap(d: &mut Daily, day: &str, n: u16, ms: u32, official: bool, s: u64) {
        let day = Day::parse(day).unwrap();
        let b = d.book_mut(Week::of(day));
        b.spend(day, h(n));
        b.lap(day, h(n), ms, official, day.start_ms() + s * 1000);
        d.save_week(Week::of(day));
    }

    fn total(d: &Daily, n: u16) -> u32 {
        d.reputation().get(&h(n)).total
    }

    fn rep_writes(d: &mut Daily) -> usize {
        d.drain_writes().iter().filter(|w| w.file == REPUTATION_FILE).count()
    }

    #[test]
    fn days_and_the_week_are_awarded_once_when_final() {
        let mut d = daily(Vec::new());
        tick(&mut d, at("2026-11-16"));
        players(&mut d, 4, "2026-11-16");
        // Monday: 3 tuned is fastest, so the podium is 2, 1, 4; Tuesday 1 alone; Sunday 2 improves
        book_lap(&mut d, "2026-11-16", 1, 80_000, true, 10);
        book_lap(&mut d, "2026-11-16", 2, 79_000, true, 10);
        book_lap(&mut d, "2026-11-16", 3, 78_000, false, 10);
        book_lap(&mut d, "2026-11-16", 4, 81_000, true, 10);
        book_lap(&mut d, "2026-11-17", 1, 77_000, true, 10);
        d.drain_writes();
        // Monday is final at Tuesday's first tick: 3+1, 2+1, 1+1 and nothing for the unofficial lap
        let lines = tick(&mut d, at("2026-11-17") + 1000);
        assert_eq!(lines, ["weekly: 2026-11-16 is final: 1. P3 1:18.000 (unofficial), 2. P2 1:19.000, 3. P1 1:20.000 (4 drivers)"]);
        assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3), total(&d, 4)], [3, 4, 0, 2]);
        assert_eq!((d.reputation().done, rep_writes(&mut d)), (Day::parse("2026-11-16"), 1));
        assert!(d.day_final(Day::parse("2026-11-16").unwrap()) && !d.day_final(Day::parse("2026-11-17").unwrap()));
        // again: nothing twice
        assert!(tick(&mut d, at("2026-11-17") + 2000).is_empty());
        assert_eq!((total(&d, 2), rep_writes(&mut d)), (4, 0));
        book_lap(&mut d, "2026-11-22", 2, 76_000, true, 10);
        // THIS WEEK before the end: places 50, 36, (unofficial), 30
        let t = d.table(Kind::Week, 0, See::Public, at("2026-11-22") + 3_600_000);
        let rows: Vec<(u32, &str, Option<u32>, bool, u32)> = t.rows.iter().map(|r| (r.place, r.name.as_str(), r.ms, r.official, r.points)).collect();
        assert_eq!(rows[2], (3, "P3", Some(78_000), false, 0));
        assert_eq!((rows[0].1, rows[0].2, rows[0].4, rows[1].4, rows[3].4), ("P2", None, 50, 36, 30), "blind Sunday hides the new leader's time");
        assert!(!t.closed && !d.week_final(t.week.unwrap()));
        // Monday: Tuesday to Sunday and the week's places
        let lines = tick(&mut d, at("2026-11-23") + 1000);
        assert!(lines.iter().any(|l| l == "weekly: 2026-W47 is final: 1. P2 1:16.000, 2. P1 1:17.000, 3. P3 1:18.000 (unofficial) (4 drivers)"), "{lines:?}");
        assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3), total(&d, 4)], [3 + 4 + 36, 4 + 4 + 50, 0, 2 + 30]);
        // LAST WEEK: final, every time shown, each driver's reputation of the week
        let t = d.table(Kind::LastWeek, 0, See::Public, at("2026-11-23") + 2000);
        assert!(t.closed);
        let rows: Vec<(&str, Option<u32>, u32)> = t.rows.iter().map(|r| (r.name.as_str(), r.ms, r.points)).collect();
        assert_eq!(rows, [("P2", Some(76_000), 58), ("P1", Some(77_000), 43), ("P3", Some(78_000), 0), ("P4", Some(81_000), 32)]);
        // reputation tables and tiers
        let t = d.table(Kind::AllTime, 0, See::Public, at("2026-11-23"));
        let rows: Vec<(&str, u32, Tier)> = t.rows.iter().map(|r| (r.name.as_str(), r.points, r.tier)).collect();
        assert_eq!(rows, [("P2", 58, Tier::Pro), ("P1", 43, Tier::Club), ("P4", 32, Tier::Club)]);
        assert_eq!(d.table(Kind::Season, 0, See::Public, at("2026-11-23")).season.map(|s| s.to_string()), Some("2026-Q4".into()));
    }

    /// #578 phase 3: `daily strike` removes a player's laps of the week; a day already final gives its points again
    /// without them (the struck player's go, the players who move up get theirs), in the season and all time.
    #[test]
    fn a_strike_takes_a_final_days_points_back() {
        let mut d = daily(Vec::new());
        tick(&mut d, at("2026-11-16"));
        players(&mut d, 3, "2026-11-16");
        book_lap(&mut d, "2026-11-16", 1, 78_000, true, 10);
        book_lap(&mut d, "2026-11-16", 2, 79_000, true, 10);
        book_lap(&mut d, "2026-11-16", 3, 80_000, true, 10);
        book_lap(&mut d, "2026-11-17", 1, 77_000, true, 10);
        // Monday is final: 3+1, 2+1, 1+1
        tick(&mut d, at("2026-11-17") + 3_600_000);
        assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [4, 3, 2]);
        d.drain_writes();
        let done = d.strike("p1", at("2026-11-17") + 7_200_000).unwrap();
        assert_eq!(done, "P1's times of 2026-W47 are struck (2026-11-16, 2026-11-17); the days already final gave their points again");
        assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [0, 4, 3]);
        assert_eq!([d.reputation().get(&h(1)).season, d.reputation().get(&h(2)).season], [0, 4]);
        // her attempts stay used, her laps are gone from both tables; both files are written
        let now = at("2026-11-17") + 7_200_000;
        assert_eq!(d.table(Kind::Today, 0, See::Admin, now).total, 0);
        assert_eq!(d.table(Kind::Week, 0, See::Admin, now).rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["P2", "P3"]);
        assert_eq!(d.book(Week::parse("2026-W47").unwrap()).unwrap().used(&h(1)), 2);
        let files: Vec<String> = d.drain_writes().into_iter().map(|w| w.file).collect();
        assert_eq!(files, ["weeks/2026-W47.txt", REPUTATION_FILE]);
        // nothing left to strike, nobody of that name
        assert!(d.strike("P1", now).unwrap_err().contains("has no time this week"));
        assert!(d.strike("P9", now).unwrap_err().contains("nobody holds"));
        // a restart awards nothing again: Monday stays as corrected
        tick(&mut d, at("2026-11-18") + 1000);
        assert_eq!([total(&d, 1), total(&d, 2), total(&d, 3)], [0, 4, 3]);
    }

    #[test]
    fn a_day_waits_for_its_runs_or_their_grace() {
        let mut w = World::new("2026-11-18", 1);
        let start = at("2026-11-19") - 10 * 60_000;
        w.start(1, start).unwrap();
        let go = w.load(1, start);
        w.lap(1, go, 1, 60_000);
        w.lap(1, go, 2, 140_000);
        // after midnight the run still counts for Wednesday: Wednesday is not final
        w.tick(at("2026-11-19") + 10 * 60_000);
        assert_eq!(w.d.reputation().done, Day::parse("2026-11-17"));
        // its grace is over: the run counts for Thursday on, Wednesday is final
        w.tick(at("2026-11-19") + 30 * 60_000);
        assert_eq!((w.d.reputation().done, total(&w.d, 1)), (Day::parse("2026-11-18"), 4));
        // a run that ends after midnight, before its grace, frees the day at once
        let mut w = World::new("2026-11-18", 1);
        w.start(1, start).unwrap();
        let go = w.load(1, start);
        w.lap(1, go, 1, 60_000);
        w.lap(1, go, 2, 140_000);
        w.lap(1, go, 3, 720_000);
        assert!(go + 720_000 > at("2026-11-19"));
        w.d.end_run(1, World::now(go + 800_000), go + 800_000, &mut w.out);
        w.tick(go + 800_000);
        assert_eq!((w.d.reputation().done, total(&w.d, 1)), (Day::parse("2026-11-18"), 4));
    }

    /// A folder of the test's own, gone with it.
    struct TmpDir(std::path::PathBuf);

    impl TmpDir {
        fn new(name: &str) -> TmpDir {
            let d = std::env::temp_dir().join(format!("motor-net-daily-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            TmpDir(d)
        }

        /// What `d` wants written, written.
        fn save(&self, d: &mut Daily) {
            for w in d.drain_writes() {
                store::write(&self.0, &w).unwrap();
            }
        }

        /// The server started again from the folder.
        fn reopen(&self) -> Daily {
            Daily::new(DailyCfg { on: true, ..DailyCfg::default() }, store::open(&self.0).unwrap(), T)
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_restart_awards_nothing_twice_and_catches_up_after_downtime() {
        let dir = TmpDir::new("restart");
        let mut d = dir.reopen();
        tick(&mut d, at("2026-11-16"));
        players(&mut d, 2, "2026-11-16");
        book_lap(&mut d, "2026-11-16", 1, 80_000, true, 10);
        book_lap(&mut d, "2026-11-18", 2, 79_000, true, 10);
        tick(&mut d, at("2026-11-19") + 3_600_000);
        assert_eq!((total(&d, 1), total(&d, 2), d.reputation().done), (4, 4, Day::parse("2026-11-18")));
        dir.save(&mut d);
        let rep = d.reputation().clone();
        // a restart on Thursday: nothing to award again
        let mut d = dir.reopen();
        assert_eq!(d.reputation(), &rep);
        tick(&mut d, at("2026-11-19") + 7_200_000);
        let writes = rep_writes(&mut d);
        assert_eq!((d.reputation(), writes), (&rep, 0));
        // the server was off from Thursday to the next Wednesday: the rest of W47 and its places on the first tick
        let mut d = dir.reopen();
        tick(&mut d, at("2026-11-25") + 3_600_000);
        assert_eq!((total(&d, 1), total(&d, 2), d.reputation().done), (4 + 36, 4 + 50, Day::parse("2026-11-24")));
        assert_eq!(d.week().unwrap().week.to_string(), "2026-W48");
        dir.save(&mut d);
        let rep = d.reputation().clone();
        let mut d = dir.reopen();
        tick(&mut d, at("2026-11-25") + 7_200_000);
        let writes = rep_writes(&mut d);
        assert_eq!((d.reputation(), writes), (&rep, 0));
    }

    #[test]
    fn seasons_turn_after_week_13_and_after_week_53() {
        let mut d = daily(Vec::new());
        tick(&mut d, at("2026-03-23"));
        assert_eq!(d.week().unwrap().week.to_string(), "2026-W13");
        players(&mut d, 2, "2026-03-23");
        book_lap(&mut d, "2026-03-29", 1, 80_000, true, 10);
        // Monday of W14: Sunday and the week count for Q1, then Q2 starts
        let lines = tick(&mut d, at("2026-03-30") + 1000);
        assert!(lines.contains(&"weekly: season 2026-Q1 is over: 1. P1".to_string()), "{lines:?}");
        let r = d.reputation();
        assert_eq!((r.get(&h(1)), r.season.map(|s| s.to_string())), (Rep { season: 0, total: 54 }, Some("2026-Q2".into())));
        assert_eq!(r.last_season().map(|(s, top)| (s.to_string(), top.clone())), Some(("2026-Q1".into(), vec![h(1)])));
        assert_eq!((d.table(Kind::Season, 0, See::Public, at("2026-03-30")).total, d.table(Kind::AllTime, 0, See::Public, at("2026-03-30")).total), (0, 1));
        // W53: its days in 2027 still count for 2026-Q4; 2027-W01 is Q1
        let mut d = daily(Vec::new());
        tick(&mut d, at("2026-12-28"));
        players(&mut d, 2, "2026-12-28");
        book_lap(&mut d, "2027-01-01", 2, 80_000, true, 10);
        book_lap(&mut d, "2027-01-03", 1, 79_000, true, 10);
        tick(&mut d, at("2027-01-03"));
        assert_eq!((d.reputation().season.map(|s| s.to_string()), d.reputation().get(&h(2)).season), (Some("2026-Q4".into()), 4));
        tick(&mut d, at("2027-01-04") + 1000);
        let r = d.reputation();
        assert_eq!((r.season.map(|s| s.to_string()), r.last_season().map(|(s, t)| (s.to_string(), t.clone()))), (Some("2027-Q1".into()), Some(("2026-Q4".into(), vec![h(1), h(2)]))));
        assert_eq!((r.get(&h(1)).total, r.get(&h(2)).total), (4 + 50, 4 + 36));
    }

    #[test]
    fn blind_sunday_shows_places_and_hides_new_top_ten_times() {
        let mut d = daily(Vec::new());
        tick(&mut d, at("2026-11-16"));
        players(&mut d, 12, "2026-11-16");
        for n in 1..=12 {
            book_lap(&mut d, "2026-11-21", n, 70_000 + u32::from(n) * 1000, true, 10);
        }
        // Sunday: 3 takes the lead, 12 improves to 11th (outside the top 10)
        book_lap(&mut d, "2026-11-22", 3, 70_500, true, 3600);
        book_lap(&mut d, "2026-11-22", 12, 80_500, true, 7200);
        let sun = at("2026-11-22") + 10 * 3_600_000;
        let ms = |t: &Table| t.rows.iter().map(|r| (r.name.clone(), r.ms)).collect::<Vec<_>>();
        let t = d.table(Kind::Week, 0, See::Player(h(5)), sun);
        assert_eq!(ms(&t)[0], ("P3".into(), None), "a new top-10 time: the place only");
        assert_eq!(ms(&t)[1], ("P1".into(), Some(71_000)), "set before Sunday: shown");
        assert_eq!(ms(&t)[4], ("P5".into(), Some(75_000)), "the viewer's own row");
        let page2 = d.table(Kind::Week, 1, See::Player(h(5)), sun);
        assert_eq!(ms(&page2), [("P12".into(), Some(80_500)), ("P11".into(), Some(81_000))], "outside the top 10: shown");
        assert_eq!(ms(&d.table(Kind::Week, 0, See::Player(h(3)), sun))[0].1, Some(70_500), "its own player sees it");
        assert_eq!(ms(&d.table(Kind::Week, 0, See::Admin, sun))[0].1, Some(70_500));
        // TODAY on Sunday: its two laps, both in its top 10
        assert_eq!(ms(&d.table(Kind::Today, 0, See::Public, sun)), [("P3".into(), None), ("P12".into(), None)]);
        // the summary: the leader gap is hidden from the others, not from the leader
        let s5 = d.summary(&h(5), sun).unwrap();
        assert_eq!((s5.blind, s5.leader_gap_ms, s5.rank, s5.best), (true, None, Some(5), Some((75_000, true))));
        assert_eq!(d.summary(&h(3), sun).unwrap().leader_gap_ms, Some(500));
        // Saturday is not blind
        assert!(!d.summary(&h(5), at("2026-11-21") + 3_600_000).unwrap().blind);
        // once the week is final everything shows
        tick(&mut d, at("2026-11-23") + 1000);
        let t = d.table(Kind::LastWeek, 0, See::Public, at("2026-11-23") + 2000);
        assert!(t.closed && t.rows.iter().all(|r| r.ms.is_some()));
        // DailyBlind off
        d.cfg.blind = false;
        d.rep.done = None;
        assert_eq!(ms(&d.table(Kind::Week, 0, See::Public, sun))[0].1, Some(70_500));
    }

    #[test]
    fn the_rank_change_since_the_last_visit() {
        let mut d = daily(Vec::new());
        let wed = at("2026-11-18");
        tick(&mut d, wed);
        players(&mut d, 3, "2026-11-18");
        assert_eq!(d.summary(&h(1), wed).unwrap().change, None, "no time, no visit");
        book_lap(&mut d, "2026-11-18", 1, 80_000, true, 3600);
        d.seen(&h(1), wed + 2 * 3_600_000);
        assert_eq!(d.summary(&h(1), wed + 3 * 3_600_000).unwrap().change, Some(Change { places: 0, beaten_by: None }));
        // 2 then 3 pass; 3 is the last to have done it
        book_lap(&mut d, "2026-11-18", 2, 79_000, true, 4 * 3600);
        book_lap(&mut d, "2026-11-18", 3, 78_000, true, 5 * 3600);
        let s = d.summary(&h(1), wed + 6 * 3_600_000).unwrap();
        assert_eq!((s.rank, s.ranked, s.change.clone()), (Some(3), 3, Some(Change { places: -2, beaten_by: Some("P3".into()) })));
        assert_eq!((s.leader_gap_ms, s.available, s.used_today, s.ends_in_ms, s.on_track), (Some(1000), 10, 1, 5 * DAY_MS - 6 * 3_600_000, 0));
        // the visit is stored in the week's file and read back
        d.seen(&h(1), wed + 6 * 3_600_000);
        let file = d.drain_writes().into_iter().find(|w| w.file == "weeks/2026-W47.txt").unwrap();
        assert!(file.text.contains(&format!("Seen {} rank=3 at=2026-11-18T06:00:00Z", h(1))), "{}", file.text);
        let book = Book::parse(Week::of_unix_ms(wed), &file.text).unwrap();
        assert_eq!(book.seen(&h(1)).map(|s| s.rank), Some(Some(3)));
        // 1 improves to first: up 2
        book_lap(&mut d, "2026-11-18", 1, 77_000, true, 7 * 3600);
        assert_eq!(d.summary(&h(1), wed + 8 * 3_600_000).unwrap().change, Some(Change { places: 2, beaten_by: None }));
        // an unknown key leaves no Seen line; the next week starts without a change
        d.seen(&h(9), wed);
        assert!(d.book(Week::of_unix_ms(wed)).unwrap().seen(&h(9)).is_none());
        tick(&mut d, at("2026-11-23"));
        assert_eq!(d.summary(&h(1), at("2026-11-23")).unwrap().change, None);
    }

    #[test]
    fn pinned_files_decide_what_is_official() {
        let mut w = World::new("2026-11-18", 0);
        let (track, car) = (w.d.week().unwrap().track, w.d.week().unwrap().car);
        let mut fp = tuned(DEFAULT_TUNE);
        fp.tracks = [0x11; 8];
        fp.cars = [0x22; 14];
        assert!(!w.d.pin(&Fingerprint::default(), "Ann", at("2026-11-18")), "a game that reported nothing");
        assert!(w.d.pin(&fp, "Ann", at("2026-11-18")));
        assert!(w.d.drain_writes().iter().any(|x| x.file == store::REFERENCE_FILE));
        let mut other_car = fp;
        other_car.cars[usize::from(car) - 1] = 0x33;
        let mut other_track = fp;
        other_track.tracks[usize::from(track) % 8] = 0x33;
        assert!(w.d.official(&fp, track, car) && !w.d.official(&other_car, track, car));
        assert!(w.d.official(&other_track, track, car), "another track's file does not matter");
        // a run plans with it
        let wed = at("2026-11-18") + 3_600_000;
        w.d.join(Member::new(1, h(1), "A", [0; 3], other_car), wed).unwrap();
        w.start(1, wed).unwrap();
        assert!(!w.d.room().runs().next().unwrap().1.plan.official);
    }

    #[test]
    fn monday_ends_an_old_week_run_after_its_grace() {
        let mut w = World::new("2026-11-22", 2);
        let start = at("2026-11-23") - 5 * 60_000;
        w.start(1, start).unwrap();
        let go = w.load(1, start);
        w.lap(1, go, 1, 60_000);
        let old = w.d.week().unwrap().clone();
        // Monday 00:00: a new week rolls; the run goes on, its attempts are Sunday's
        w.lap(1, go, 2, 400_000);
        assert_eq!(w.d.week().unwrap().week.to_string(), "2026-W48");
        assert_eq!((w.entry("2026-11-22", 1).used, w.bank(1)), (2, 8));
        // a run started on Monday is on the new week's track, from the new week's bank, and alone on its grid
        let mon = at("2026-11-23") + 60_000;
        w.start(2, mon).unwrap();
        let grid = w.out.iter().rev().find_map(|(p, m)| match m {
            ServerMsg::StartLoading { track, grid, .. } if *p == 2 => Some((*track, grid.clone())),
            _ => None,
        });
        let (track, grid) = grid.unwrap();
        assert_eq!((track, grid[0].player, grid[1].player), (w.d.week().unwrap().track, 0, 2));
        assert_ne!(track, old.track);
        w.load(2, mon);
        // the grace (30 min) ends the old run
        w.tick(at("2026-11-23") + 30 * 60_000 - 1);
        assert!(w.d.drain_run_over().is_empty());
        w.tick(at("2026-11-23") + 30 * 60_000);
        let over = w.d.drain_run_over();
        assert_eq!((over.len(), over[0].0, over[0].1.why, over[0].1.week), (1, 1, RunEnd::WeekOver, old.week));
        // Monday's bank for player 1: 10 again, nothing of Sunday's run taken from it
        w.start(1, at("2026-11-23") + 31 * 60_000).unwrap();
        assert_eq!((w.loading(1), w.bank(1)), (Some(11), 10));
    }

    // ---- the ghosts (phase 4) ----

    use crate::proto::{StateBody, LEADER_SLOT, MDE_BYTES};

    impl World {
        /// `player`'s run that went at `go` drives race clock `from` to `to` (ms), one state every 33 ms marked `mark`.
        fn drive(&mut self, player: PlayerId, go: u64, from: u32, to: u32, mark: u8) {
            let mut c = from;
            while c < to {
                let body = StateBody { clock_ms: f64::from(c), block: [mark; MDE_BYTES], vel: [0.0; 3], ang: [0.0; 3], respawns: 0, lap: 1, keys: 0, finished_ms: None };
                self.msg(player, ClientMsg::State(body.to_bytes()), go + u64::from(c));
                c += 33;
            }
        }

        /// `player` starts a run at `unix`, drives its out lap of 10 s and then laps of `laps` ms (states marked with the
        /// player's number, and one past the last line), and quits. The answer is GO.
        fn run(&mut self, player: PlayerId, unix: u64, laps: &[u32]) -> u64 {
            self.start(player, unix).unwrap();
            let go = self.load(player, unix + 1000);
            let mut t = 10_000;
            self.drive(player, go, 0, t, player as u8);
            self.lap(player, go, 1, t);
            for (i, ms) in laps.iter().enumerate() {
                self.drive(player, go, t, t + ms, player as u8);
                t += ms;
                self.lap(player, go, i as u8 + 2, t);
            }
            self.drive(player, go, t, t + 1, player as u8);
            let end = go + u64::from(t) + 1000;
            self.d.end_run(player, World::now(end), end, &mut self.out);
            go
        }

        /// The newest `DailyGhosts` to `player`, as (kind, name, ms, place).
        fn ghosts(&self, player: PlayerId) -> Option<Vec<(GhostKind, String, u32, u32)>> {
            self.out.iter().rev().find_map(|(p, m)| match m {
                ServerMsg::DailyGhosts(rows) if *p == player => Some(rows.iter().map(|g| (g.kind, g.name.clone(), g.ms, g.place)).collect()),
                _ => None,
            })
        }
    }

    #[test]
    fn the_leader_and_my_best_ghosts_follow_the_week() {
        let wed = at("2026-11-18") + 10 * 3_600_000;
        let week = Week::of_unix_ms(wed);
        let mut w = World::new("2026-11-18", 2);
        // P1: nothing to chase on the first timed lap; each new best is its MY BEST a moment after the line; leading, no
        // LEADER
        w.start(1, wed).unwrap();
        let go = w.load(1, wed + 1000);
        w.drive(1, go, 0, 10_000, 1);
        w.lap(1, go, 1, 10_000);
        assert_eq!(w.ghosts(1), None, "no lap kept yet: nothing to tell");
        w.drive(1, go, 10_000, 19_000, 1);
        w.lap(1, go, 2, 19_000);
        w.drive(1, go, 19_000, 19_001, 1);
        assert_eq!(w.ghosts(1), Some(vec![(GhostKind::MyBest, "P1".into(), 9000, 1)]));
        w.drive(1, go, 19_001, 27_000, 1);
        w.lap(1, go, 3, 27_000);
        w.drive(1, go, 27_000, 36_000, 1);
        assert_eq!(w.ghosts(1), Some(vec![(GhostKind::MyBest, "P1".into(), 8000, 1)]));
        // a slower lap is not kept
        w.lap(1, go, 4, 36_000);
        w.drive(1, go, 36_000, 36_001, 1);
        w.d.end_run(1, World::now(go + 37_000), go + 37_000, &mut w.out);
        assert_eq!(w.d.tapes().get(week, &h(1)).map(|k| (k.ms, k.official)), Some((8000, true)));
        // P2: P1's lap is LEADER from the first timed lap on, on P2's clock; P2's own lap is MY BEST from then on
        w.start(2, wed + 600_000).unwrap();
        let go2 = w.load(2, wed + 601_000);
        w.drive(2, go2, 0, 10_000, 2);
        w.lap(2, go2, 1, 10_000);
        assert_eq!(w.ghosts(2), Some(vec![(GhostKind::Leader, "P1".into(), 8000, 1)]));
        w.out.clear();
        w.d.relay(World::now(go2 + 10_500), &mut w.out);
        let leader = w.d.tapes().tape(week, &h(1)).unwrap().clone();
        let due = leader.states.iter().map(ghost::clock_of).filter(|c| *c <= 500.0).fold(f64::MIN, f64::max);
        let got: Vec<(u8, f64, u8)> = w.out.iter().filter_map(|(p, m)| if let (2, ServerMsg::States(l)) = (p, m) { Some(l) } else { None }).flatten().map(|(s, b)| (*s, StateBody::from_bytes(b).clock_ms, b[8])).collect();
        assert_eq!(got, vec![(LEADER_SLOT, 10_000.0 + due, 1)], "P1's state, on P2's lap clock");
        w.drive(2, go2, 10_000, 19_500, 2);
        w.lap(2, go2, 2, 19_500);
        w.drive(2, go2, 19_500, 19_501, 2);
        assert_eq!(w.ghosts(2), Some(vec![(GhostKind::Leader, "P1".into(), 8000, 1), (GhostKind::MyBest, "P2".into(), 9500, 2)]));
        let files: Vec<(String, bool)> = w.d.drain_tapes().into_iter().map(|t| (t.file, t.bytes.is_some())).collect();
        assert_eq!(files, [(LapTape::file(week, &h(1)), true), (LapTape::file(week, &h(2)), true)]);
        // the admin's look at a lap
        let later = go2 + 20_000;
        let r = w.d.replay("p2", later).unwrap();
        assert_eq!((r.ms, r.archive_name.as_str()), (9500, "2026-W47-P2"));
        assert!(r.line.starts_with("P2's lap of 2026-W47: 0:09.500 (official)"), "{}", r.line);
        assert_eq!(LapTape::decode(week, h(2), &r.tape).map(|l| l.ms), Ok(9500));
        assert!(w.d.replay("Nobody", later).is_err());
        assert!(w.d.status(later).ends_with(&format!("2 best-lap tapes, 0.0 of {} MB", w.d.cfg.tape_bytes >> 20)), "{}", w.d.status(later));
        // a strike takes the lap away: P2 leads, and from its next lap on it has no LEADER
        w.d.strike("P1", later).unwrap();
        assert!(w.d.tapes().get(week, &h(1)).is_none());
        assert!(w.d.replay("P1", later).unwrap_err().contains("no lap of 2026-W47"));
        assert_eq!(w.d.pick(week, &h(2), GhostKind::Leader), None);
        w.drive(2, go2, 19_501, 29_500, 2);
        w.lap(2, go2, 3, 29_500);
        assert_eq!(w.ghosts(2), Some(vec![(GhostKind::MyBest, "P2".into(), 9500, 1)]));
    }

    #[test]
    fn the_leader_ghost_is_the_fastest_official_lap_the_viewer_may_see() {
        // Saturday: P3 drives 9 s; blind Sunday: P1 8 s, and P4 7 s with changed tuning (unofficial)
        let sat = at("2026-11-21") + 10 * 3_600_000;
        let sun = at("2026-11-22") + 10 * 3_600_000;
        let week = Week::of_unix_ms(sun);
        let mut w = World::new("2026-11-21", 3);
        w.d.join(Member::new(4, h(4), "P4", [4; 3], tuned(1)), sat).unwrap();
        w.run(3, sat, &[9000]);
        w.run(1, sun, &[8000]);
        w.run(4, sun + 600_000, &[7000]);
        let leader = |w: &World, viewer: u16| w.d.pick(week, &h(viewer), GhostKind::Leader).map(|(t, r)| (t.hash, r.place));
        // P1's time is hidden from P2 and P3, P4's is unofficial: P2 chases P3; P3 and P1 see nobody ahead
        assert_eq!(leader(&w, 2), Some((h(3), 3)));
        assert_eq!((leader(&w, 3), leader(&w, 1)), (None, None));
        assert_eq!(w.d.pick(week, &h(4), GhostKind::MyBest).map(|(t, r)| (t.ms, r.official, r.place)), Some((7000, false, 1)));
        // without blind Sunday P1 leads for everybody
        w.d.cfg.blind = false;
        assert_eq!((leader(&w, 2), leader(&w, 3), leader(&w, 4)), (Some((h(1), 2)), Some((h(1), 2)), Some((h(1), 2))));
        w.d.cfg.blind = true;
        // Monday: the week is final; its official laps stay as a record (at most 3), the unofficial one goes
        let lines = w.tick(at("2026-11-23") + 60_000);
        assert_eq!(w.d.tapes().iter().map(|(wk, h, _)| (wk, *h)).collect::<Vec<_>>(), [(week, h(1)), (week, h(3))]);
        assert!(lines.iter().any(|l| l == "weekly: 2026-W47 is final: 2 best laps kept as a record, 1 other tapes removed"), "{lines:?}");
        assert_eq!(w.d.drain_tapes().iter().filter(|t| t.bytes.is_none()).map(|t| t.file.clone()).collect::<Vec<_>>(), [LapTape::file(week, &h(4))]);
    }
}
