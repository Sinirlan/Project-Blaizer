//! REMASTER Multi page, the room, the drawing (#7 phase 5 part b): `lobby.html` (`roomHTML`) and `assets/multi.css` of
//! `reference_materials/ui-overhaul/multi-overhaul/`, 1:1 from their inline styles in design px: the banner where the
//! tab bar was (with the countdown), the slot cards, the players table with ping bars and ready ticks, the chat
//! card. The logic is `multi_room.rs`, the entry page `multi_draw.rs`.
//!
//! Added after the mockup (#638) from existing parts: the WEATHER card between the laps and RECORD RACE, its lead
//! icon the weather.
//!
//! Added after the mockup (#7 phase 6c) from existing parts: the amber warning mark after a name whose game data or physics
//! tuning differs, the AWAY chip, RECONNECTING in the banner and on the own row, the owner's remove-a-player requester
//! (K, drawn in `multi_draw.rs`).
//!
//! READY (#714): one label; ready, the card's highlight, title and tick turn light green, the green of the players'
//! colour bars, pulsing while the cursor is on it.
//!
//! Deviations from the mockup [design choice]: ENTER where the mockup has the return arrow and no arrows in the card
//! texts (the fonts have none); the CAR card carries the arrow triangles too (Left / Right change the car); the banner
//! does not know the lap of a race that is on (the server does not tell), it says RACE ON.

use super::multi::*;
use super::multi_draw::{cap, chip, note, panel, rect, AMBER, GREEN, NOTE};
use super::multi_room::*;
use super::pause_settings::{cap_body, check_box, check_box_in, line_h, wrap_text, CheckTint, PauseVal};
use super::personal::sel_rim;
use super::requester::wrap_runs;
use super::results::txt;
use super::table::tier_chip;
use super::weekly_draw::{cut, tier_chip_width, tier_col, tier_name};
use super::*;
use motor_net::proto::{Phase, RoomPlayer, WeatherPick, MAX_PLAYERS};

type R = (f32, f32, f32, f32);
/// A chat entry as drawn: its wrapped lines (text, bold), the colour of the name, a line of the room's own?
type Shown = (Vec<Vec<(String, bool)>>, u32, bool);

const BANNER: R = (62.0, 160.0, 1156.0, 52.0);
const PLAYERS: R = (352.0, 228.0, 520.0, 372.0);
const CHAT: R = (892.0, 228.0, 326.0, 372.0);
const CROWN: u32 = 0xffd27a;
/// `.slot.ready .check.on`: the green tick box (#714).
const READY_CHECK: CheckTint = (GREEN, 0xb4ffd0, 0x56d68c);

/// The eight cards fill the players' height (the mockup's five were 64 tall, 77 apart) [design choice, #412, #638].
const SLOT_H: f32 = 42.0;
/// A card's title and sub line: their size, and the baseline below the card's top.
const SLOT_TITLE: (f32, f32) = (18.0, 19.0);
const SLOT_SUB: (f32, f32) = (12.0, 34.5);

fn slot_rect(i: usize) -> R {
    let pitch = (PLAYERS.3 - SLOT_H) / (ROOM_ROWS - 1) as f32;
    (62.0, PLAYERS.1 + pitch * i as f32, 270.0, SLOT_H)
}

/// The frost rectangles the room adds to the hologram (the banner is in the page's list already).
pub(super) fn room_rects() -> Vec<R> {
    (0..ROOM_ROWS).map(slot_rect).chain([PLAYERS, CHAT]).collect()
}

pub(super) fn rgb(c: [u8; 3]) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

/// What a slot card shows left of its title.
enum Lead {
    Icon(char),
    Check(bool),
}

struct Slot {
    lead: Lead,
    title: String,
    sub: String,
    sel: bool,
    dim: bool,
    on: On,
    /// the triangles: (first, last) dims the one that has nowhere to go
    arrows: Option<(bool, bool)>,
}

/// A slot card's "on" state.
#[derive(Clone, Copy, PartialEq)]
enum On {
    No,
    /// RECORD RACE while on: the blue card
    Blue,
    /// READY while ready: the light green highlight, in the orange selection's place too (#714)
    Ready,
}

/// The status line's pieces, right to left (`roomStatus`).
enum Piece {
    Chip(String, bool),
    Cap(String, f32),
    Big(String),
}

impl Game {
    /// The room page: the banner, the slot cards, the players, the chat.
    pub(super) fn room_body(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let Some(v) = self.room_view() else { return };
        self.room_banner(b, d, &v);
        self.room_slots(b, d, &v, pulse);
        self.room_players(b, d, &v);
        self.room_chat(b, d, pulse);
    }

