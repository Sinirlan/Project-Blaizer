//! REMASTER rain (#201) [design choice, not in the original]: how a wet race looks on each track. The sim's part of the
//! weather is `motor_sim::Weather` (`Race::set_weather`, the wet grip); this is the picture's and the roll's. A table in
//! code gives the defaults; `<install>/remaster/weather/trackNN.weather` overrides it and is written from the motorview F11
//! window (the shape of `fog.rs`).
//!
//! The look is applied on top of the dry track: the Dynamic sky's clouds (`sky`, through `cumulus::SkyWeather`), the
//! haze (`fog`: multipliers on the track's own fog, so the fog file stays the dry one), and the overcast light on cars
//! and props (`render.rs` `sky_look`, `sky_sh`, `fog_colour`). Phase 1 reads `chance`, `overcast`, the cloud and the haze
//! values; `wet` the wet road (phase 2, `procgen::road`, wet.wgsl through `Globals::weather`; its puddles come from the sim's water
//! map since #744 phase 2, `roadwater`); `intensity` the rain
//! sound now, the streaks later (phase 3); `lightning` the strike rate of heavy rain (phase 7, `lightning.rs`, 0 in light rain);
//! `visibility` and `mist` the wet air (#774 phase 3, rainveil.wgsl).

use crate::cumulus::SkyWeather;
use crate::render::FogTune;
use crate::sky_dyn::Recipe;
use std::path::{Path, PathBuf};

motor_tune::tunable! {
    /// Rain (#201 phase 4d): the share of rolled rain that is light rain (the rest is heavy) [design choice].
    /// range: 0..1
    /// area: Graphics/Rain
    pub LIGHT_RAIN_SHARE: f32 = 0.5;
    /// Light rain: the track's rain intensity (streaks, ripples, sound) times this [I: first guess].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_INTENSITY: f32 = 0.45;
    /// Light rain: the Dynamic sky clouds' darkness times this (a bright grey deck) [I: tuned so the track 2 sky is 1.77x heavy rain's in the chase shot].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_CLOUD_DARKNESS: f32 = 0.0;
    /// Light rain: the overcast light on cars and props (the sun's loss, the sky ambient's grey) times this [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_OVERCAST: f32 = 0.2;
    /// Light rain: the cloud cover times this (never less than the dry sky's; 1 keeps heavy rain's full deck, it is thinned by the density) [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_CLOUD_COVER: f32 = 1.0;
    /// Light rain: the cloud density times this (a thin, bright deck) [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_CLOUD_DENSITY: f32 = 0.1;
    /// Light rain: the cloud base times this (higher than heavy rain's low deck) [I].
    /// range: 0.5..3
    /// area: Graphics/Rain
    LIGHT_CLOUD_BASE: f32 = 1.5;
    /// Light rain: how much of heavy rain's haze it keeps (0 the dry track's haze, 1 the same as heavy) [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_HAZE: f32 = 0.5;
    /// Light rain: the lightning rate times this (0: a bright overcast has no storm; user decision, #201 phase 7).
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_LIGHTNING: f32 = 0.0;
    /// Light rain (#774 phase 3): the visibility in the rain times this (farther than heavy rain's) [I].
    /// range: 1..10
    /// area: Graphics/Rain
    LIGHT_VISIBILITY: f32 = 3.0;
    /// Light rain (#774 phase 3): the ground mist times this [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_MIST: f32 = 0.3;
    /// Light rain (#778): the cars' lights by day times this (heavy rain's `CarLights` is the track's file) [I].
    /// range: 0..1
    /// area: Graphics/Rain
    LIGHT_CAR_LIGHTS: f32 = 0.75;
}

