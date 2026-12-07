//! REMASTER Multi page, the room, the logic (#7 phase 5 part b): `lobby.html` of
//! `reference_materials/ui-overhaul/multi-overhaul/`. A player who created or joined a session sees the room instead of
//! the tab bar: READY, CAR, TRACK, LAPS, WEATHER, RECORD RACE, EXTRA CARS and LEAVE on the left, the players, the chat. The room itself is the server's
//! (`Client::room`), the page keeps only the cursor and the chat. `multi_room_draw.rs` draws it.
//!
//! Rules (the server's, `motor_net::session`): the race loads by itself 5 s after everybody is ready; a car can only
//! change while not ready; the owner's track, laps or weather un-ready everybody; a race that is on keeps the room in its
//! phase and a player who joins waits for the next one.

use super::multi::*;
use super::*;
use motor_net::proto::{Phase, PlayerId, Reason, Room, RoomPlayer, SessionId, WeatherPick, CHAT_CHARS};
use motorview::netplay::NetStage;

/// The id of the chat line in `Game::editing` (`EDIT_LAST` of the page).
pub(super) const E_CHAT: usize = 29;
/// The left column: READY, CAR, TRACK, LAPS, WEATHER (#638), RECORD RACE (#412), EXTRA CARS (#705), LEAVE ROOM.
pub(super) const ROOM_ROWS: usize = 8;
/// The row of WEATHER.
pub(super) const ROW_WEATHER: usize = 4;
/// The row of RECORD RACE.
pub(super) const ROW_RECORD: usize = 5;
/// The row of EXTRA CARS.
pub(super) const ROW_EXTRAS: usize = 6;
/// The row of LEAVE ROOM.
pub(super) const ROW_LEAVE: usize = 7;
/// Seconds from "everybody is ready" to the loading (the server's `ready_delay`).
pub(super) const READY_DELAY_S: f32 = 5.0;
/// Chat lines kept.
const CHAT_KEEP: usize = 60;

/// One line of the room's chat; `from` = the sender's name and colour, `None` = the room says it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChatLine {
    pub from: Option<(String, [u8; 3])>,
    pub text: String,
}

/// What the room looked like a frame ago, to tell who joined and what changed.
#[derive(Clone, Debug, Default)]
struct Snap {
    id: SessionId,
    /// id, name and the server's `RoomPlayer::flags`
    players: Vec<(PlayerId, String, u8)>,
    owner: PlayerId,
    track: u8,
    laps: u8,
    weather: WeatherPick,
    extra_cars: bool,
    /// the own car in the room (#705: the server may swap it)
    car: u8,
}

/// `--multi-state room*`: a room with no connection behind it.
#[derive(Clone, Debug)]
pub(crate) struct DemoRoom {
    pub room: Room,
    pub me: PlayerId,
    /// the countdown's seconds left, 0..=5
    pub left: Option<f32>,
    /// the player's own connection is silent (the Reconnecting state)
    pub stalled: bool,
    /// the server records races (`Welcome::record`)
    pub records: bool,
}

#[derive(Default)]
pub(crate) struct RoomUi {
    /// the left column's row, 0..ROOM_ROWS
    pub sel: usize,
    /// the chat card has the cursor
    pub chat_focus: bool,
    pub chat: Vec<ChatLine>,
    /// the text of the chat line being typed
    pub text: String,
    snap: Option<Snap>,
    /// the Car screen was opened from the room: the car index to put back on Esc
    pub car_from: Option<usize>,
    pub demo: Option<DemoRoom>,
}

/// What the chat says when a player's `RoomPlayer::flags` change from `before` to `now`: a warning once for each way the
/// game differs, the away state both ways. Nothing for a flag that was already set.
fn flag_lines(name: &str, before: u8, now: u8) -> Vec<String> {
    let who = name.to_uppercase();
    let new = now & !before;
    let mut out = Vec::new();
    if new & RoomPlayer::DATA != 0 {
        out.push(format!("{who}: TRACK OR CAR FILES DIFFER FROM THE CREATOR'S"));
    }
    if new & RoomPlayer::TUNE != 0 {
        out.push(format!("{who}: PHYSICS TUNING DIFFERS FROM THE CREATOR'S"));
    }
    if new & RoomPlayer::AWAY != 0 {
        out.push(format!("{who} IS NOT HEARD FROM · THE SEAT IS HELD"));
    }
    if before & RoomPlayer::AWAY != 0 && now & RoomPlayer::AWAY == 0 {
        out.push(format!("{who} IS BACK"));
    }
    out
}

