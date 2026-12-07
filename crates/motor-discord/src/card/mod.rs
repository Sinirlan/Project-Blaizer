//! The picture cards of the poster (#784 phase 4, our design): a week roll, a new leader and a climb drawn as the game's
//! Remaster Glass screens (`--shot multi --multi-state weekly-card --remaster`, `--shot personal --remaster`), 1200x675,
//! with the art pack's car and track map (`art.rs`). Only what the feed line says is drawn: on blind Sunday the server
//! leaves hidden times out of it, so a card cannot show them either.

pub mod art;
pub mod canvas;
pub mod text;

use std::path::Path;

use serde_json::Value;
use tiny_skia::Pixmap;

use crate::config::Kind;
use crate::post::{time, Event};
use art::Art;
use canvas::*;
use text::{Face, Style};

const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
const WEEKDAYS: [&str; 7] = ["THU", "FRI", "SAT", "SUN", "MON", "TUE", "WED"];

/// The left margin of the game's screens (62 design px).
const L: f32 = 62.0 * K;
/// The right edge of the cards (1218 design px).
const R: f32 = 1218.0 * K;
/// The top of the cards under the title.
const TOP: f32 = 150.0;

/// A drawn card: the PNG, and what the log should hear (missing art).
pub struct Card {
    pub png: Vec<u8>,
    pub notes: Vec<String>,
}

/// The kinds that can be a card.
pub fn can_draw(kind: Kind) -> bool {
    matches!(kind, Kind::Weekly | Kind::Leader | Kind::Places)
}

/// The card of `e` posted as `kind`, with the art of `art_dir`. An error is a feed line without what the card needs
/// (the text post says the same).
pub fn render(e: &Event, kind: Kind, art_dir: Option<&Path>) -> Result<Card, String> {
    let art = Art::load(art_dir, e.opt("car"), e.opt("track"));
    let week = Week::of(e)?;
    let mut c = Canvas::new();
    c.ground();
    if let Some(car) = &art.car {
        c.backdrop(car, 760.0, 380.0, 1250.0);
    }
    c.overlays();
    c.furniture(&format!("MULTIPLAYER // WEEKLY CHALLENGE // {}", e.text("week")?));
    c.freeze_frost();
    plate(&mut c, &week);
    match kind {
        Kind::Weekly => weekly(&mut c, e, &week, &art)?,
        Kind::Leader | Kind::Places => lap(&mut c, e, kind, &week, &art)?,
        _ => return Err(format!("{} is not drawn as a card", kind.word())),
    }
    Ok(Card { png: c.png()?, notes: art.notes })
}

/// The week fields every card names.
struct Week {
    /// `2026`
    year: String,
    /// `49`
    num: String,
    track: String,
    car: String,
}

impl Week {
    fn of(e: &Event) -> Result<Week, String> {
        let w = e.text("week")?;
        let (year, num) = w.split_once("-W").unwrap_or(("", w));
        Ok(Week { year: year.to_owned(), num: num.trim_start_matches('0').to_owned(), track: e.text("track_name")?.to_uppercase(), car: e.text("car_name")?.to_uppercase() })
    }
}

/// The screen title (Motorhead, 74 design px, smaller when wider than 410), its code line and the orange rule.
fn title(c: &mut Canvas, word: &str, code: &str) {
    let mut st = Style::new(Face::Title, 74.0 * K, 0.0).skew(14.0);
    let w = st.width(word) + st.cap() * 0.25;
    if w > 410.0 * K {
        st.px *= 410.0 * K / w;
    }
    c.title(&st, word, L, 36.0 * K + (74.0 * K - st.px) * 0.4);
    let code_st = Style::new(Face::Bold, 26.0, 1.5);
    c.text(&code_st, &code_st.fit(code, 560.0), 127.0 * K, 98.0 * K, Align::Left, hex(G_ORANGE_TEXT, 1.0));
    c.fade_line(L, 128.0 * K, 380.0 * K, G_ORANGE);
}