/// One track's rain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherLook {
    /// how often a race on this track rolls rain when Random weather is on (0..1; RedRock is never wet, `chance`)
    pub chance: f32,
    /// how hard it rains (0..1): the rain sound's level now, the streaks and ripples later
    pub intensity: f32,
    /// the wind in the rain, times the sky recipe's (the clouds drift faster)
    pub wind: f32,
    /// how much of the sun the overcast takes on cars and props under the HDRI and Classic skies, and how grey and flat
    /// it makes the sky ambient (0..1; the Dynamic sky's clouds take the sun themselves)
    pub overcast: f32,
    /// how wet the road looks (0..1, the wet road)
    pub wet: f32,
    /// Dynamic sky: the cloud cover in the rain (0..1; never less than the dry sky's)
    pub cloud_cover: f32,
    /// Dynamic sky: how much of their light the clouds lose (0 white .. 1 black)
    pub cloud_darkness: f32,
    /// Dynamic sky: the recipe's cloud density times this (1 as the track's; light rain's thin deck is below)
    pub cloud_density: f32,
    /// Dynamic sky: the cloud base, times the recipe's (lower in the rain)
    pub cloud_base: f32,
    /// the haze's density, times the track's
    pub fog_density: f32,
    /// the haze colour's brightness, times the track's
    pub fog_brightness: f32,
    /// how grey the haze turns (0 its own colour .. 1 grey)
    pub fog_grey: f32,
    /// added to how far the haze climbs up the sky (`FogTune::sky_haze`): it greys the HDRI and the dome
    pub sky_haze: f32,
    /// how often lightning strikes, times the default pace (0 none, 1 one every 8-40 s; #201 phase 7, `lightning.rs`)
    pub lightning: f32,
    /// the opacity of the wheels' spray drops and water sheet (#767), times the default (1 as `SPRAY_DROP_ALPHA` and
    /// `SHEET_ALPHA` have it; #735: per track, so the fan reads about as clearly as on NolbyHills; the mist is not touched)
    pub spray_alpha: f32,
    /// the drops' and sheet's brightness, times the lit colour (1 as lit; #735: they follow each track's lighting, so a
    /// dim or a lamp-lit road needs its own)
    pub spray_bright: f32,
    /// how far one sees through the rain itself, m (#774 phase 3, rainveil.wgsl): the meteorological visibility, where the
    /// rain's grey wash leaves 2 % of a thing's contrast; on top of the haze (`fog_density`); 0 = no wash
    pub visibility: f32,
    /// how thick the low mist over the road is (#774 phase 3, 0 none .. 1 full, `RAIN_MIST_DENSITY` at the ground)
    pub mist: f32,
    /// how strongly the cars' headlights and tail lights burn in this rain on a day track (#778, 0 off .. 1 as on a night
    /// track); a night track's own darkness is never lowered by it
    pub car_lights: f32,
}

impl WeatherLook {
    /// the values every track starts from (`TABLE` sets the rest) [I: first guesses, tuned on tracks 2 and 3]
    pub const BASE: WeatherLook = WeatherLook {
        chance: 0.25,
        intensity: 0.7,
        wind: 1.5,
        overcast: 0.7,
        wet: 1.0,
        cloud_cover: 0.92,
        cloud_darkness: 0.55,
        cloud_density: 1.0,
        cloud_base: 0.6,
        fog_density: 1.25,
        fog_brightness: 0.8,
        fog_grey: 0.6,
        sky_haze: 0.25,
        lightning: 1.0,
        spray_alpha: 1.0,
        spray_bright: 1.0,
        visibility: 1000.0,
        mist: 0.5,
        car_lights: 0.8,
    };

    /// The Dynamic sky's clouds in this rain, over the track's recipe: more cover (never less than the dry sky's), darker,
    /// a lower base, a stronger wind along the recipe's heading.
    pub fn sky(&self, r: &Recipe) -> SkyWeather {
        let dry = SkyWeather::of(r);
        SkyWeather {
            coverage: self.cloud_cover.clamp(0.0, 1.0).max(dry.coverage),
            darkness: self.cloud_darkness.clamp(0.0, 1.0),
            density: self.cloud_density.max(0.0),
            base_height: dry.base_height * self.cloud_base.max(0.05),
            wind: dry.wind.map(|v| v * self.wind.max(0.0)),
        }
    }

    /// The track's haze `f` in this rain: denser, darker, further up the sky. The grey is `fog_grey`, applied where the
    /// colour is made (`render.rs` `fog_colour`).
    pub fn fog(&self, f: &mut FogTune) {
        f.density *= self.fog_density.max(0.0);
        f.brightness *= self.fog_brightness.max(0.0);
        f.sky_haze = (f.sky_haze + self.sky_haze).max(0.0);
    }
}

