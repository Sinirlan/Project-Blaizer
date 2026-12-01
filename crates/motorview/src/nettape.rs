//! A recorded network race as an `.MDE` for Ghost mode (#412): the game's side of `motor_net::tape`.
//!
//! The server keeps the cars' states and knows no game data, so the names and colours of the `.MDE` header come
//! from the install here, as `demo_header` does for Record race. The states go through `motor_sim::demo::mde_from_net`.

use motor_data::mde::{self, CarInfo, Header, Mde};
use motor_net::tape::Tape;
use motor_sim::netcar::NetSample;
use std::path::Path;

use crate::netplay::{from_body, Respawns};

/// A colour as the header holds it, `0x00RRGGBB`.
pub fn pack_colour(c: [u8; 3]) -> u32 {
    (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

/// One car entry of the `.MDE` header (0x41d3c4): the car's three paint colours and, for a player, its own colour.
/// Shared by Record race (`demo_header` in the game) and a recorded network race. `control` is 3 for the keyboard
/// player [I], 0 for the AI.
pub fn demo_car_info(name: &str, team: &str, car: &str, paint: [[u8; 3]; 3], player_colour: Option<[u8; 3]>, control: u32) -> CarInfo {
    CarInfo {
        active: true,
        name: name.to_owned(),
        team: team.to_owned(),
        car: car.to_owned(),
        colours: [pack_colour(paint[0]), pack_colour(paint[1]), pack_colour(paint[2]), player_colour.map_or(0, pack_colour)],
        w39: 0,
        control,
    }
}

/// The names the game gives a `Game/` file: `CarName` of `carNN.car`, `TrackName` of `TrackN.trk`.
fn game_name(root: &Path, file: &str, key: &str) -> Result<String, String> {
    let c = motor_data::fs::config(root, file).map_err(|e| format!("{file}: {e}"))?;
    Ok(c.get(key).map(|e| e.values.join(" ")).unwrap_or_default())
}

/// The `.MDE` of a recorded network race. `own` is the downloading player's slot (the header's player); its paint is
/// `custom` (the player's CustomCarColours) when given, like the car in the race; the others wear their car file's colours,
/// and every player's colour is the one the room showed. A car with no states is left out of the header. The team is
/// empty and the control 3 for every player (design choice: a network race has no AI and no team tags). A wet race
/// (#638, the tape's weather) sets the header's rain flags, so it plays back wet.
pub fn mde_from_tape(root: &Path, tape: &Tape, own: usize, custom: Option<[[u8; 3]; 3]>) -> Result<Mde, String> {
    let track = game_name(root, &format!("Game/Track{}.trk", tape.track), "TrackName")?;
    let mut cars: [CarInfo; mde::CAR_ENTRIES] = Default::default();
    let mut samples: Vec<Vec<NetSample>> = Vec::new();
    for (slot, c) in tape.cars.iter().enumerate().take(mde::CAR_ENTRIES) {
        let mut respawns = Respawns::default();
        let list: Vec<NetSample> = c
            .states
            .iter()
            .filter_map(|b| {
                let body = motor_net::proto::StateBody::from_bytes(b);
                from_body(&body, respawns.see(body.respawns))
            })
            .collect();
        if list.is_empty() {
            continue;
        }
        let car = game_name(root, &format!("Game/car{:02}.car", c.car), "CarName")?;
        let paint = custom.filter(|_| slot == own).unwrap_or_else(|| crate::scene::car_colours(root, u32::from(c.car)));
        cars[slot] = demo_car_info(&c.name, "", &car, paint, Some(c.colour), 3);
        samples.push(list);
    }
    if samples.is_empty() {
        return Err("the recording holds no car".into());
    }
    let player = if cars[own.min(mde::CAR_ENTRIES - 1)].active { own } else { cars.iter().position(|c| c.active).unwrap_or(0) };
    let mut header = Header::new(&track, u32::from(tape.laps), false, player as u32, cars);
    header.set_rain(tape.weather.wet());
    header.set_light_rain(tape.weather == motor_net::proto::Weather::Light);
    let mde = motor_sim::demo::mde_from_net(header, &samples);
    if mde.records.is_empty() {
        return Err("the recording is empty".into());
    }
    Ok(mde)
}

/// The slot of the car the viewer drove in a downloaded tape (`.MHNT`): the car named like their player name
/// (case-insensitive), else the first. The paint is the player's own (`custom`) only on a match, as in the race (#563).
fn own_slot(tape: &Tape, player_name: &str) -> (usize, bool) {
    match tape.cars.iter().position(|c| !player_name.is_empty() && c.name.eq_ignore_ascii_case(player_name)) {
        Some(i) => (i, true),
        None => (0, false),
    }
}

/// `.MHNT` file bytes (a race the server archived, #563) as an `.MDE` for the Ghost list. `player_name` picks the
/// viewer's own car, as `own_slot` says; `custom` is their CustomCarColours, used only when that car was found.
pub fn mde_from_tape_file(root: &Path, bytes: &[u8], player_name: &str, custom: Option<[[u8; 3]; 3]>) -> Result<Mde, String> {
    let tape = Tape::decode(bytes).map_err(|_| "not a recorded network race".to_string())?;
    let (own, found) = own_slot(&tape, player_name);
    mde_from_tape(root, &tape, own, custom.filter(|_| found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use motor_net::proto::{StateBody, MDE_BYTES};
    use motor_net::tape::TapeCar;

    fn tape() -> Tape {
        let states = |car: f32| -> Vec<[u8; motor_net::proto::STATE_BYTES]> {
            (0..40)
                .map(|i| StateBody { clock_ms: -6000.0 + 62.5 * f64::from(i), block: [0; MDE_BYTES], vel: [car, 0.0, 0.0], ang: [0.0; 3], respawns: 0, lap: 1, keys: 0, finished_ms: None }.to_bytes())
                .collect()
        };
        let car = |player, name: &str, car| TapeCar { player, name: name.into(), colour: [1, 2, 3], car: car as u8, states: states(car as f32) };
        Tape { race: 1, track: 2, laps: 1, weather: motor_net::proto::Weather::Dry, name: "n".into(), cars: vec![car(1, "Ann", 1), car(2, "Bob", 2)] }
    }

    #[test]
    fn the_viewers_car_is_the_one_named_like_them() {
        let t = tape();
        assert_eq!(own_slot(&t, "bob"), (1, true));
        assert_eq!(own_slot(&t, "Nobody"), (0, false));
        assert_eq!(own_slot(&t, ""), (0, false));
    }

    /// needs the install, like the #412 flow test
    #[test]
    fn a_tape_file_becomes_an_mde_and_garbage_does_not() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.exists() {
            return;
        }
        let bytes = tape().encode();
        let paint = [[9, 9, 9]; 3];
        let m = mde_from_tape_file(&root, &bytes, "Bob", Some(paint)).expect("converts");
        assert_eq!(m.header.player, 1, "Bob's car is the player");
        assert!(!m.records.is_empty());
        assert!(!m.header.rain(), "a dry race");
        // #638: a wet race's recording plays back wet, light or heavy
        for (w, light) in [(motor_net::proto::Weather::Light, true), (motor_net::proto::Weather::Heavy, false)] {
            let wet = Tape { weather: w, ..tape() }.encode();
            let m = mde_from_tape_file(&root, &wet, "Bob", None).expect("converts");
            assert_eq!((m.header.rain(), m.header.light_rain()), (true, light));
        }
        let m = mde_from_tape_file(&root, &bytes, "Zed", Some(paint)).expect("converts");
        assert_eq!(m.header.player, 0, "no match: the first car");
        assert!(mde_from_tape_file(&root, &bytes[..bytes.len() / 2], "Bob", None).is_err());
        assert!(mde_from_tape_file(&root, b"garbage", "Bob", None).is_err());
    }
}