/// The plate in the top right corner (MM `glass_plate`): the screen, a barcode, the brand.
fn plate(c: &mut Canvas, week: &Week) {
    let (x, y, w, h) = (1021.0 * K, 22.0 * K, 234.0 * K, 119.0 * K);
    c.glass(x, y, w, h, false);
    let ink = hex(PLATE, 1.0);
    c.fill(&rrect(x + 4.0 * K, y + 4.0 * K, 120.0 * K, 52.0 * K, 8.0 * K), hex(WHITE, 0.07));
    c.text(&Style::new(Face::Bold, 30.0 * K, 1.0), "WEEKLY", x + 12.0 * K, y + 12.0 * K, Align::Left, ink);
    c.text(&Style::new(Face::Semi, 16.0 * K, 1.0), &format!("{}-W{}", week.year, week.num), x + 12.0 * K, y + 40.0 * K, Align::Left, ink);
    let mut bx = x + w - 12.0 * K - 76.0 * K;
    while bx < x + w - 12.0 * K {
        c.fill(&rrect(bx, y + 6.0 * K, 2.0 * K, 50.0 * K, 0.0), ink);
        bx += 4.0 * K;
    }
    c.text(&Style::new(Face::Bold, 10.0 * K, 1.0), "MOTORHEAD.", x + w - 12.0 * K, y + 62.0 * K, Align::Right, ink);
    c.text(&Style::new(Face::Bold, 14.0 * K, 2.0), "TUNNELVISION", x + w * 0.5, y + 72.0 * K, Align::Centre, ink);
    c.text(&Style::new(Face::Brand, 15.0 * K, 0.0).skew(14.0), "MOTORHEAD", x + 14.0 * K, y + 93.0 * K, Align::Left, hex(0x9aa4b2, 1.0));
    c.fill(&ellipse(x + w - 17.0 * K, y + h - 16.0 * K, 7.0 * K, 7.0 * K), hex(0xdfe5ec, 1.0));
}

/// The car with the elliptical floor shadow of the Personal screen's preview, fitted into (x, y, w, h).
fn car(c: &mut Canvas, img: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
    let k = (w / img.width() as f32).min(h / img.height() as f32);
    let (iw, ih) = (img.width() as f32 * k, img.height() as f32 * k);
    let (cx, bottom) = (x + w * 0.5, y + (h + ih) * 0.5);
    c.soft(&ellipse(cx, bottom - ih * 0.1, iw * 0.46, ih * 0.1), 10.0, 0.0, 0.0, hex(0, 0.55));
    c.image(img, x, y, w, h, 1.0);
}

/// A caption over a value: the weekly card's blocks (`cap` and `.val-s`, larger so they read at Discord's size).
fn block(c: &mut Canvas, x: f32, y: f32, cap: &str, value: &str, col: u32, max: f32) {
    c.text(&Style::new(Face::Semi, 17.0, 2.0), cap, x, y, Align::Left, hex(G_DIM, 1.0));
    let st = Style::new(Face::Bold, 34.0, 0.5);
    c.text(&st, &st.fit(value, max), x, y + 30.0, Align::Left, hex(col, 1.0));
}

/// `SUN 13 DEC · 00:00 UTC`
pub fn utc(ms: u64) -> String {
    let secs = ms / 1000;
    let days = secs / 86_400;
    let (h, m) = (secs % 86_400 / 3600, secs % 3600 / 60);
    // days to the civil date (H. Hinnant's algorithm), 1970-01-01 a Thursday
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{} {d} {} \u{b7} {h:02}:{m:02} UTC", WEEKDAYS[(days % 7) as usize], MONTHS[(month - 1) as usize])
}