impl WeatherLook {
    /// REMASTER light rain (#201 phase 4d) [design choice]: this (heavy) rain, thinned out by the `LIGHT_*` tunables: a
    /// brighter, higher deck of cloud, thinner haze, fewer drops. The wetness stays, and so does the grip.
    pub fn light(&self) -> WeatherLook {
        let haze = LIGHT_HAZE.get().clamp(0.0, 1.0);
        WeatherLook {
            intensity: self.intensity * LIGHT_INTENSITY.get(),
            overcast: self.overcast * LIGHT_OVERCAST.get(),
            cloud_darkness: self.cloud_darkness * LIGHT_CLOUD_DARKNESS.get(),
            cloud_density: self.cloud_density * LIGHT_CLOUD_DENSITY.get(),
            cloud_cover: self.cloud_cover * LIGHT_CLOUD_COVER.get(),
            cloud_base: self.cloud_base * LIGHT_CLOUD_BASE.get(),
            fog_density: 1.0 + (self.fog_density - 1.0) * haze,
            fog_brightness: 1.0 + (self.fog_brightness - 1.0) * haze,
            fog_grey: self.fog_grey * haze,
            sky_haze: self.sky_haze * haze,
            lightning: self.lightning * LIGHT_LIGHTNING.get(),
            visibility: self.visibility * LIGHT_VISIBILITY.get().max(0.0),
            mist: self.mist * LIGHT_MIST.get(),
            car_lights: self.car_lights * LIGHT_CAR_LIGHTS.get().clamp(0.0, 1.0),
            ..*self
        }
    }
}

impl Default for WeatherLook {
    fn default() -> Self {
        WeatherLook::BASE
    }
}

/// The code defaults per track (index = track number - 1). `spray_alpha` / `spray_bright` (#735, re-rated for #767's drops
/// and water sheet) are tuned by eye on the wheel spray in heavy rain, so every track's fan reads about as NolbyHills' does
/// (track 2, 1 / 1: the reference): more on the dark tracks (Atlantika, Okkun, Olympos), less on lamp-lit night roads (RuhrStadt,
/// Goldbridge), where a factor above 1 turned the fan into solid white beams [I: tuned on stills 2026-12-01, no play check yet].
const TABLE: [WeatherLook; 8] = [
    WeatherLook { chance: 0.0, spray_alpha: 1.1, spray_bright: 1.1, ..WeatherLook::BASE }, // 1 RedRock (desert: never wet)
    WeatherLook::BASE,                                                    // 2 NolbyHills (the spray reference)
    WeatherLook { fog_brightness: 0.9, ..WeatherLook::BASE },             // 3 NeoCity (night: the city glow keeps the haze lit)
    WeatherLook { spray_alpha: 2.0, spray_bright: 1.4, ..WeatherLook::BASE }, // 4 Atlantika (dark: dim drops)
    WeatherLook { fog_brightness: 0.9, spray_alpha: 1.8, spray_bright: 1.5, ..WeatherLook::BASE }, // 5 OkkunSpeedway (dark)
    WeatherLook { spray_alpha: 1.9, spray_bright: 1.35, ..WeatherLook::BASE }, // 6 Olympos (dark: dim drops)
    WeatherLook { fog_density: 1.0, spray_alpha: 0.8, spray_bright: 0.9, ..WeatherLook::BASE }, // 7 RuhrStadt (already thick; lamp-lit road)
    WeatherLook { cloud_cover: 0.95, fog_density: 1.0, spray_alpha: 0.7, spray_bright: 0.85, ..WeatherLook::BASE }, // 8 Goldbridge (already a deck; lamp-lit road)
];

/// The table's values for `track` (the base for an unknown track).
pub fn track_default(track: u32) -> WeatherLook {
    track.checked_sub(1).and_then(|i| TABLE.get(i as usize)).copied().unwrap_or_default()
}

pub fn path(root: &Path, track: u32) -> PathBuf {
    root.join(format!("remaster/weather/track{track:02}.weather"))
}

/// The rain of `track`: the table, then the keys of its file. Problems are reported.
pub fn load(root: &Path, track: u32) -> WeatherLook {
    let base = track_default(track);
    let p = path(root, track);
    let Ok(text) = std::fs::read_to_string(&p) else { return base };
    let (w, warnings) = from_text(&text, base);
    for m in warnings {
        log::warn!(target: "render", "{}: {m}", p.display());
    }
    w
}

/// The rain look of a race on `track` with weather `w` (#201 phase 4d): none when dry, the track's file or table in heavy
/// rain, that thinned out (`WeatherLook::light`) in light rain.
pub fn look(root: &Path, track: u32, w: motor_sim::Weather) -> Option<WeatherLook> {
    match w {
        motor_sim::Weather::Dry => None,
        motor_sim::Weather::Rain => Some(load(root, track)),
        motor_sim::Weather::LightRain => Some(load(root, track).light()),
    }
}