/// The room as the page draws and drives it.
pub(super) struct RoomView<'a> {
    pub room: &'a Room,
    pub me: PlayerId,
    /// seconds until the race loads, while everybody is ready
    pub left: Option<f32>,
    /// this game hears nothing from the server: its connection is looking for the way back
    pub stalled: bool,
    /// the server records races: RECORD RACE can be switched on (#412)
    pub records: bool,
}

impl RoomView<'_> {
    pub fn mine(&self) -> Option<&motor_net::proto::RoomPlayer> {
        self.room.players.iter().find(|p| p.id == self.me)
    }

    pub fn owner(&self) -> bool {
        self.room.owner == self.me
    }

    /// The players the owner may remove: all but the owner.
    pub fn others(&self) -> Vec<&RoomPlayer> {
        self.room.players.iter().filter(|p| p.id != self.room.owner).collect()
    }

    pub fn owner_name(&self) -> String {
        self.room.players.iter().find(|p| p.id == self.room.owner).map_or_else(String::new, |p| p.name.clone())
    }
}

impl Game {
    /// The room the player is in, when the page shows it: a lobby connection in a session (or the preview's).
    pub(super) fn room_view(&self) -> Option<RoomView<'_>> {
        if let Some(d) = &self.multi.room.demo {
            return Some(RoomView { room: &d.room, me: d.me, left: d.left, stalled: d.stalled, records: d.records });
        }
        let n = self.net.as_ref().filter(|n| n.player.plan().manual && n.player.stage() == NetStage::InRoom)?;
        let c = n.player.client();
        let room = c.room()?;
        let left = room.start_at.and_then(|at| c.server_now_ms(n.now_ms()).map(|now| ((at as f64 - now) / 1000.0) as f32));
        // the clock is not known yet: the whole delay
        let left = room.start_at.map(|_| left.unwrap_or(READY_DELAY_S).clamp(0.0, READY_DELAY_S));
        Some(RoomView { room, me: c.player()?, left, stalled: n.player.stalled(), records: c.server_records() })
    }

    pub(crate) fn in_room(&self) -> bool {
        self.room_view().is_some()
    }

    pub(super) fn track_name(&self, n: u8) -> String {
        self.tracks.iter().find(|t| t.n == u32::from(n)).map_or_else(|| format!("TRACK {n}"), |t| t.name.to_uppercase())
    }

    /// Once a frame (`multi_tick`): the room against the one before it. Who came and went, a changed track, laps or weather
    /// and a new owner are said in the chat in the room's voice; another session starts a new chat.
    pub(crate) fn room_watch(&mut self) {
        if self.multi.room.demo.is_some() {
            return;
        }
        let now = self.room_view().map(|v| Snap { id: v.room.id, players: v.room.players.iter().map(|p| (p.id, p.name.clone(), p.flags)).collect(), owner: v.room.owner, track: v.room.track, laps: v.room.laps, weather: v.room.weather, extra_cars: v.room.extra_cars, car: v.mine().map_or(0, |p| p.car) });
        let Some(now) = now else { return };
        let me = self.room_view().map_or(0, |v| v.me);
        // #705: the server swapped a car the room does not allow (a join, the owner's switch): the pick follows it;
        // #787: also for a car a game in the room lacks
        let mut swapped = None;
        if !self.room_car_open() && self.car_barred(self.settings.car) && now.car != 0 {
            if let Some(i) = self.cars.iter().position(|c| c.id == u32::from(now.car)) {
                self.settings.car = i;
                let why = if now.extra_cars { "THAT CAR IS NOT IN EVERYBODY'S GAME" } else { "EXTRA CARS ARE OFF IN THIS ROOM" };
                swapped = Some(format!("{why}: YOU DRIVE THE {}", self.cars[i].name.to_uppercase()));
            }
        }
        let prev = self.multi.room.snap.take();
        let old = prev.as_ref().filter(|o| o.id == now.id);
        let mut said = Vec::new();
        match old {
            None => {
                // another session than the one the chat is of (a chat line that came with the first room stays)
                if prev.is_some() {
                    self.multi.room.chat.clear();
                }
                (self.multi.room.sel, self.multi.room.chat_focus) = (0, false);
                said.extend(now.players.iter().filter(|p| p.0 == me).map(|p| format!("{} JOINED", p.1.to_uppercase())));
                said.extend(now.players.iter().flat_map(|p| flag_lines(&p.1, 0, p.2)));
            }
            Some(o) => {
                said.extend(now.players.iter().filter(|p| !o.players.iter().any(|q| q.0 == p.0)).map(|p| format!("{} JOINED", p.1.to_uppercase())));
                // a player's flags: new warnings and the away state coming and going
                for p in &now.players {
                    let before = o.players.iter().find(|q| q.0 == p.0).map_or(0, |q| q.2);
                    said.extend(flag_lines(&p.1, before, p.2));
                }
                said.extend(o.players.iter().filter(|p| !now.players.iter().any(|q| q.0 == p.0)).map(|p| format!("{} LEFT", p.1.to_uppercase())));
                if now.owner != o.owner {
                    if let Some(p) = now.players.iter().find(|p| p.0 == now.owner) {
                        said.push(format!("{} IS THE OWNER NOW", p.1.to_uppercase()));
                    }
                }
                if now.track != o.track {
                    said.push(format!("TRACK: {} · EVERYBODY UN-READY", self.track_name(now.track)));
                }
                if now.laps != o.laps {
                    said.push(format!("LAPS: {} · EVERYBODY UN-READY", now.laps));
                }
                if now.weather != o.weather {
                    let w = if now.weather == WeatherPick::Random { "RANDOM" } else { now.weather.caps() };
                    said.push(format!("WEATHER: {w} · EVERYBODY UN-READY"));
                }
                if now.extra_cars != o.extra_cars {
                    said.push(format!("EXTRA CARS {} · EVERYBODY UN-READY", if now.extra_cars { "ALLOWED" } else { "OFF" }));
                }
            }
        }
        said.extend(swapped);
        for text in said {
            self.room_say(None, text);
        }
        self.multi.room.snap = Some(now);
    }

    /// A line into the chat.
    pub(crate) fn room_say(&mut self, from: Option<(String, [u8; 3])>, text: String) {
        let line = ChatLine { from, text };
        // a network race shows the last lines over the track (#7 phase 7a)
        if let (true, Some(r)) = (self.multi(), &mut self.race) {
            r.chat.push(line.clone());
        }
        let chat = &mut self.multi.room.chat;
        chat.push(line);
        if chat.len() > CHAT_KEEP {
            chat.drain(..chat.len() - CHAT_KEEP);
        }
    }

    /// The line of the recording's download (#412, "RECORDING: ..."): it rewrites the chat's last line when that is the
    /// download's, else it is a new line. `to_race`: a race's chat shows it too (the start and the end, not each step).
    pub(crate) fn room_say_progress(&mut self, text: String, to_race: bool) {
        match self.multi.room.chat.last_mut().filter(|l| l.from.is_none() && l.text.starts_with("RECORDING: ")) {
            Some(last) => {
                last.text = text.clone();
                if let (true, true, Some(r)) = (to_race, self.multi(), &mut self.race) {
                    r.chat.push(ChatLine { from: None, text });
                }
            }
            None => self.room_say(None, text),
        }
    }

    /// The player is out of the session (`NetNote::LeftRoom`): the list again. Another reason than the player's own
    /// leaving is a requester (the session closed, removed).
    pub(crate) fn room_left(&mut self, why: Reason) {
        // #711: the room's Car screen (or the Classic slide into it) gives way to the page, the car shown not chosen,
        // as after Esc. At once: a slide's deferred switch would come after the room is forgotten
        if let Some(from) = self.multi.room.car_from.take() {
            self.settings.car = from;
            self.switch(Screen::Multi, None);
        }
        self.leave_ask = None;
        self.multi.room = RoomUi::default();
        // #578: the weekly room ends with it
        self.multi.weekly = super::weekly::WeeklyUi::default();
        self.editing = None;
        self.osk = None;
        self.multi.modal = Modal::None;
        if why != Reason::Left {
            let e = self.multi_err_of(why, false);
            self.multi.modal = Modal::Error(e, 0);
            self.ev_override = Some(ev::SELECT_ERROR);
        }
    }

    /// The race was loaded, left or lost: what the page keeps of the room is the chat.
    pub(crate) fn room_race_started(&mut self) {
        self.editing = None;
        self.osk = None;
        self.multi.room.chat_focus = false;
        self.multi.room.text.clear();
    }

    // ------------------------------------------------------------ the keys

    /// The keys of the room (not typing, not a requester): the left column, the chat card.
    pub(crate) fn room_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        let Some(v) = self.room_view() else { return };
        let (own, ready, lobby) = (v.owner(), v.mine().is_some_and(|p| p.ready), v.room.phase == Phase::Lobby);
        let (track, laps, records) = (v.room.track, v.room.laps, v.records);
        let (recording, extra_cars, weather) = (v.room.record.is_some(), v.room.extra_cars, v.room.weather);
        let mut e = None;
        if back {
            return self.room_leave_ask();
        }
        if self.multi.room.chat_focus {
            if left {
                self.multi.room.chat_focus = false;
            } else if enter {
                self.room_type();
            }
            return;
        }
        let i = self.multi.room.sel;
        if up || down {
            e = Self::room_step(&mut self.multi.room.sel, down);
        } else if right && (!(1..=ROW_EXTRAS).contains(&i) || i >= 2 && !own) {
            self.multi.room.chat_focus = true;
        } else {
            match i {
                0 if enter => {
                    if lobby {
                        self.net_ready(!ready);
                    } else {
                        e = Some(ev::SELECT_ERROR);
                    }
                }
                1 if enter && !ready && lobby => self.room_car_screen(),
                1 if left || right => {
                    if ready || !lobby {
                        e = Some(ev::SELECT_ERROR);
                    } else {
                        self.room_car_step(right);
                    }
                }
                1 if enter => e = Some(ev::SELECT_ERROR),
                2 | 3 if left || right || enter => {
                    let up = !left;
                    let (cur, lo, hi) = if i == 2 { (track, 1, motor_net::proto::TRACK_MAX) } else { (laps, 1, motor_net::proto::LAPS_MAX) };
                    let to = if up { cur.saturating_add(1).min(hi) } else { cur.saturating_sub(1).max(lo) };
                    if !own || !lobby || to == cur {
                        e = Some(ev::SELECT_ERROR);
                    } else if let Some(n) = &mut self.net {
                        if i == 2 {
                            n.player.set_track(to);
                        } else {
                            n.player.set_laps(to);
                        }
                    }
                }
                // WEATHER (#638): the owner, in the lobby; Enter steps up, the ends stay
                ROW_WEATHER if left || right || enter => {
                    let at = weather as usize;
                    let to = if left { at.saturating_sub(1) } else { (at + 1).min(WeatherPick::ALL.len() - 1) };
                    if !own || !lobby || to == at {
                        e = Some(ev::SELECT_ERROR);
                    } else {
                        self.room_set_weather(WeatherPick::ALL[to]);
                    }
                }
                // RECORD RACE (#412): the owner, in the lobby, on a server that records
                ROW_RECORD if left || right || enter => {
                    if !own || !lobby || !records {
                        e = Some(ev::SELECT_ERROR);
                    } else {
                        self.room_set_record(!recording);
                    }
                }
                // EXTRA CARS (#705): the owner, in the lobby
                ROW_EXTRAS if left || right || enter => {
                    if !own || !lobby {
                        e = Some(ev::SELECT_ERROR);
                    } else {
                        self.room_set_extra_cars(!extra_cars);
                    }
                }
                ROW_LEAVE if enter => self.room_leave_ask(),
                _ => {}
            }
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    /// The room's weather (#638); the server un-readies everybody.
    fn room_set_weather(&mut self, pick: WeatherPick) {
        if let Some(d) = &mut self.multi.room.demo {
            d.room.weather = pick;
        } else if let Some(n) = &mut self.net {
            n.player.set_weather(pick);
        }
    }

    /// RECORD RACE on (no name) or off, as the owner's `/record` does; the server un-readies everybody (#412).
    fn room_set_record(&mut self, on: bool) {
        if let Some(d) = &mut self.multi.room.demo {
            d.room.record = on.then(String::new);
        } else if let Some(n) = &mut self.net {
            n.player.set_record(on.then_some(""));
        }
    }

    /// EXTRA CARS allowed or off (#705); the server un-readies everybody and swaps the cars it has to.
    fn room_set_extra_cars(&mut self, on: bool) {
        if let Some(d) = &mut self.multi.room.demo {
            d.room.extra_cars = on;
        } else if let Some(n) = &mut self.net {
            n.player.set_extra_cars(on);
        }
    }

    /// #705: the room the player is in keeps the patch 3.0 cars out, so its car lists skip them.
    pub(crate) fn car_hidden(&self, i: usize) -> bool {
        (self.screen == Screen::Multi || self.room_car_open()) && self.car_barred(i)
    }

    /// Car `i` is one the room the player is in can't take (#705: extra cars off; #787: a game in the room lacks it).
    fn car_barred(&self, i: usize) -> bool {
        self.room_view().is_some_and(|v| self.cars.get(i).is_some_and(|c| !v.room.can_pick(c.id as u8)))
    }

    /// Move the cursor of the left column by one; the end sound at the ends.
    fn room_step(sel: &mut usize, down: bool) -> Option<u32> {
        let to = if down { Some(*sel + 1).filter(|&i| i < ROOM_ROWS) } else { sel.checked_sub(1) };
        match to {
            Some(i) => {
                *sel = i;
                Some(if down { ev::CURSOR_DOWN } else { ev::CURSOR_UP })
            }
            None => Some(ev::CURSOR_END),
        }
    }

    /// READY: the server is told (the preview just flips it).
    pub(super) fn net_ready(&mut self, on: bool) {
        if let Some(d) = &mut self.multi.room.demo {
            let me = d.me;
            if let Some(p) = d.room.players.iter_mut().find(|p| p.id == me) {
                p.ready = on;
            }
        } else if self.net.is_some() {
            // #835: the profile with the car it is readying in
            let car = self.room_view().and_then(|v| v.mine().map(|p| p.car)).unwrap_or(1);
            self.net_send_profile(car);
            if let Some(n) = &mut self.net {
                n.player.set_ready(on);
            }
        }
    }

    /// LEAVE ROOM, Esc (#709): the question first, Stay the first choice. The preview asks too (it can be shot).
    pub(super) fn room_leave_ask(&mut self) {
        self.leave_ask = Some(1);
        self.ev_override = Some(ev::REQUESTER);
    }

    /// Who the "Leave the room?" question is for: an owner with company hands the room over, an owner alone closes it
    /// (the weekly room has no owner).
    pub(crate) fn leave_as(&self) -> LeaveAs {
        match self.room_view().filter(|v| v.owner() && !self.in_weekly()) {
            Some(v) if v.others().is_empty() => LeaveAs::OwnerAlone,
            Some(_) => LeaveAs::Owner,
            None => LeaveAs::Member,
        }
    }

    /// The question was answered Yes: the session list again (the connection stays).
    pub(crate) fn room_leave_now(&mut self) {
        if self.multi.room.demo.is_some() {
            return;
        }
        if let Some(n) = &mut self.net {
            n.player.leave_session();
        }
        self.ev_override = Some(ev::ESCAPE);
    }

    /// Left / Right on CAR: the next installed car (#704: no unlocks here; #705: not the extra cars of a room without
    /// them), round the ends.
    fn room_car_step(&mut self, right: bool) {
        let n = self.cars.len().max(1);
        let step = |from: usize| if right { (from + 1) % n } else { (from + n - 1) % n };
        let mut to = step(self.settings.car);
        while to != self.settings.car && self.car_hidden(to) {
            to = step(to);
        }
        if to == self.settings.car {
            return;
        }
        self.settings.car = to;
        self.room_send_car();
        self.ev_override = Some(if right { ev::CURSOR_DOWN } else { ev::CURSOR_UP });
    }

    /// #787: the server kept the car it had (a refused `SetCar`): the pick, and with it the hologram, goes back to it.
    pub(super) fn room_car_refused(&mut self) {
        if self.room_car_open() {
            return;
        }
        let Some(id) = self.room_view().and_then(|v| v.mine().map(|p| p.car)) else { return };
        if let Some(i) = self.cars.iter().position(|c| c.id == u32::from(id)) {
            self.settings.car = i;
        }
    }

    fn room_send_car(&mut self) {
        let id = self.cars.get(self.settings.car).map_or(1, |c| c.id as u8);
        if let Some(d) = &mut self.multi.room.demo {
            let me = d.me;
            if let Some(p) = d.room.players.iter_mut().find(|p| p.id == me) {
                p.car = id;
            }
        } else if let Some(n) = &mut self.net {
            n.player.set_car(id);
        }
    }

    /// Enter on CAR: the Car screen; it comes back here.
    fn room_car_screen(&mut self) {
        self.multi.room.car_from = Some(self.settings.car);
        self.go(Screen::Car);
    }

    /// The Car screen is the room's (Enter chooses, Esc leaves the choice as it was).
    pub(crate) fn room_car_open(&self) -> bool {
        self.multi.room.car_from.is_some() && self.screen == Screen::Car
    }

    /// The room's track name and laps for the Car screen's strip, while it is the room's.
    pub(crate) fn room_car_info(&self) -> Option<(String, u8)> {
        let v = self.room_view().filter(|_| self.room_car_open())?;
        let name = self.tracks.iter().find(|t| t.n == u32::from(v.room.track)).map_or_else(String::new, |t| t.name.clone());
        Some((name, v.room.laps))
    }

    /// Back from the Car screen to the room: `keep` = the car shown is the choice.
    pub(crate) fn room_car_done(&mut self, keep: bool) {
        let Some(from) = self.multi.room.car_from.take() else { return };
        if !keep {
            self.settings.car = from;
        }
        if self.settings.car != from && !self.car_barred(self.settings.car) {
            self.room_send_car();
        }
        self.go(Screen::Multi);
    }

    // ------------------------------------------------------------ remove a player

    /// K: the owner's REMOVE A PLAYER requester. Anybody else, or an owner alone in the room, gets the refusing sound.
    pub(crate) fn room_remove_open(&mut self) {
        let ok = self.room_view().is_some_and(|v| v.owner() && !v.others().is_empty());
        if ok {
            self.multi.modal = Modal::Remove { sel: 0, button: 0 };
            self.ev_override = Some(ev::SELECT);
        } else {
            self.ev_override = Some(ev::SELECT_ERROR);
        }
    }

    /// The keys of the requester: Up / Down pick the player (Down past the last one goes to the buttons, Up comes
    /// back), Enter on the list goes to REMOVE, where Enter removes; Left / Right change between REMOVE and CANCEL.
    pub(crate) fn room_remove_key(&mut self, up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool) {
        let others: Vec<(PlayerId, String)> = self.room_view().map(|v| v.others().iter().map(|p| (p.id, p.name.clone())).collect()).unwrap_or_default();
        let Modal::Remove { sel, button } = &mut self.multi.modal else { return };
        if others.is_empty() || back {
            self.multi.modal = Modal::None;
            return;
        }
        *sel = (*sel).min(others.len() - 1);
        let mut kick = None;
        let mut e = None;
        match *button {
            0 if down && *sel + 1 < others.len() => (*sel, e) = (*sel + 1, Some(ev::CURSOR_DOWN)),
            0 if down => (*button, e) = (1, Some(ev::CURSOR_DOWN)),
            0 if up && *sel > 0 => (*sel, e) = (*sel - 1, Some(ev::CURSOR_UP)),
            0 if up => e = Some(ev::CURSOR_END),
            0 if enter => *button = 1,
            1 | 2 if up => (*button, e) = (0, Some(ev::CURSOR_UP)),
            1 | 2 if left || right => *button = if right { 2 } else { 1 },
            1 if enter => kick = Some(others[*sel].0),
            2 if enter => self.multi.modal = Modal::None,
            _ => {}
        }
        if let Some(id) = kick {
            self.multi.modal = Modal::None;
            self.room_kick(id);
        }
        if e.is_some() {
            self.ev_override = e;
        }
    }

    /// Remove `id` from the session (the server tells the room; the preview takes the player out itself).
    fn room_kick(&mut self, id: PlayerId) {
        if let Some(d) = &mut self.multi.room.demo {
            d.room.players.retain(|p| p.id != id);
        } else if let Some(n) = &mut self.net {
            n.player.kick(id);
        }
    }

    // ------------------------------------------------------------ chat

    /// T, or Enter on the chat card: type a line (a pad gets the keyboard sheet).
    pub(crate) fn room_type(&mut self) {
        self.multi.room.chat_focus = true;
        self.multi.room.text.clear();
        self.editing = Some((E_CHAT, String::new()));
        self.osk_open();
    }

    /// The editing keys of the chat line: Enter sends, Esc drops it.
    pub(crate) fn room_chat_key(&mut self, k: KeyCode) {
        match k {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let text = std::mem::take(&mut self.multi.room.text);
                self.sfx.push(Sfx::Menu(ev::SELECT));
                self.room_send(text.trim());
            }
            KeyCode::Escape => {
                self.multi.room.text.clear();
                self.sfx.push(Sfx::Menu(ev::ESCAPE));
            }
            _ => self.editing = Some((E_CHAT, String::new())),
        }
    }

    /// A line to the room (nothing for an empty one).
    fn room_send(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(CHAT_CHARS).collect();
        // #578: the weekly room has no `Room`: no commands, the line goes to everybody in it
        if self.in_weekly() {
            return self.weekly_say(&text);
        }
        if let Some(d) = &self.multi.room.demo {
            let (name, colour) = d.room.players.iter().find(|p| p.id == d.me).map_or(("YOU".to_owned(), [255; 3]), |p| (p.name.clone(), p.colour));
            return self.room_say(Some((name, colour)), text);
        }
        // the owner's chat commands (#7 phase 7b)
        let cmd = {
            let Some(n) = &self.net else { return };
            let c = n.player.client();
            let Some((room, me)) = c.room().zip(c.player()) else { return };
            let players: Vec<(PlayerId, &str)> = room.players.iter().map(|p| (p.id, p.name.as_str())).collect();
            let tracks: Vec<(u8, &str)> = self.tracks.iter().filter_map(|t| Some((u8::try_from(t.n).ok()?, t.name.as_str()))).collect();
            let ctx = motorview::chat_cmd::Ctx { players: &players, me, owner: room.owner, racing: room.phase != Phase::Lobby, tracks: &tracks };
            motorview::chat_cmd::parse(&text, &ctx)
        };
        use motorview::chat_cmd::Cmd;
        let Some(n) = &mut self.net else { return };
        match cmd {
            Cmd::Say(t) if t.is_empty() => {}
            Cmd::Say(t) => n.player.say(&t),
            Cmd::Kick(p) => n.player.kick(p),
            Cmd::Laps(l) => n.player.set_laps(l),
            Cmd::Track(t) => n.player.set_track(t),
            Cmd::Weather(w) => n.player.set_weather(w),
            Cmd::Record(name) => n.player.set_record(name.as_deref()),
            Cmd::Password(p) => n.player.set_password(&p),
            Cmd::Local(lines) => lines.into_iter().for_each(|l| self.room_say(None, l)),
        }
    }

    /// The digit keys send the Personal page's chat keys (ShortKey0..9, set in Options, Personal).
    pub(crate) fn room_short_key(&mut self, n: usize) {
        let text = self.settings.short_keys[n].trim().to_owned();
        if text.is_empty() {
            return self.room_say(None, format!("KEY {n} IS EMPTY · OPTIONS, PERSONAL, CHAT KEYS"));
        }
        self.room_send(&text);
    }

    /// The keys that are not the page's arrows: T types, the digits send a chat key. True when one was taken.
    pub(crate) fn room_letter_key(&mut self, k: KeyCode) -> bool {
        let weekly = self.in_weekly();
        if !(self.in_room() || weekly) || !matches!(self.multi.modal, Modal::None) || self.editing.is_some() {
            return false;
        }
        let digit = digit_of(k);
        match (k, digit) {
            (KeyCode::KeyT, _) => self.room_type(),
            // #578: the weekly room's REPUTATION tab: season or all time
            (KeyCode::KeyR, _) if weekly => self.weekly_rep_toggle(),
            (KeyCode::KeyK, _) if weekly => return false,
            // the remove-a-player requester is Remaster's; the Classic room has `/kick`
            (KeyCode::KeyK, _) if self.settings.view.modern_menu() => self.room_remove_open(),
            (_, Some(n)) => self.room_short_key(n),
            _ => return false,
        }
        true
    }
}