    /// A player's car name, upper case.
    pub(super) fn car_name_of(&self, id: u8) -> String {
        self.cars.iter().find(|c| c.id == u32::from(id)).map_or_else(|| format!("CAR {id}"), |c| c.name.to_uppercase())
    }

    // ------------------------------------------------------------ the banner

    fn room_banner(&self, b: &mut Batch, d: Glass, v: &RoomView) {
        let (x, y, w, h) = BANNER;
        let hot = v.left.is_some();
        let mut m = Mesh::default();
        let card = rect(d, BANNER);
        glass_card(&mut m, d, card, d.d(12.0), (0.13, 0.04), 0.36, (10.0, 26.0, 0.45), 0.35, None);
        if hot {
            let r = vec::rounded_rect(card.0, card.1, card.2, card.3, d.d(12.0));
            m.halo(&r, d.d(18.0), hex(G_ORANGE, 0.35));
            m.stroke(&r, true, d.w(1.0), Ends::Round, hex(G_ORANGE, 1.0), d.px);
        }
        if let Some(left) = v.left {
            // `.fill`: 3 px along the bottom edge, to the share of the delay that has passed
            let frac = (1.0 - left / READY_DELAY_S).clamp(0.0, 1.0);
            let bar = vec::rounded_rect(card.0 + d.d(4.0), card.1 + card.3 - d.d(3.0), ((card.2 - d.d(8.0)) * frac).max(d.d(2.0)), d.d(3.0), d.d(1.5));
            m.halo(&bar, d.d(10.0), hex(G_ORANGE, 0.9));
            m.fill(&bar, hex(G_ORANGE, 1.0), d.px);
        }
        b.mesh(&m);
        let mid = d.y(y + h * 0.5);
        let line = |b: &mut Batch, f: HudFont, px: f32, ls: f32, col: [f32; 4], s: &str, x: f32| {
            let lh = line_h(f, px);
            txt(b, d, f, px, ls, col, s, x, mid - d.d(lh * 0.5), Some(lh))
        };
        // left: the crown of the owner (the users icon otherwise), the name, the server
        let own = v.owner();
        Self::glass_icon(b, if own { ui_font::icon::CROWN } else { ui_font::icon::USERS }, d.x(x + 18.0), mid - d.d(11.0), d.d(22.0), hex(if own { CROWN } else { G_DIM }, 1.0));
        let nx = d.x(x + 18.0 + 22.0 + 12.0);
        let nw = line(b, HudFont::Glass, 21.0, 1.0, WHITE, &v.room.name.to_uppercase(), nx);
        let server = self.room_server();
        let server = if own { format!("{server} · YOUR ROOM") } else { server };
        line(b, HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0), &server, nx + nw + d.d(12.0));
        // right: the status
        let n = v.room.players.len();
        let ready = v.room.players.iter().filter(|p| p.ready).count();
        let pieces: Vec<Piece> = if v.stalled {
            vec![Piece::Chip("RECONNECTING".into(), false), Piece::Cap("THE SERVER DOES NOT ANSWER · YOUR PLACE IS HELD".into(), 11.0)]
        } else if v.room.phase != Phase::Lobby {
            vec![Piece::Chip("RACE ON".into(), false), Piece::Cap("YOU JOIN THE NEXT RACE · THE OTHERS COME BACK HERE".into(), 11.0)]
        } else if n < usize::from(v.room.min_players) {
            vec![Piece::Chip(format!("{n} OF {} PLAYERS", v.room.min_players), true), Piece::Cap(format!("THE RACE NEEDS {} PLAYERS · INVITE: {}", v.room.min_players, self.room_server()), 11.0)]
        } else if let Some(left) = v.left {
            vec![Piece::Cap(format!("ALL {n} READY · THE RACE LOADS IN"), 13.0), Piece::Big((left.ceil().max(0.0) as u32).to_string())]
        } else {
            let wait: Vec<String> = v.room.players.iter().filter(|p| !p.ready).map(|p| if p.id == v.me { "YOU".to_owned() } else { p.name.to_uppercase() }).collect();
            vec![Piece::Chip(format!("{ready} OF {n} READY"), true), Piece::Cap(format!("WAITING FOR {}", wait.join(", ")), 11.0)]
        };
        let cst = |px: f32, hot_text: bool| d.font(HudFont::GlassMed, px, 1.5, if hot_text { WHITE } else { hex(G_TEXT, 1.0) });
        let widths: Vec<f32> = pieces
            .iter()
            .map(|p| match p {
                Piece::Chip(t, _) => {
                    let st = d.font(HudFont::Glass, 11.0, 1.5, WHITE);
                    b.font_width(HudFont::Glass, t, &st) - st.tracking + d.d(18.0)
                }
                Piece::Cap(t, px) => {
                    let st = cst(*px, *px > 11.0);
                    b.font_width(HudFont::GlassMed, t, &st) - st.tracking
                }
                Piece::Big(t) => {
                    let st = d.font(HudFont::Glass, 30.0, 0.0, WHITE);
                    b.font_width(HudFont::Glass, t, &st)
                }
            })
            .collect();
        let mut at = d.x(x + w - 20.0) - widths.iter().sum::<f32>() - d.d(12.0) * (pieces.len() as f32 - 1.0);
        for (p, pw) in pieces.iter().zip(&widths) {
            match p {
                Piece::Chip(t, lobby) => {
                    chip(b, d, t, at, mid, *lobby);
                }
                Piece::Cap(t, px) => {
                    let st = cst(*px, *px > 11.0);
                    let lh = line_h(HudFont::GlassMed, *px);
                    b.font_text(HudFont::GlassMed, t, at, d.cap_top(HudFont::GlassMed, *px, mid - d.d(lh * 0.5), Some(lh)), &st);
                }
                Piece::Big(t) => {
                    line(b, HudFont::Glass, 30.0, 0.0, hex(G_ORANGE, 1.0), t, at);
                }
            }
            at += pw + d.d(12.0);
        }
    }

    /// The address friends type: the server of the page, or this PC's own for Host on this PC.
    fn room_server(&self) -> String {
        let m = &self.multi;
        if m.goal == Goal::Host {
            let port = self.settings.net_port;
            return format!("{}:{port}", m.lan.clone().unwrap_or_else(|| "THIS PC".to_owned())).to_uppercase();
        }
        let t = if m.target.is_empty() { self.settings.net_server.clone() } else { m.target.clone() };
        t.to_uppercase()
    }

    // ------------------------------------------------------------ the left column

    fn room_slots(&self, b: &mut Batch, d: Glass, v: &RoomView, pulse: f32) {
        let ui = &self.multi.room;
        let me = v.mine();
        let (ready, own, race) = (me.is_some_and(|p| p.ready), v.owner(), v.room.phase != Phase::Lobby);
        let sel = |i: usize| ui.sel == i && !ui.chat_focus && self.editing.is_none();
        let by = format!("SET BY {}", v.owner_name().to_uppercase());
        let laps = v.room.laps;
        let weather = v.room.weather;
        let weather_icon = match weather {
            WeatherPick::Dry => ui_font::icon::SUN,
            WeatherPick::Light => ui_font::icon::CLOUD_DRIZZLE,
            WeatherPick::Heavy => ui_font::icon::CLOUD_RAIN,
            WeatherPick::Random => ui_font::icon::SHUFFLE,
        };
        let car = me.map_or(1, |p| p.car);
        let rec = v.room.record.as_ref();
        let slots = [
            Slot {
                lead: Lead::Check(ready),
                title: "READY".into(),
                sub: if race { "AFTER THIS RACE" } else if ready { "ENTER UN-READY · CAR LOCKED" } else { "ENTER WHEN YOU ARE SET" }.into(),
                sel: sel(0),
                dim: race,
                on: if ready { On::Ready } else { On::No },
                arrows: None,
            },
            Slot {
                lead: Lead::Icon(ui_font::icon::CAR),
                title: self.car_name_of(car),
                sub: if ready { "LOCKED WHILE READY" } else { "ENTER FOR THE CAR SCREEN" }.into(),
                sel: sel(1),
                dim: ready,
                on: On::No,
                arrows: (!ready).then_some((false, false)),
            },
            Slot {
                lead: Lead::Icon(ui_font::icon::FLAG),
                title: self.track_name(v.room.track),
                sub: if own { "CHANGE · UN-READIES ALL".to_owned() } else { by.clone() },
                sel: sel(2),
                dim: !own,
                on: On::No,
                arrows: own.then_some((v.room.track <= 1, v.room.track >= motor_net::proto::TRACK_MAX)),
            },
            Slot {
                lead: Lead::Icon(ui_font::icon::TIMER),
                title: format!("{laps} LAP{}", if laps == 1 { "" } else { "S" }),
                sub: if own { "CHANGE · UN-READIES ALL".to_owned() } else { by.clone() },
                sel: sel(3),
                dim: !own,
                on: On::No,
                arrows: own.then_some((laps <= 1, laps >= motor_net::proto::LAPS_MAX)),
            },
            Slot {
                lead: Lead::Icon(weather_icon),
                title: weather.caps().into(),
                sub: if own { "CHANGE · UN-READIES ALL".to_owned() } else { by.clone() },
                sel: sel(ROW_WEATHER),
                dim: !own,
                on: On::No,
                arrows: own.then_some((weather == WeatherPick::Dry, weather == WeatherPick::Random)),
            },
            Slot {
                lead: Lead::Check(rec.is_some()),
                title: "RECORD RACE".into(),
                sub: match rec {
                    _ if !v.records => "THIS SERVER DOES NOT RECORD".to_owned(),
                    Some(n) if !n.is_empty() => format!("ON · {}", n.to_uppercase()),
                    Some(_) => "ON · EVERYBODY CAN SAVE IT".to_owned(),
                    None if own => "OFF · CHANGE · UN-READIES ALL".to_owned(),
                    None => "OFF · SET BY OWNER".to_owned(),
                },
                sel: sel(ROW_RECORD),
                dim: !own || !v.records,
                on: if rec.is_some() { On::Blue } else { On::No },
                arrows: None,
            },
            Slot {
                lead: Lead::Check(v.room.extra_cars),
                title: if v.room.extra_cars { "EXTRA CARS ALLOWED" } else { "EXTRA CARS OFF" }.into(),
                // #787: allowed, but a game in the room lacks some of them
                sub: if v.room.extra_cars && (11..=motor_net::proto::CAR_MAX).any(|c| !v.room.can_pick(c)) {
                    "SOME NOT IN EVERYBODY'S GAME".to_owned()
                } else if own {
                    "CHANGE · UN-READIES ALL".to_owned()
                } else {
                    by
                },
                sel: sel(ROW_EXTRAS),
                dim: !own,
                on: On::No,
                arrows: None,
            },
            Slot {
                lead: Lead::Icon(ui_font::icon::LOG_OUT),
                title: "LEAVE ROOM".into(),
                sub: if own { "THE ROOM GETS A NEW OWNER" } else { "BACK TO THE SESSION LIST" }.into(),
                sel: sel(ROW_LEAVE),
                dim: false,
                on: On::No,
                arrows: None,
            },
        ];
        for (i, s) in slots.iter().enumerate() {
            self.room_slot(b, d, slot_rect(i), s, pulse);
            // REMASTER (#557): READY, the car screen and LEAVE act on a click; the track, the laps and the weather are
            // selected and stepped by their triangles
            let act = if matches!(i, 0 | 1 | ROW_RECORD | ROW_EXTRAS | ROW_LEAVE) { menu_hits::RowAct::Enter } else { menu_hits::RowAct::Select };
            menu_hits::hit(menu_hits::MenuAct::Row { i, act }, menu_hits::design(d, slot_rect(i)));
            if s.arrows.is_some() {
                let (x, y, w, _) = slot_rect(i);
                let right = x + w - 14.0;
                for (key, at) in [(KeyCode::ArrowLeft, right - 26.0), (KeyCode::ArrowRight, right - 9.0)] {
                    menu_hits::hit(menu_hits::MenuAct::Row { i, act: menu_hits::RowAct::Key(key) }, menu_hits::design(d, (at - 6.0, y, 21.0, SLOT_H)));
                }
            }
        }
    }

    /// `.slot`: the card, its lead, title and line, the triangles at the right end.
    fn room_slot(&self, b: &mut Batch, d: Glass, r: R, s: &Slot, pulse: f32) {
        let a = if s.dim { 0.4 } else { 1.0 };
        let (x, y, w, h) = r;
        let card = rect(d, r);
        // the lead sits on the card's middle, the arrows on the title's capitals
        let (title_base, sub_base) = (d.y(y + SLOT_TITLE.1), d.y(y + SLOT_SUB.1));
        let mut m = Mesh::default();
        glass_card(&mut m, d, card, d.d(12.0), (0.13 * a, 0.04 * a), 0.36 * a, (10.0, 26.0, 0.45 * a), 0.35 * a, None);
        let body = vec::rounded_rect(card.0, card.1, card.2, card.3, d.d(12.0));
        // the card's own light from the top to the bottom edge
        let fade = |q: [f32; 2], top: f32, bottom: f32| top + (bottom - top) * ((q[1] - card.1) / card.3).clamp(0.0, 1.0);
        match s.on {
            On::No => {}
            On::Blue => {
                // `.slot.go`: the blue "on" card
                m.halo(&body, d.d(16.0), hex(0x50aaff, 0.3));
                m.fill_with(&body, &|q| [143.0 / 255.0, 208.0 / 255.0, 1.0, fade(q, 0.22, 0.06)], d.px);
                m.stroke(&body, true, d.w(1.0), Ends::Round, hex(0x8fd0ff, 0.8), d.px);
            }
            On::Ready => {
                // `.slot.ready`: a steady glow; with the cursor on the card it is wider, brighter and pulses
                let (spread, glow) = if s.sel { (16.0 + 4.0 * pulse, 0.55 + 0.25 * pulse) } else { (12.0, 0.35) };
                m.halo(&body, d.d(spread), hex(GREEN, glow * a));
                m.fill_with(&body, &|q| {
                    let [r, g, b, _] = hex(GREEN, 1.0);
                    [r, g, b, fade(q, 0.18, 0.05) * a]
                }, d.px);
                m.stroke(&body, true, d.w(1.0), Ends::Round, hex(GREEN, a), d.px);
            }
        }
        if s.sel && s.on != On::Ready {
            sel_rim(&mut m, d, card, pulse, a);
        }
        let accent = if s.on == On::Blue { G_S1 } else if s.sel { G_ORANGE } else { G_DIM };
        if let Lead::Check(lit) = s.lead {
            let (at, size) = ((d.x(x + 18.0), d.y(y + (h - 22.0) * 0.5)), (22.0, 6.0));
            if s.on == On::Ready {
                check_box_in(&mut m, d, at, size, Some(READY_CHECK), a);
            } else {
                check_box(&mut m, d, at, size, lit, a);
            }
        }
        if let Some(ends) = s.arrows {
            let mid = (d.cap_above(HudFont::Glass, SLOT_TITLE.0, title_base) + title_base) * 0.5;
            let right = d.x(x + w - 14.0);
            Self::glass_tri(&mut m, d, right - d.d(9.0 + 8.0 + 9.0), mid, true, s.sel, a, ends.0);
            Self::glass_tri(&mut m, d, right - d.d(9.0), mid, false, s.sel, a, ends.1);
        }
        b.mesh(&m);
        if let Lead::Icon(c) = s.lead {
            Self::glass_icon(b, c, d.x(x + 17.0), d.y(y + (h - 24.0) * 0.5), d.d(24.0), hex(accent, a));
        }
        let title = match s.on {
            On::Ready => GREEN,
            On::Blue => 0xffffff,
            On::No if s.sel => G_ORANGE,
            On::No => G_TEXT,
        };
        let arrows = if s.arrows.is_some() { 9.0 + 8.0 + 9.0 + 8.0 } else { 0.0 };
        let st = d.font(HudFont::Glass, SLOT_TITLE.0, 1.0, hex(title, a));
        let tw = d.d(w - 56.0 - 12.0 - arrows);
        let name = fit_to(b, HudFont::Glass, &st, &s.title, tw);
        b.font_text(HudFont::Glass, &name, d.x(x + 56.0), d.cap_above(HudFont::Glass, SLOT_TITLE.0, title_base), &st);
        let st = d.font(HudFont::GlassMed, SLOT_SUB.0, 0.5, hex(G_DIM, a));
        let sub = fit_to(b, HudFont::GlassMed, &st, &s.sub, d.d(w - 56.0 - 12.0));
        b.font_text(HudFont::GlassMed, &sub, d.x(x + 56.0), d.cap_above(HudFont::GlassMed, SLOT_SUB.0, sub_base), &st);
    }

    // ------------------------------------------------------------ the players

    fn room_players(&self, b: &mut Batch, d: Glass, v: &RoomView) {
        let (px, py, _, _) = PLAYERS;
        panel(b, d, PLAYERS, 0.36);
        for (name, x) in [("#", 12.0), ("DRIVER", 44.0), ("CAR", 244.0), ("PING", 362.0), ("READY", 450.0)] {
            txt(b, d, HudFont::GlassMed, 11.0, 1.5, hex(G_DIM, 1.0), name, d.x(px + x + 10.0), d.y(py + 14.0), None);
        }
        let race = v.room.phase != Phase::Lobby;
        for i in 0..MAX_PLAYERS {
            let y = py + 34.0 + 38.0 * i as f32;
            let p = v.room.players.get(i);
            let prev_you = i > 0 && v.room.players.get(i - 1).is_some_and(|q| q.id == v.me);
            self.room_row(b, d, (px + 10.0, y), i, p, v, (race, prev_you));
        }
        // the foot: the count, the minimum, the crown's key
        let (fx, fy) = (d.x(px + 22.0), d.y(py + 344.0));
        let w = note(b, d, &format!("{}/{MAX_PLAYERS} · MIN. {} TO START · ", v.room.players.len(), v.room.min_players), fx, fy);
        Self::glass_icon(b, ui_font::icon::CROWN, fx + w, fy - d.d(0.5), d.d(12.0), hex(CROWN, 1.0));
        note(b, d, " OWNER", fx + w + d.d(12.0), fy);
    }

    /// `.tr`: one place of the table, 500 x 36 at (x, y) design px.
    #[allow(clippy::too_many_arguments)]
    fn room_row(&self, b: &mut Batch, d: Glass, (x, y): (f32, f32), i: usize, p: Option<&RoomPlayer>, v: &RoomView, (race, prev_you): (bool, bool)) {
        let (rx, ry, rw, rh) = (d.x(x), d.y(y), d.d(500.0), d.d(36.0));
        let mid = ry + rh * 0.5;
        let you = p.is_some_and(|p| p.id == v.me);
        let mut m = Mesh::default();
        if you {
            let r = vec::rounded_rect(rx, ry, rw, rh, d.d(9.0));
            m.halo(&r, d.d(14.0), hex(0x50aaff, 0.18));
            m.fill(&r, hex(0x8fd0ff, 0.10), d.px);
            m.stroke(&r, true, d.w(1.0), Ends::Round, hex(0x8fd0ff, 0.5), d.px);
        } else if i > 0 && !prev_you {
            m.stroke(&[[rx + d.d(8.0), ry - d.d(2.0)], [rx + rw - d.d(8.0), ry - d.d(2.0)]], false, d.w(1.0), Ends::Butt, hex(G_LINE, 0.08), d.px);
        }
        b.mesh(&m);
        let at = |left: f32| rx + d.d(1.0 + left);
        let open_col = [191.0 / 255.0, 227.0 / 255.0, 243.0 / 255.0, 0.32];
        let line = |b: &mut Batch, f: HudFont, px: f32, ls: f32, col: [f32; 4], s: &str, x: f32| {
            let lh = line_h(f, px);
            txt(b, d, f, px, ls, col, s, x, mid - d.d(lh * 0.5), Some(lh))
        };
        let Some(p) = p else {
            line(b, HudFont::Glass, 17.0, 0.5, open_col, &(i + 1).to_string(), at(12.0));
            line(b, HudFont::Glass, 14.0, 1.5, open_col, "OPEN", at(44.0));
            return;
        };
        line(b, HudFont::Glass, 17.0, 0.5, WHITE, &(i + 1).to_string(), at(12.0));
        // the colour bar, the name, the crown, the YOU tag
        let colour = rgb(p.colour);
        let bar = vec::rounded_rect(at(36.0), mid - d.d(10.0), d.d(4.0), d.d(20.0), d.d(2.0));
        let mut m = Mesh::default();
        m.halo(&bar, d.d(6.0), hex(colour, 0.7));
        m.fill(&bar, hex(colour, 1.0), d.px);
        b.mesh(&m);
        let mut nx = at(36.0 + 4.0 + 8.0);
        // #578: the reputation tier's chip after the name (and the crown); a long name gives way to what follows it, up to the car's column
        let tier = tier_name(p.tier);
        let tier_w = tier_chip_width(b, d, &tier) + d.d(8.0);
        let owner = p.id == v.room.owner;
        let after = tier_w + if owner { d.d(6.0 + 15.0) } else { 0.0 } + if you { d.d(8.0 + 26.0 + 8.0) } else { 0.0 } + if p.flags & (RoomPlayer::DATA | RoomPlayer::TUNE) != 0 { d.d(6.0 + 15.0) } else { 0.0 };
        let st = d.font(HudFont::Glass, 17.0, 0.5, WHITE);
        let name = cut(b, &st, &p.name.to_uppercase(), (at(234.0) - d.d(8.0) - after - nx).max(d.d(40.0)));
        nx += line(b, HudFont::Glass, 17.0, 0.5, if you { WHITE } else { hex(G_TEXT, 1.0) }, &name, nx);
        if owner {
            Self::glass_icon(b, ui_font::icon::CROWN, nx + d.d(6.0), mid - d.d(7.5), d.d(15.0), hex(CROWN, 1.0));
            nx += d.d(6.0 + 15.0);
        }
        nx += tier_chip(b, d, &tier, nx + d.d(8.0), mid, tier_col(p.tier)) + d.d(8.0);
        if you {
            nx += line(b, HudFont::Glass, 10.0, 1.5, hex(G_S1, 1.0), "YOU", nx + d.d(8.0)) + d.d(8.0);
        }
        // the warning mark: this player's game data or physics tuning is not the creator's (the chat says which)
        if p.flags & (RoomPlayer::DATA | RoomPlayer::TUNE) != 0 {
            Self::glass_icon(b, ui_font::icon::ALERT, nx + d.d(6.0), mid - d.d(7.5), d.d(15.0), hex(AMBER, 1.0));
        }
        line(b, HudFont::GlassMed, 14.0, 1.0, hex(G_DIM, 1.0), &self.car_name_of(p.car), at(234.0));
        // the ping: four bars, then the number (not for the own row while its connection is silent)
        if !(you && v.stalled) {
            let mut m = Mesh::default();
            super::multi_servers_draw::ping_bars(&mut m, d, at(352.0), mid, u32::from(p.ping));
            b.mesh(&m);
            line(b, HudFont::GlassMed, 14.0, 0.5, hex(G_TEXT, 1.0), &if p.ping == 0 { "--".to_owned() } else { p.ping.to_string() }, at(352.0 + 18.0 + 8.0));
        }
        // ready: the tick, or what a race that is on makes of the player; a silent connection comes first
        if you && v.stalled {
            // the room is the last one heard: the own row says what the player's game is doing
            let st = d.font(HudFont::Glass, 11.0, 1.5, WHITE);
            let w = b.font_width(HudFont::Glass, "RECONNECTING", &st) - st.tracking + d.d(18.0);
            chip(b, d, "RECONNECTING", rx + rw - w - d.d(4.0), mid, false);
        } else if p.away() {
            chip(b, d, "AWAY", at(452.0), mid, false);
        } else if race {
            chip(b, d, if p.racing { "RACING" } else { "WAITS" }, at(452.0), mid, !p.racing);
        } else {
            let mut m = Mesh::default();
            check_box(&mut m, d, (at(452.0), mid - d.d(9.0)), (18.0, 5.0), p.ready, 1.0);
            b.mesh(&m);
        }
    }

    // ------------------------------------------------------------ the chat

    pub(super) fn room_chat(&self, b: &mut Batch, d: Glass, pulse: f32) {
        let ui = &self.multi.room;
        let (cx, cy, _, _) = CHAT;
        let on = ui.chat_focus && self.editing.is_none();
        // REMASTER (#557): a click on the chat starts typing (the field is the card's)
        menu_hits::hit(menu_hits::MenuAct::Row { i: menu_hits::BASE, act: menu_hits::RowAct::Enter }, menu_hits::design(d, CHAT));
        panel(b, d, CHAT, 0.36);
        if on {
            let mut m = Mesh::default();
            sel_rim(&mut m, d, rect(d, CHAT), pulse, 1.0);
            b.mesh(&m);
        }
        cap(b, d, "CHAT", d.x(cx + 18.0), d.y(cy + 14.0), hex(if ui.chat_focus { G_ORANGE } else { G_DIM }, 1.0));
        // the keys: T types, 0-9 send the chat keys
        let kcap = |b: &mut Batch, text: &str, w: f32, right: f32| {
            let r = (right - d.d(w), d.y(cy + 10.0), d.d(w), d.d(18.0));
            let mut m = Mesh::default();
            cap_body(&mut m, d, r, false, 1.0);
            b.mesh(&m);
            let st = d.font(HudFont::Glass, 10.0, 0.5, hex(0xe8f6ff, 1.0));
            let tw = b.font_width(HudFont::Glass, text, &st) - st.tracking;
            b.font_text(HudFont::Glass, text, r.0 + (r.2 - tw) * 0.5, d.cap_top(HudFont::Glass, 10.0, r.1, Some(18.0)), &st);
            r.0
        };
        let nst = d.font(HudFont::GlassMed, 11.0, 1.0, NOTE);
        let mut right = d.x(cx + 326.0 - 16.0);
        for (i, (key, kw, word)) in [("0-9", 30.0, "QUICK"), ("T", 20.0, "TYPE")].into_iter().enumerate() {
            let ww = b.font_width(HudFont::GlassMed, word, &nst) - nst.tracking;
            let left = right - ww;
            b.font_text(HudFont::GlassMed, word, left, d.cap_top(HudFont::GlassMed, 11.0, d.y(cy + 10.0), Some(18.0)), &nst);
            right = kcap(b, key, kw, left - d.d(6.0)) - if i == 0 { d.d(12.0) } else { 0.0 };
        }
        self.chat_lines(b, d);
        let field = PauseVal::Text { hint: None, value: ui.text.clone(), max: motor_net::proto::CHAT_CHARS, edit: self.edit_at(self.osk.is_none() && self.typing(E_CHAT), E_CHAT, &ui.text) };
        self.pause_control(b, d, &field, (d.x(cx + 16.0), d.x(cx + 16.0 + 294.0)), d.y(cy + 328.0 + 13.0), false, 1.0);
    }

    /// `.chat`: the last lines in a 290 x 280 box, the newest at the bottom, 6 px between lines.
    fn chat_lines(&self, b: &mut Batch, d: Glass) {
        let (cx, cy, _, _) = CHAT;
        let (box_x, box_y, box_w, box_h) = (cx + 18.0, cy + 36.0, 290.0, 280.0);
        let st = d.font(HudFont::GlassMed, 15.0, 0.3, WHITE);
        let bold = d.font(HudFont::Glass, 15.0, 0.5, WHITE);
        let sys = d.font(HudFont::GlassMed, 13.0, 1.0, hex(G_DIM, 1.0));
        // from the newest back until the box is full: (lines, colour of the name, system?)
        let mut shown: Vec<Shown> = Vec::new();
        let mut used = 0.0;
        for l in self.multi.room.chat.iter().rev() {
            let (lines, colour, is_sys) = match &l.from {
                None => (wrap_text(b, HudFont::GlassMed, &sys, &l.text.to_uppercase(), d.d(box_w - 12.0)).into_iter().map(|s| vec![(s, false)]).collect::<Vec<_>>(), 0, true),
                Some((name, colour)) => (wrap_runs(b, (&st, &bold), &[(format!("{}:", name.to_uppercase()), true), (format!(" {}", l.text), false)], d.d(box_w)), rgb(*colour), false),
            };
            let h = 19.0 * lines.len() as f32 + if shown.is_empty() { 0.0 } else { 6.0 };
            if used + h > box_h && !shown.is_empty() {
                break;
            }
            used += h;
            shown.push((lines, colour, is_sys));
        }
        let mut y = box_y + box_h - used.min(box_h);
        for (lines, colour, is_sys) in shown.iter().rev() {
            for (li, line) in lines.iter().enumerate() {
                let mut lx = d.x(box_x);
                if *is_sys {
                    // `.cl.sys::before`: the orange chevron (a vector: the font has no U+203A), then the dim text; the
                    // first line of an entry only
                    let text = line[0].0.as_str();
                    let mut m = Mesh::default();
                    if li == 0 {
                        let (cx0, cy0) = (lx + d.d(1.0), d.y(y + 9.5));
                        m.stroke(&[[cx0, cy0 - d.d(3.5)], [cx0 + d.d(3.5), cy0], [cx0, cy0 + d.d(3.5)]], false, d.w(1.4), Ends::Round, hex(G_ORANGE, 1.0), d.px);
                    }
                    b.mesh(&m);
                    lx += d.d(12.0);
                    b.font_text(HudFont::GlassMed, text, lx, d.cap_top(HudFont::GlassMed, 13.0, d.y(y), Some(19.0)), &sys);
                } else {
                    for (s, strong) in line {
                        let (f, base) = if *strong { (HudFont::Glass, &bold) } else { (HudFont::GlassMed, &st) };
                        let sty = if *strong { FontStyle { color: hex(*colour, 1.0), ..*base } } else { *base };
                        lx += b.font_text(f, s, lx, d.cap_top(f, 15.0, d.y(y), Some(19.0)), &sty);
                    }
                }
                y += 19.0;
            }
            y += 6.0;
        }
    }

    // ------------------------------------------------------------ the hints

    /// The hints under the room.
    pub(super) fn room_hints(&self) -> Vec<(&'static [usize], &'static str)> {
        let kb = self.controls.last == Device::Keyboard;
        let mut h: Vec<(&'static [usize], &'static str)> = Vec::new();
        if self.multi.room.chat_focus {
            h.extend([(&[2][..], "TYPE"), (&[0][..], "BACK")]);
        } else {
            h.extend([(&[9, 10][..], "MOVE"), (&[2][..], "SELECT")]);
            if kb {
                h.push((&[KIND_T], "CHAT"));
            }
        }
        if kb {
            h.push((&[KIND_0, KIND_9], "QUICK"));
            // the owner takes a player out (the keyboard's K; a pad has no key for it)
            if self.room_view().is_some_and(|v| v.owner() && !v.others().is_empty()) {
                h.push((&[KIND_K], "REMOVE"));
            }
        }
        h.push((&[3], "LEAVE"));
        h
    }
}

/// The hint kinds of the room's key caps: T, 0 and 9 (`glyph_for`).
pub(super) const KIND_T: usize = 20;
pub(super) const KIND_0: usize = 21;
pub(super) const KIND_9: usize = 22;
/// K, the owner's remove-a-player key.
pub(super) const KIND_K: usize = 23;

/// `text` cut with an ellipsis to fit `room` canvas px.
fn fit_to(b: &Batch, f: HudFont, st: &FontStyle, text: &str, room: f32) -> String {
    if b.font_width(f, text, st) <= room {
        return text.to_owned();
    }
    let mut s = text.to_owned();
    while !s.is_empty() && b.font_width(f, &format!("{s}…"), st) > room {
        s.pop();
    }
    format!("{s}…")
}
