//! The weather of a network race (#638, our design): a room's pick and the race's weather the server decides with
//! the track and the laps (protocol 10). Every game simulates its own car, so all of them must drive the same weather:
//! the server rolls a Random room's once, at the loading, and sends the result in `StartLoading` (and `Resync`).
//!
//! The crate knows nothing of the sim: the game maps `Weather` to `motor_sim::Weather` (Dry, LightRain, Rain; the two
//! rains have the same wet grip, only the picture and the sound differ).
//!
//! **Random** [design choice, APPROX]: the server has no game data, so it cannot read an install's per-track rain
//! chance (`remaster/weather/trackNN.weather`); it uses the offline table's base instead: RedRock (track 1, desert)
//! never, every other track wet one race in four (`RAIN_PERMILLE`), and a wet race light or heavy, half each
//! (`LIGHT_PERMILLE`, offline's `LIGHT_RAIN_SHARE`). The weekly challenge's week is rolled by the same rule
//! (`Weather::roll`, `daily::roll::weather`) with the admin's `DailyRain` for the chance.

use crate::wire::{Bad, Res, Rng};

/// A Random room is wet this often, in 1/1000 (offline's `WeatherLook::BASE.chance`, 0.25).
pub const RAIN_PERMILLE: u64 = 250;
/// A wet roll is light rain this often, in 1/1000 (offline's `LIGHT_RAIN_SHARE`, 0.5); else heavy rain.
pub const LIGHT_PERMILLE: u64 = 500;
/// The track that is never wet (RedRock, desert).
pub const DRY_TRACK: u8 = 1;

/// A race's weather, as `StartLoading` and `Resync` carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Weather {
    #[default]
    Dry = 0,
    /// light rain: the wet grip of heavy rain, a lighter picture and sound
    Light = 1,
    /// heavy rain: the storm
    Heavy = 2,
}

impl Weather {
    pub fn from_u8(v: u8) -> Res<Weather> {
        Ok(match v {
            0 => Weather::Dry,
            1 => Weather::Light,
            2 => Weather::Heavy,
            _ => return Err(Bad),
        })
    }

    pub fn wet(self) -> bool {
        self != Weather::Dry
    }

    /// A rolled weather on `track`: RedRock never wet, any other track wet `permille` times in 1000, a wet roll light
    /// (`LIGHT_PERMILLE`) or heavy. One draw from `rng` (none on RedRock), and a second for a wet roll.
    pub fn roll(track: u8, permille: u64, rng: &mut Rng) -> Weather {
        if track == DRY_TRACK || rng.below(1000) >= permille {
            return Weather::Dry;
        }
        if rng.below(1000) < LIGHT_PERMILLE {
            Weather::Light
        } else {
            Weather::Heavy
        }
    }

    /// `dry`, `light`, `heavy` (or `rain`, `wet`), any case: the words of a pick that is not `random`.
    pub fn parse(s: &str) -> Option<Weather> {
        WeatherPick::parse(s).and_then(WeatherPick::fixed)
    }

    /// The word in logs and in the chat: `dry`, `light`, `heavy`.
    pub fn name(self) -> &'static str {
        match self {
            Weather::Dry => "dry",
            Weather::Light => "light",
            Weather::Heavy => "heavy",
        }
    }

    /// The room's line: DRY, LIGHT RAIN, HEAVY RAIN.
    pub fn caps(self) -> &'static str {
        match self {
            Weather::Dry => "DRY",
            Weather::Light => "LIGHT RAIN",
            Weather::Heavy => "HEAVY RAIN",
        }
    }
}

/// A room's weather, as the owner sets it (`CreateSession`, `SetWeather`, `Room`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum WeatherPick {
    #[default]
    Dry = 0,
    Light = 1,
    Heavy = 2,
    /// the server rolls each race's at its loading (`roll`)
    Random = 3,
}