/// The digit a key stands for (the number row and the numpad): the chat keys 0-9.
pub(crate) fn digit_of(k: KeyCode) -> Option<usize> {
    Some(match k {
        KeyCode::Digit0 | KeyCode::Numpad0 => 0,
        KeyCode::Digit1 | KeyCode::Numpad1 => 1,
        KeyCode::Digit2 | KeyCode::Numpad2 => 2,
        KeyCode::Digit3 | KeyCode::Numpad3 => 3,
        KeyCode::Digit4 | KeyCode::Numpad4 => 4,
        KeyCode::Digit5 | KeyCode::Numpad5 => 5,
        KeyCode::Digit6 | KeyCode::Numpad6 => 6,
        KeyCode::Digit7 | KeyCode::Numpad7 => 7,
        KeyCode::Digit8 | KeyCode::Numpad8 => 8,
        KeyCode::Digit9 | KeyCode::Numpad9 => 9,
        _ => return None,
    })
}

// ------------------------------------------------------------ chat in the race (#7 phase 7a)

impl Game {
    /// The race's chat line is open (the keyboard types, it does not drive).
    pub(crate) fn race_typing(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| e.0 == crate::race_chat::EDIT_ID)
    }

    /// The Chat mode key (T) in a network race: type a line. There is no keyboard sheet: a pad has no chat key
    /// (design choice, the pad keeps driving while the keyboard types).
    pub(crate) fn race_type(&mut self) {
        let Some(r) = &mut self.race else { return };
        r.chat.text.clear();
        self.editing = Some((crate::race_chat::EDIT_ID, String::new()));
    }

    /// The editing keys of the race's chat line: Enter sends, Esc drops it (`LineEdit` has the rest, #707).
    pub(crate) fn race_chat_key(&mut self, k: KeyCode) {
        let Some(r) = &mut self.race else { return };
        match k {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let text = std::mem::take(&mut r.chat.text);
                self.room_send(text.trim());
            }
            KeyCode::Escape => r.chat.text.clear(),
            _ => self.editing = Some((crate::race_chat::EDIT_ID, String::new())),
        }
    }
}