fn weekly(c: &mut Canvas, e: &Event, week: &Week, art: &Art) -> Result<(), String> {
    title(c, "weekly", &format!("{} \u{b7} WEEK {}", week.year, week.num));
    let weather = match e.text("weather")? {
        "dry" => "DRY",
        "light" => "LIGHT RAIN",
        "heavy" => "HEAVY RAIN",
        w => return Err(format!("unknown weather \"{w}\"")),
    };
    // the map in a glass card on the left
    let (mx, my, ms) = (L, TOP, 382.0);
    c.glass(mx, my, ms, ms, true);
    if let Some(map) = &art.map {
        c.image(map, mx + 8.0, my + 8.0, ms - 16.0, ms - 16.0, 1.0);
    }
    // the stage: track, car
    let sx = mx + ms + 34.0;
    let big = Style::new(Face::Bold, 66.0, 1.0);
    c.text(&big, &big.fit(&week.track, R - sx), sx, TOP + 10.0, Align::Left, hex(WHITE, 1.0));
    let sub = Style::new(Face::Bold, 30.0, 1.5);
    c.text(&sub, &sub.fit(&week.car, R - sx), sx, TOP + 74.0, Align::Left, hex(G_ORANGE_TEXT, 1.0));
    if let Some(img) = &art.car {
        car(c, img, sx - 10.0, TOP + 112.0, R - sx + 10.0, 270.0);
    }
    // the strip of facts
    let (y, h) = (TOP + ms + 18.0, 92.0);
    c.glass(L, y, R - L, h, true);
    let x0 = L + 26.0;
    block(c, x0, y + 18.0, "WEATHER", weather, WHITE, 220.0);
    block(c, x0 + 240.0, y + 18.0, "ATTEMPTS", &format!("{} A DAY", e.num("attempts")?), WHITE, 200.0);
    block(c, x0 + 460.0, y + 18.0, "WEEK ENDS", &utc(e.num("ends_ms")?), WHITE, 380.0);
    if e.flag("blind") == Some(true) {
        block(c, x0 + 860.0, y + 18.0, "LAST 24 HOURS", "BLIND", G_ORANGE, 190.0);
    }
    Ok(())
}

/// `+0.276` / `-0.310`
fn gap(ms: u64, than: u64) -> String {
    let d = ms.abs_diff(than);
    format!("{}{}.{:03}", if ms < than { "-" } else { "+" }, d / 1000, d % 1000)
}