impl WeatherPick {
    /// In the room's order: Dry, Light rain, Heavy rain, Random.
    pub const ALL: [WeatherPick; 4] = [WeatherPick::Dry, WeatherPick::Light, WeatherPick::Heavy, WeatherPick::Random];

    pub fn from_u8(v: u8) -> Res<WeatherPick> {
        WeatherPick::ALL.get(usize::from(v)).copied().ok_or(Bad)
    }

    /// The word in logs, the chat command and the command line: `dry`, `light`, `heavy`, `random`.
    pub fn name(self) -> &'static str {
        match self {
            WeatherPick::Random => "random",
            w => w.fixed().map_or("random", Weather::name),
        }
    }

    /// The room's line: DRY, LIGHT RAIN, HEAVY RAIN, RANDOM WEATHER.
    pub fn caps(self) -> &'static str {
        match self.fixed() {
            Some(w) => w.caps(),
            None => "RANDOM WEATHER",
        }
    }

    /// `dry`, `light`, `heavy` (or `rain`, `wet`), `random`, any case.
    pub fn parse(s: &str) -> Option<WeatherPick> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dry" => Some(WeatherPick::Dry),
            "light" => Some(WeatherPick::Light),
            "heavy" | "rain" | "wet" => Some(WeatherPick::Heavy),
            "random" => Some(WeatherPick::Random),
            _ => None,
        }
    }

    /// The weather this pick always gives; `None` for Random.
    pub fn fixed(self) -> Option<Weather> {
        match self {
            WeatherPick::Dry => Some(Weather::Dry),
            WeatherPick::Light => Some(Weather::Light),
            WeatherPick::Heavy => Some(Weather::Heavy),
            WeatherPick::Random => None,
        }
    }

    /// The weather of a race on `track`. Only Random draws from `rng` (one draw, and a second for a wet roll), so a
    /// room with a fixed pick leaves the server's draws as they were.
    pub fn roll(self, track: u8, rng: &mut Rng) -> Weather {
        self.fixed().unwrap_or_else(|| Weather::roll(track, RAIN_PERMILLE, rng))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_words_round_trip_and_bad_ones_are_refused() {
        for w in WeatherPick::ALL {
            assert_eq!(WeatherPick::from_u8(w as u8), Ok(w));
            assert_eq!(WeatherPick::parse(w.name()), Some(w));
        }
        for w in [Weather::Dry, Weather::Light, Weather::Heavy] {
            assert_eq!(Weather::from_u8(w as u8), Ok(w));
        }
        assert_eq!(WeatherPick::from_u8(4), Err(Bad));
        assert_eq!(Weather::from_u8(3), Err(Bad));
        assert_eq!(WeatherPick::parse(" RAIN "), Some(WeatherPick::Heavy));
        assert_eq!(WeatherPick::parse("snow"), None);
        assert_eq!((Weather::parse("Rain"), Weather::parse("light"), Weather::parse("random")), (Some(Weather::Heavy), Some(Weather::Light), None));
    }

    /// A fixed pick never draws; Random keeps RedRock dry, is wet about one race in four, and light about half of those.
    #[test]
    fn random_rolls_the_offline_rule() {
        let mut rng = Rng::new(7);
        let before = rng.clone().next_u64();
        for w in [WeatherPick::Dry, WeatherPick::Light, WeatherPick::Heavy] {
            assert_eq!(Some(w.roll(2, &mut rng)), w.fixed());
        }
        assert_eq!(rng.next_u64(), before);
        assert!((0..400).all(|_| WeatherPick::Random.roll(DRY_TRACK, &mut rng) == Weather::Dry));
        let rolls: Vec<Weather> = (0..4000).map(|_| WeatherPick::Random.roll(2, &mut rng)).collect();
        let wet = rolls.iter().filter(|w| w.wet()).count();
        let light = rolls.iter().filter(|&&w| w == Weather::Light).count();
        assert!((850..1150).contains(&wet), "{wet} wet of 4000");
        assert!(light * 10 > wet * 4 && light * 10 < wet * 6, "{light} light of {wet} wet");
    }
}