/// How often a race on `track` rolls rain (0..1). RedRock (track 1, a desert) never does, whatever its file says.
pub fn chance(root: &Path, track: u32) -> f32 {
    if track == 1 {
        return 0.0;
    }
    load(root, track).chance.clamp(0.0, 1.0)
}

/// The `Key value` names, in file order (`to_text`), with their fields.
fn fields(w: &mut WeatherLook) -> [(&'static str, &mut f32); 19] {
    [
        ("Chance", &mut w.chance),
        ("Intensity", &mut w.intensity),
        ("Wind", &mut w.wind),
        ("Overcast", &mut w.overcast),
        ("Wet", &mut w.wet),
        ("CloudCover", &mut w.cloud_cover),
        ("CloudDarkness", &mut w.cloud_darkness),
        ("CloudDensity", &mut w.cloud_density),
        ("CloudBase", &mut w.cloud_base),
        ("FogDensity", &mut w.fog_density),
        ("FogBrightness", &mut w.fog_brightness),
        ("FogGrey", &mut w.fog_grey),
        ("SkyHaze", &mut w.sky_haze),
        ("Lightning", &mut w.lightning),
        ("SprayAlpha", &mut w.spray_alpha),
        ("SprayBright", &mut w.spray_bright),
        ("Visibility", &mut w.visibility),
        ("Mist", &mut w.mist),
        ("CarLights", &mut w.car_lights),
    ]
}

/// `Key value` lines over `base`; `#` starts a comment, keys in any case, one number each.
pub fn from_text(text: &str, base: WeatherLook) -> (WeatherLook, Vec<String>) {
    let (mut w, mut warnings) = (base, Vec::new());
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let key = it.next().unwrap_or("");
        // (#744 phase 2: the puddles come from the sim's water map; a file from before keeps its line, unread)
        if key.eq_ignore_ascii_case("Puddles") {
            continue;
        }
        let Some(v) = it.next().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()) else {
            warnings.push(format!("line {}: '{line}' needs a number", n + 1));
            continue;
        };
        match fields(&mut w).into_iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            Some((_, f)) => *f = v,
            None => warnings.push(format!("line {}: unknown key {key}", n + 1)),
        }
    }
    (w, warnings)
}

pub fn to_text(w: &WeatherLook) -> String {
    let mut w = *w;
    let mut s = String::from("# Motorhead rain v1 (#201; 0..1 unless a factor on the dry track's value)\n");
    for (k, v) in fields(&mut w) {
        s += &format!("{k} {v}\n");
    }
    s
}