impl Game {
    /// `--multi-state room`, `room-ready`, `room-owner`, `room-owner-wet`, `room-random`, `room-record`, `room-owner-record`, `room-no-record`, `room-extras-off`, `room-owner-extras-off`, `room-extras-missing`, `room-countdown`, `room-chat`, `room-race-on`, `room-wait` (a headless
    /// shot): the room of the mockup with its sample players. Returns false when `state` is not one of them.
    pub(super) fn preview_room(&mut self, state: &str) -> bool {
        use motor_net::proto::RoomPlayer;
        let p = |id: PlayerId, name: &str, car: u8, colour: [u8; 3], ready: bool, ping: u16| RoomPlayer { id, name: name.to_owned(), car, colour, ready, racing: true, ping, flags: 0, horn: String::new(), tier: 0 };
        let mut stalled = false;
        let mut players = vec![
            p(1, "Fredrik", 6, [0x7c, 0xf0, 0xa8], true, 24),
            p(2, "Sin", 9, [0x2f, 0x6b, 0xff], false, 38),
            p(3, "Danne", 2, [0xc7, 0x9b, 0xff], true, 61),
            p(4, "Abe", 3, [0xc9, 0xa7, 0x26], true, 112),
            p(5, "Bonnie", 1, [0xff, 0x5d, 0x8f], false, 189),
            p(6, "Axl", 4, [0xa3, 0xfa, 0xfa], true, 268),
        ];
        // #578: the tiers of the mockup (LEGEND, ACE, LEGEND, ACE, ACE, ACE)
        for (pl, tier) in players.iter_mut().zip([4, 3, 4, 3, 3, 3]) {
            pl.tier = tier;
        }
        let owner = matches!(state, "room-owner" | "room-owner-wet" | "room-kick" | "room-owner-record" | "room-owner-extras-off");
        let (name, track, laps, owner_id) = if owner { ("Sin's room", 2, 3, 2) } else { ("Friday Night", 8, 5, 1) };
        let mut left = None;
        let mut phase = Phase::Lobby;
        match state {
            "room-ready" => players[1].ready = true,
            "room" | "room-owner" | "room-owner-wet" | "room-random" | "room-chat" | "room-kick" | "room-record" | "room-owner-record" | "room-no-record" | "room-extras-off" | "room-owner-extras-off" | "room-extras-missing" => {}
            // Danne's tuning differs, Abe's files and car too; Axl is not heard from
            "room-warn" => {
                players[2].flags = RoomPlayer::TUNE;
                players[3].flags = RoomPlayer::DATA | RoomPlayer::TUNE;
            }
            "room-away" => {
                players[5].flags = RoomPlayer::AWAY;
                players[5].ping = 0;
            }
            // the player's own connection is silent: the room is the last one heard
            "room-reconnecting" => stalled = true,
            "room-countdown" => {
                players.iter_mut().for_each(|p| p.ready = true);
                left = Some(3.0);
            }
            "room-wait" => players.truncate(1),
            "room-race-on" => {
                phase = Phase::Racing;
                players.iter_mut().for_each(|p| p.ready = false);
                players[1].racing = false;
            }
            _ => return false,
        }
        let weather = match state {
            "room-owner-wet" => WeatherPick::Heavy,
            "room-random" => WeatherPick::Random,
            _ => WeatherPick::Dry,
        };
        let room = Room { id: 1, name: name.to_owned(), track, laps, min_players: 2, owner: owner_id, phase, start_at: left.map(|_| 1), strict: false, extra_cars: !state.contains("extras-off"), cars: if state.contains("extras-off") || state == "room-extras-missing" { 0x03ff } else { motor_net::proto::ALL_CARS }, weather, players, record: matches!(state, "room-record" | "room-owner-record").then(|| "Friday run".to_owned()) };
        let me = if state == "room-wait" { 1 } else { 2 };
        let mut room = room;
        if state == "room-wait" {
            room.players[0].name = "Sin".into();
            room.owner = 1;
        }
        self.multi.room = RoomUi { demo: Some(DemoRoom { room, me, left, stalled, records: state != "room-no-record" }), ..Default::default() };
        let line = |who: Option<(&str, [u8; 3])>, text: &str| ChatLine { from: who.map(|(n, c)| (n.to_owned(), c)), text: text.to_owned() };
        let (fr, da, ax) = (("Fredrik", [0x7c, 0xf0, 0xa8]), ("Danne", [0xc7, 0x9b, 0xff]), ("Axl", [0xa3, 0xfa, 0xfa]));
        self.multi.room.chat = vec![
            line(None, "DANNE JOINED"),
            line(Some(fr), "goldbridge tonight, 5 laps"),
            line(Some(da), "gl hf"),
            line(None, "ABE JOINED"),
            line(None, "BONNIE JOINED"),
            line(Some(ax), "sorry for my ping, I am on hotel wifi"),
            line(None, "SIN JOINED"),
            line(Some(fr), "hi sin, ready up when you are"),
        ];
        if state == "room-chat" {
            self.multi.room.chat_focus = true;
        }
        if state == "room-kick" {
            self.multi.modal = Modal::Remove { sel: 1, button: 0 };
        }
        // the lines the room's own watch would have said
        let (warn, away) = (state == "room-warn", state == "room-away");
        if warn {
            self.room_say(None, "DANNE: PHYSICS TUNING DIFFERS FROM THE CREATOR'S".into());
            self.room_say(None, "ABE: TRACK OR CAR FILES DIFFER FROM THE CREATOR'S".into());
            self.room_say(None, "ABE: PHYSICS TUNING DIFFERS FROM THE CREATOR'S".into());
        }
        if away {
            self.room_say(None, "AXL IS NOT HEARD FROM · THE SEAT IS HELD".into());
        }
        self.multi.target = "game.sin.home:16000".into();
        true
    }
}