/// A new leader or a climb: the driver's card on the left, the week's top 10 on the right.
fn lap(c: &mut Canvas, e: &Event, kind: Kind, week: &Week, art: &Art) -> Result<(), String> {
    let (name, ms, to) = (e.text("name")?, e.num("ms")?, e.num("to")?);
    let from = e.opt("from");
    let word = if kind == Kind::Leader { "leader" } else { "climb" };
    title(c, word, &format!("WEEK {} \u{b7} {} \u{b7} {}", week.num, week.track, week.car));

    // the driver
    let (x, y, w, h) = (L, TOP, 620.0, 675.0 - 34.0 - TOP);
    c.glass(x, y, w, h, true);
    let pad = 26.0;
    let cap = Style::new(Face::Semi, 18.0, 2.5);
    let held = from == Some(1);
    let what = match (kind, held) {
        (Kind::Leader, true) => "FASTEST LAP",
        (Kind::Leader, false) => "NEW LEADER",
        _ => "POSITION CHANGE",
    };
    c.text(&cap, what, x + pad, y + 22.0, Align::Left, hex(G_ORANGE, 1.0));
    if e.flag("official") == Some(false) {
        c.chip(&Style::new(Face::Bold, 16.0, 1.5), "UNOFFICIAL", x + w - pad, y + 16.0, 28.0, BAD, Align::Right);
    }
    c.dashes(x + pad, y + 54.0, w - 2.0 * pad, hex(G_LINE, 0.45));
    let mut ty = y + 72.0;
    if kind == Kind::Places {
        // P4 ▲ FROM P7
        let pst = Style::new(Face::Bold, 64.0, 1.0);
        let pw = c.text(&pst, &format!("P{to}"), x + pad, ty, Align::Left, hex(WHITE, 1.0));
        let tx = x + pad + pw + 18.0;
        let tri = tri_up(tx + 12.0, ty + pst.cap() * 0.5, 13.0);
        c.fill(&tri, hex(GREEN, 1.0));
        let note = from.map_or_else(|| "ENTERS THE TOP".to_owned(), |f| format!("FROM P{f}"));
        c.text(&Style::new(Face::Bold, 28.0, 1.5), &note, tx + 34.0, ty + pst.cap() - Style::new(Face::Bold, 28.0, 1.5).cap(), Align::Left, hex(G_TEXT, 1.0));
        ty += pst.cap() + 24.0;
        let nst = Style::new(Face::Bold, 44.0, 1.0);
        c.text(&nst, &nst.fit(&name.to_uppercase(), w - 2.0 * pad), x + pad, ty, Align::Left, hex(WHITE, 1.0));
        ty += nst.cap() + 26.0;
    } else {
        let nst = Style::new(Face::Bold, 56.0, 1.0);
        c.text(&nst, &nst.fit(&name.to_uppercase(), w - 2.0 * pad), x + pad, ty, Align::Left, hex(WHITE, 1.0));
        ty += nst.cap() + 26.0;
    }
    // the lap and its gap
    let tst = Style::new(Face::Bold, if kind == Kind::Leader { 84.0 } else { 56.0 }, 1.0);
    let tw = c.text(&tst, &time(ms), x + pad, ty, Align::Left, hex(WHITE, 1.0));
    let chip = Style::new(Face::Bold, 24.0, 1.0);
    let ch = 38.0;
    let cy = ty + (tst.cap() - ch) * 0.5;
    let gx = x + pad + tw + 20.0;
    if kind == Kind::Leader {
        let than = if held { e.opt("prev_ms") } else { e.opt("leader_ms") };
        match than {
            Some(t) if ms < t => {
                c.chip(&chip, &format!("{} S", gap(ms, t)), gx, cy, ch, GREEN, Align::Left);
            }
            _ if e.opt("drivers") == Some(1) => {
                c.chip(&chip, "FIRST TIME", gx, cy, ch, G_S1, Align::Left);
            }
            _ => {}
        }
    } else if let Some(l) = e.opt("leader_ms") {
        let gw = c.chip(&chip, &format!("{} S", gap(ms, l)), gx, cy, ch, G_DIM, Align::Left);
        c.text(&Style::new(Face::Semi, 18.0, 2.0), "TO THE LEADER", gx + gw + 12.0, cy + (ch - Style::new(Face::Semi, 18.0, 2.0).cap()) * 0.5, Align::Left, hex(NOTE, NOTE_A));
    }
    ty += tst.cap() + 24.0;
    let passed: Vec<String> = e.list("passed")?.iter().filter_map(Value::as_str).map(str::to_uppercase).collect();
    if !passed.is_empty() && !held {
        let pst = Style::new(Face::Semi, 22.0, 1.5);
        c.text(&pst, &pst.fit(&format!("PASSED {}", passed.join(", ")), w - 2.0 * pad), x + pad, ty, Align::Left, hex(NOTE, 0.9));
    }
    // the car and the map at the card's foot
    let foot = y + h - 222.0;
    if let Some(map) = &art.map {
        c.image(map, x + w - pad - 210.0, foot - 6.0, 216.0, 216.0, 1.0);
    }
    if let Some(img) = &art.car {
        car(c, img, x + 6.0, foot, w - 220.0, 210.0);
    }

    // the week's top 10
    let (tx, tw) = (x + w + 20.0, R - x - w - 20.0);
    c.glass(tx, y, tw, h, true);
    table(c, e, tx, y, tw, h, name, to, &passed)?;
    Ok(())
}

fn tri_up(cx: f32, cy: f32, r: f32) -> tiny_skia::Path {
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy + r * 0.8);
    pb.line_to(cx - r, cy + r * 0.8);
    pb.close();
    pb.finish().expect("a triangle")
}