pub fn save(root: &Path, track: u32, w: &WeatherLook) -> std::io::Result<PathBuf> {
    let p = path(root, track);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, to_text(w))?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let w = WeatherLook { chance: 0.4, intensity: 0.9, wind: 2.0, overcast: 0.5, wet: 0.8, cloud_cover: 0.85, cloud_darkness: 0.7, cloud_density: 0.8, cloud_base: 0.5, fog_density: 2.0, fog_brightness: 0.7, fog_grey: 0.4, sky_haze: 0.1, lightning: 1.5, spray_alpha: 1.6, spray_bright: 2.2, visibility: 450.0, mist: 0.8, car_lights: 0.6 };
        let (g, m) = from_text(&to_text(&w), WeatherLook::default());
        assert!(m.is_empty(), "{m:?}");
        assert_eq!(g, w);
        // keys in any case, the rest kept, problems named
        let (g, m) = from_text("chance 0.5\nFOGGREY 1\nRain 3\nWind\nPuddles 0.4\n", w);
        assert_eq!((g.chance, g.fog_grey, g.wind), (0.5, 1.0, 2.0));
        assert_eq!(m.len(), 2, "{m:?}");
    }

    /// #778: light rain keeps `LIGHT_CAR_LIGHTS` of heavy rain's car lights; an older file keeps the base's.
    #[test]
    fn light_rain_dims_the_car_lights() {
        let heavy = WeatherLook { car_lights: 0.8, ..WeatherLook::BASE };
        assert!((heavy.light().car_lights - 0.8 * LIGHT_CAR_LIGHTS.get()).abs() < 1e-6);
        assert!(heavy.light().car_lights < heavy.car_lights);
        let (g, m) = from_text("Wet 0.9\n", heavy);
        assert!(m.is_empty(), "{m:?}");
        assert_eq!(g.car_lights, 0.8);
        assert_eq!(from_text("carlights 0.3\n", heavy).0.car_lights, 0.3);
    }

    /// #735: a rain file from before the two spray values keeps the base's (the track's table values), the keys set them;
    /// so do the wet air's (#774 phase 3).
    #[test]
    fn older_files_keep_the_spray_values() {
        let base = WeatherLook { spray_alpha: 1.5, spray_bright: 2.0, visibility: 300.0, mist: 0.2, ..WeatherLook::BASE };
        let (g, m) = from_text("Chance 0.3\nWet 0.9\n", base);
        assert!(m.is_empty(), "{m:?}");
        assert_eq!((g.spray_alpha, g.spray_bright, g.visibility, g.mist), (1.5, 2.0, 300.0, 0.2));
        let (g, _) = from_text("sprayalpha 0.5\nSprayBright 3\n", base);
        assert_eq!((g.spray_alpha, g.spray_bright), (0.5, 3.0));
    }

    /// RedRock is a desert: never wet, whatever its file says.
    #[test]
    fn redrock_never_rolls_rain() {
        assert_eq!(track_default(1).chance, 0.0);
        let dir = std::env::temp_dir().join(format!("weather-test-{}", std::process::id()));
        save(&dir, 1, &WeatherLook { chance: 1.0, ..WeatherLook::BASE }).unwrap();
        save(&dir, 2, &WeatherLook { chance: 1.0, ..WeatherLook::BASE }).unwrap();
        assert_eq!(chance(&dir, 1), 0.0);
        assert_eq!(chance(&dir, 2), 1.0);
        assert_eq!(chance(&dir, 3), WeatherLook::BASE.chance);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The rain never clears a sky: its cover is at least the dry recipe's; the base sinks, the wind keeps its heading.
    #[test]
    fn rain_thickens_the_clouds() {
        let r = Recipe { cloud_cover: 0.97, cloud_base: 1500.0, wind_heading: 90.0, wind_speed: 10.0, ..Recipe::BASE };
        let dry = SkyWeather::of(&r);
        let wet = WeatherLook::BASE.sky(&r);
        assert_eq!(wet.coverage, 0.97);
        assert_eq!(WeatherLook::BASE.sky(&Recipe { cloud_cover: 0.2, ..r }).coverage, WeatherLook::BASE.cloud_cover);
        assert!(wet.darkness > dry.darkness && wet.base_height < dry.base_height);
        assert!((wet.wind[0] / dry.wind[0] - WeatherLook::BASE.wind).abs() < 1e-6 && wet.wind[1].abs() < 1e-3);
    }

    /// Light rain is lighter than heavy rain in every part of the look, between the dry track and heavy in the haze.
    #[test]
    fn light_rain_is_thinner_than_heavy() {
        let h = WeatherLook::BASE;
        let l = h.light();
        assert!(l.intensity < h.intensity && l.cloud_darkness < h.cloud_darkness && l.overcast < h.overcast);
        assert!(l.fog_density > 1.0 && l.fog_density < h.fog_density && l.fog_brightness < 1.0 && l.fog_brightness > h.fog_brightness);
        assert!(l.fog_grey < h.fog_grey && l.sky_haze < h.sky_haze);
        // (#774 phase 3) one sees farther through it, with less mist over the road
        assert!(l.visibility > h.visibility && l.mist < h.mist);
        // a bright overcast has no storm: no lightning in light rain, whatever the track's file says (#201 phase 7)
        assert!(h.lightning > 0.0 && l.lightning == 0.0);
        // the wetness, the wind and the roll stay
        assert_eq!((l.wet, l.wind, l.chance), (h.wet, h.wind, h.chance));
        assert!(l.cloud_cover <= h.cloud_cover && l.cloud_density < h.cloud_density && l.cloud_base > h.cloud_base);
        let dir = std::env::temp_dir().join(format!("weather-look-{}", std::process::id()));
        assert!(look(&dir, 2, motor_sim::Weather::Dry).is_none());
        assert_eq!(look(&dir, 2, motor_sim::Weather::Rain), Some(track_default(2)));
        assert_eq!(look(&dir, 2, motor_sim::Weather::LightRain), Some(track_default(2).light()));
    }

    #[test]
    fn rain_thickens_the_haze() {
        let mut f = FogTune::BASE;
        WeatherLook::BASE.fog(&mut f);
        assert!(f.density > FogTune::BASE.density && f.brightness < FogTune::BASE.brightness && f.sky_haze > FogTune::BASE.sky_haze);
        assert_eq!((f.start, f.colour), (FogTune::BASE.start, FogTune::BASE.colour));
    }
}