fn tri_down(cx: f32, cy: f32, r: f32) -> tiny_skia::Path {
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(cx - r, cy - r * 0.8);
    pb.line_to(cx + r, cy - r * 0.8);
    pb.line_to(cx, cy + r);
    pb.close();
    pb.finish().expect("a triangle")
}

/// The week's top rows (`weekly_centre`'s table): place, driver, best lap, gap; the lap's driver lit up, the passed
/// ones with a red triangle, unofficial times in red.
#[allow(clippy::too_many_arguments)]
fn table(c: &mut Canvas, e: &Event, x: f32, y: f32, w: f32, h: f32, name: &str, to: u64, passed: &[String]) -> Result<(), String> {
    let pad = 22.0;
    let cap = Style::new(Face::Semi, 18.0, 2.5);
    c.text(&cap, "THIS WEEK \u{b7} TOP 10", x + pad, y + 22.0, Align::Left, hex(G_DIM, 1.0));
    c.dashes(x + pad, y + 54.0, w - 2.0 * pad, hex(G_LINE, 0.45));
    let (place_r, name_x, time_r, gap_r) = (x + pad + 30.0, x + pad + 46.0, x + w - pad - 92.0, x + w - pad);
    let row_h = 38.0;
    let st = Style::new(Face::Bold, 25.0, 0.5);
    let rows = e.list("top")?;
    let lead = rows.first().and_then(|r| r["ms"].as_u64());
    let mut ry = y + 64.0;
    let mut any_unofficial = false;
    for r in rows.iter().take(10) {
        let (Some(place), Some(who), Some(t)) = (r["place"].as_u64(), r["name"].as_str(), r["ms"].as_u64()) else {
            return Err("a row of top without place, name or ms".to_owned());
        };
        let me = place == to && who == name;
        if me {
            c.you_row(x + 10.0, ry, w - 20.0, row_h - 3.0);
        } else {
            c.fill(&rrect(x + pad, ry + row_h - 2.0, w - 2.0 * pad, 1.0, 0.0), hex(G_LINE, 0.08));
        }
        let top = ry + (row_h - 3.0 - st.cap()) * 0.5;
        c.text(&st, &place.to_string(), place_r, top, Align::Right, hex(G_DIM, 1.0));
        let up = who.to_uppercase();
        let was_passed = passed.contains(&up);
        let room = time_r - 118.0 - name_x - if was_passed { 24.0 } else { 0.0 };
        let nw = c.text(&st, &st.fit(&up, room), name_x, top, Align::Left, hex(if me { WHITE } else { G_TEXT }, 1.0));
        if was_passed {
            c.fill(&tri_down(name_x + nw + 14.0, top + st.cap() * 0.5, 7.0), hex(BAD, 1.0));
        }
        let official = r["official"].as_bool() != Some(false);
        any_unofficial |= !official;
        c.text(&st, &time(t), time_r, top, Align::Right, hex(if official { WHITE } else { BAD }, 1.0));
        let g = match lead {
            Some(l) if place > 1 => gap(t, l),
            _ => "--".to_owned(),
        };
        c.text(&st, &g, gap_r, top, Align::Right, hex(if me { G_TEXT } else { G_DIM }, 1.0));
        ry += row_h;
    }
    let note = Style::new(Face::Semi, 17.0, 1.5);
    let mut foot = e.opt("drivers").map_or_else(String::new, |n| format!("{n} DRIVER{} THIS WEEK", if n == 1 { "" } else { "S" }));
    if any_unofficial {
        foot.push_str(if foot.is_empty() { "RED: UNOFFICIAL" } else { " \u{b7} RED: UNOFFICIAL" });
    }
    c.text(&note, &foot, x + pad, y + h - 22.0 - note.cap(), Align::Left, hex(NOTE, NOTE_A));
    Ok(())
}

/// A feed line of each card kind, for `--card` and the tests.
pub fn sample(kind: Kind) -> Option<Event> {
    const WEEK: &str = r#""week":"2026-W49","track":8,"track_name":"Goldbridge","car":3,"car_name":"Python V12","weather":"light""#;
    const TOP: &str = r#""top":[{"place":1,"name":"Ann","ms":83450,"official":true},{"place":2,"name":"Rex","ms":83760,"official":true},{"place":3,"name":"Bob","ms":84000,"official":true},{"place":4,"name":"Cid","ms":84102,"official":false},{"place":5,"name":"Dee","ms":84390,"official":true},{"place":6,"name":"Night League Racer Eleven","ms":84911,"official":true},{"place":7,"name":"Пётр","ms":85020,"official":true},{"place":8,"name":"Fay","ms":85333,"official":true},{"place":9,"name":"Gus","ms":85910,"official":true},{"place":10,"name":"Hal","ms":86004,"official":true}]"#;
    let line = match kind {
        Kind::Weekly => format!(r#"{{"v":1,"key":"roll-2026-W49-t8c3","kind":"week_rolled","at_ms":1795996800000,{WEEK},"attempts":10,"ends_ms":1796601600000,"blind":true}}"#),
        Kind::Leader => format!(r#"{{"v":1,"key":"lap-sample-1","kind":"lap","at_ms":1796000000000,{WEEK},"name":"Ann","ms":83450,"official":true,"from":3,"to":1,"prev_ms":84000,"leader_ms":83760,"lap_at_ms":1796000000000,"passed":["Rex","Bob"],"drivers":23,{TOP}}}"#),
        Kind::Places => format!(r#"{{"v":1,"key":"lap-sample-2","kind":"lap","at_ms":1796000000000,{WEEK},"name":"Dee","ms":84390,"official":true,"from":8,"to":5,"prev_ms":85500,"leader_ms":83450,"lap_at_ms":1796000000000,"passed":["Night League Racer Eleven","Пётр","Fay"],"drivers":23,{TOP}}}"#),
        _ => return None,
    };
    Event::parse(&line).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_utc() {
        assert_eq!(utc(0), "THU 1 JAN \u{b7} 00:00 UTC");
        assert_eq!(utc(1_765_152_000_000), "MON 8 DEC \u{b7} 00:00 UTC");
        assert_eq!(utc(951_782_400_000 + 13 * 3_600_000 + 5 * 60_000), "TUE 29 FEB \u{b7} 13:05 UTC");
    }

    #[test]
    fn every_card_with_and_without_art() {
        let dir = crate::testdir("cards");
        // a tiny art pack: a car and a map of one colour each
        std::fs::write(dir.join("art.txt"), "ArtVersion 1\nCar 3 car03.png 40x20 Python V12\nTrack 8 track8.png 30x30 Goldbridge\n").unwrap();
        let mut p = Pixmap::new(40, 20).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(200, 60, 20, 255));
        p.save_png(dir.join("car03.png")).unwrap();
        let mut p = Pixmap::new(30, 30).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(20, 60, 200, 200));
        p.save_png(dir.join("track8.png")).unwrap();
        for kind in [Kind::Weekly, Kind::Leader, Kind::Places] {
            let e = sample(kind).unwrap();
            for art in [Some(dir.as_path()), None] {
                let card = render(&e, kind, art).unwrap();
                let back = Pixmap::decode_png(&card.png).unwrap();
                assert_eq!((back.width(), back.height()), (W, H), "{kind:?}");
                assert!(card.notes.is_empty(), "{:?}", card.notes);
            }
        }
        // a car the pack does not have: drawn all the same, said why
        let line = r#"{"v":1,"key":"k","kind":"week_rolled","at_ms":1,"week":"2026-W50","track":2,"track_name":"NolbyHills","car":12,"car_name":"Python Menace","weather":"dry","attempts":3,"ends_ms":1765756800000,"blind":false}"#;
        let card = render(&Event::parse(line).unwrap(), Kind::Weekly, Some(&dir)).unwrap();
        assert_eq!(card.notes, ["art.txt has no Car 12", "art.txt has no Track 2"]);
        assert!(render(&Event::parse(line).unwrap(), Kind::Season, None).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
