//! REMASTER Dynamic sky (#439) [design choice]: the recipe of the simulated atmosphere per track (`atmosphere.rs`,
//! `atmosphere.wgsl`, after Hillaire 2020, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique").
//! The track files have no atmosphere, so a table in code gives the defaults (first guesses from the Classic sky bands,
//! `reference_materials/classic-sky-domes.png`); `<install>/remaster/sky/trackNN.sky` overrides it and is written from the
//! motorview F11 Sky page. Scattering and absorption are per megametre (1/Mm = 0.001/km), heights in km.
//! The same recipe holds the track's clouds (#439 phase 2, `cumulus.rs`): cover, layer and wind, in metres, and its moon
//! (#630): size, place, phase and brightness, in degrees, and its relief (a height scale).

use std::path::{Path, PathBuf};

/// One track's atmosphere. The sun's direction is the track's own (`Look::sun_dir`) unless `sun_place` puts it elsewhere.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Recipe {
    /// where the sun is (#635): [azimuth, elevation] in degrees, the azimuth clockwise from the game's +z seen from above (as
    /// the moon's); None = the track's own (the MYW header's). Cars, props, water, grass, clouds, fog shafts and shadows follow
    /// it; the pre-lit world, the fills and the tree models keep the track's sun baked in (APPROX, #444)
    pub sun_place: Option<[f32; 2]>,
    /// Rayleigh scattering at the ground, rgb (1/Mm)
    pub rayleigh: [f32; 3],
    /// Rayleigh density scale height (km)
    pub rayleigh_height: f32,
    /// Mie (aerosol) scattering at the ground, grey (1/Mm)
    pub mie: f32,
    /// Mie absorption at the ground, rgb (1/Mm): coloured haze (dust absorbs blue, smog red and blue)
    pub mie_absorb: [f32; 3],
    /// Mie density scale height (km)
    pub mie_height: f32,
    /// Mie phase anisotropy (Henyey-Greenstein g): the glow around the sun
    pub mie_g: f32,
    /// ozone absorption, times the standard layer
    pub ozone: f32,
    /// ground albedo, rgb (the ground under the horizon and the multiple scattering's bounce)
    pub albedo: [f32; 3],
    /// sun illuminance at the top of the atmosphere (scales the whole sky)
    pub sun: f32,
    /// the sun disc's angular diameter in degrees (0 = no disc)
    pub sun_size: f32,
    /// exposure in stops (scales the drawn sky, its reflections and the fog colour; not the ambient, which keeps the track's brightness)
    pub exposure: f32,
    /// grade: the sky times this colour
    pub tint: [f32; 3],
    /// clouds (`cumulus.rs`): how much of the sky they cover, 0 (none) .. 1 (overcast)
    pub cloud_cover: f32,
    /// the cloud base's height in the world (m)
    pub cloud_base: f32,
    /// the cloud layer's thickness (m)
    pub cloud_thickness: f32,
    /// cloud density, times the default
    pub cloud_density: f32,
    /// where the clouds drift to, degrees clockwise from the game's +z seen from above
    pub wind_heading: f32,
    /// wind speed (m/s)
    pub wind_speed: f32,
    /// cirrus (#439 phase 3, `cumulus.wgsl` `cirrus`): how much of the sky the thin high layer covers, 0 (none) .. 1
    pub cirrus_cover: f32,
    /// the cirrus layer's height in the world (m)
    pub cirrus_height: f32,
    /// a city's glow on the cloud bases (#439 phase 4, `cumulus.wgsl` `cloud_light`), rgb (linear radiance, before the
    /// exposure; 0 = none): the street lights' light from below, strongest at a cloud's base [design choice]
    pub city_glow: [f32; 3],
    /// the moon (#630, `shader.wgsl` `moon_disc`): its angular diameter in degrees (0 = no moon). A design choice: the real
    /// one is 0.5, which is about 15 px at 1440p, too small to show a crater
    pub moon_size: f32,
    /// where the moon is: degrees clockwise from the game's +z seen from above
    pub moon_azimuth: f32,
    /// and its height above the horizon (degrees)
    pub moon_elevation: f32,
    /// the lit part of its disc, 0 (new) .. 1 (full)
    pub moon_phase: f32,
    /// where the bright limb is on the disc, degrees clockwise from the top as seen
    pub moon_limb: f32,
    /// the full moon's brightness at the middle of the disc (linear radiance, before the exposure)
    pub moon_gain: f32,
    /// the relief from the height map (#630 phase 2): its heights times this, 0 = a smooth sphere, 1 = the real moon's
    /// (crater walls shaded and casting shadows near the terminator)
    pub moon_relief: f32,
    /// the stars (#630 phase 3, `stars.rs`, `shader.wgsl` `star_field`): a magnitude 0 star's brightness at its middle
    /// pixel (linear radiance, before the exposure), 0 = no stars
    pub star_gain: f32,
    /// the faintest star drawn (V magnitude) in a dark sky at the zenith; a city sky shows about 4.5, a dark site 6.5
    pub star_limit: f32,
    /// how much the stars twinkle, 0 (still) .. 1 (strongly); more towards the horizon, where the air is thicker
    pub star_twinkle: f32,
    /// how fast they twinkle (Hz)
    pub star_twinkle_speed: f32,
    /// the moon's glare: how many magnitudes a star right beside a full moon loses (times the moon's lit part)
    pub star_moon_dim: f32,
    /// how far the glare reaches (degrees from the moon, where it has dropped to 1/e)
    pub star_moon_reach: f32,
    /// the sky's orientation: where north is, degrees clockwise from the game's +z seen from above
    pub star_north: f32,
    /// the sidereal time as an angle (degrees, 15 per hour): which stars are up
    pub star_turn: f32,
    /// the latitude the sky is seen from (degrees; the pole star stands this high over north)
    pub star_latitude: f32,
}

impl Recipe {
    /// Hillaire 2020's Earth (clear day), with a sun that puts a blue sky near 0.5 in linear light at exposure 0.
    pub const BASE: Recipe = Recipe {
        sun_place: None,
        rayleigh: [5.802, 13.558, 33.1],
        rayleigh_height: 8.0,
        mie: 3.996,
        mie_absorb: [0.444, 0.444, 0.444],
        mie_height: 1.2,
        mie_g: 0.8,
        ozone: 1.0,
        albedo: [0.3, 0.3, 0.3],
        sun: 16.0,
        sun_size: 0.8,
        exposure: 0.0,
        tint: [1.0, 1.0, 1.0],
        cloud_cover: 0.45,
        cloud_base: 1500.0,
        cloud_thickness: 2500.0,
        cloud_density: 1.0,
        wind_heading: 60.0,
        wind_speed: 12.0,
        cirrus_cover: 0.35,
        cirrus_height: 8000.0,
        city_glow: [0.0; 3],
        moon_size: 0.0,
        moon_azimuth: 200.0,
        moon_elevation: 35.0,
        moon_phase: 0.8,
        moon_limb: 200.0,
        moon_gain: 6.0,
        moon_relief: 2.0,
        star_gain: 0.0,
        star_limit: 4.5,
        star_twinkle: 0.5,
        star_twinkle_speed: 1.5,
        star_moon_dim: 2.0,
        star_moon_reach: 20.0,
        star_north: 0.0,
        star_turn: 0.0,
        star_latitude: 50.0,
    };

    /// The atmosphere's part alone (the clouds at `BASE`): what the LUTs and the clear capture are built from, so a
    /// change of the clouds does not rebuild them (`render.rs` `Gpu::update_sky`). The sun's place is not in it either: the
    /// build takes the sun's direction on its own, so the build at the track's own sun keeps its key while the placed sun
    /// moves (#444 phase 7: it was rebuilt with every move).
    pub fn air(&self) -> Recipe {
        let b = Recipe::BASE;
        Recipe { sun_place: None, cloud_cover: b.cloud_cover, cloud_base: b.cloud_base, cloud_thickness: b.cloud_thickness, cloud_density: b.cloud_density, wind_heading: b.wind_heading, wind_speed: b.wind_speed, cirrus_cover: b.cirrus_cover, cirrus_height: b.cirrus_height, city_glow: b.city_glow, moon_size: b.moon_size, moon_azimuth: b.moon_azimuth, moon_elevation: b.moon_elevation, moon_phase: b.moon_phase, moon_limb: b.moon_limb, moon_gain: b.moon_gain, moon_relief: b.moon_relief, star_gain: b.star_gain, star_limit: b.star_limit, star_twinkle: b.star_twinkle, star_twinkle_speed: b.star_twinkle_speed, star_moon_dim: b.star_moon_dim, star_moon_reach: b.star_moon_reach, star_north: b.star_north, star_turn: b.star_turn, star_latitude: b.star_latitude, ..*self }
    }
}

/// The renderer's sun direction (`Look::sun_dir`: view space, z = the game's negated) for an azimuth (degrees clockwise
/// from the game's +z) and an elevation (degrees), the moon's convention (`render.rs` `moon_rows`).
pub fn sun_dir(place: [f32; 2]) -> [f32; 3] {
    let (az, el) = (place[0].to_radians(), place[1].clamp(-90.0, 90.0).to_radians());
    [az.sin() * el.cos(), el.sin(), -az.cos() * el.cos()]
}

/// #444 phase 5: `recipe` with its sun `deg` degrees under the horizon (the track's night; `render.rs` `night_of`), at the
/// recipe's own azimuth (`SunPlace`), else at azimuth 0 [design choice: the track's MYW sun is not known before the scene
/// loads, and under the horizon the azimuth only moves the faint twilight].
pub fn night_recipe(recipe: Recipe, deg: f32) -> Recipe {
    Recipe { sun_place: Some([recipe.sun_place.map_or(0.0, |p| p[0]), -deg.abs()]), ..recipe }
}

/// What a night version adds to a recipe's sky (#444 phase 5 stage B, `Recipe::night`): the moon and the stars of a track
/// that has none, their brightness as drawn (after the recipe's exposure, so a day track's dark exposure does not hide them).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NightSky {
    /// the moon's angular diameter (degrees) and brightness at full night (exposed)
    pub moon_size: f32,
    pub moon_gain: f32,
    /// a magnitude 0 star's brightness at full night (exposed)
    pub star_gain: f32,
}

impl Recipe {
    /// #444 phase 5 stage B [design choice]: the recipe's sky at a night `excess` darker than the track's own (0 = the track's
    /// own: unchanged). A track without a moon gets one of `n.moon_size` at the recipe's own place and phase (`BASE`: az 200,
    /// el 35, 0.8 lit), and one without stars `NIGHT_STARS`' sky; both fade in with `excess`. Only the drawn moon and stars read
    /// it (`render.rs` `moon_rows`, `star_rows`), not the atmosphere (`air`), so nothing is rebuilt.
    pub fn night(self, excess: f32, n: NightSky) -> Recipe {
        let e = excess.clamp(0.0, 1.0);
        if e <= 0.0 {
            return self;
        }
        let unexposed = (-self.exposure).exp2();
        let mut r = self;
        if r.moon_size.is_nan() || r.moon_size <= 0.0 {
            (r.moon_size, r.moon_gain) = (n.moon_size, n.moon_gain * e * unexposed);
        }
        if r.star_gain.is_nan() || r.star_gain <= 0.0 {
            (r.star_gain, r.star_north, r.star_turn) = (n.star_gain * e * unexposed, NIGHT_STARS.star_north, NIGHT_STARS.star_turn);
        }
        r
    }
}

impl Recipe {
    /// #444 phase 7 stage C [design choice]: a night track's sky by day, `lift` of the way (0 = the track's own look,
    /// unchanged; 1 = full day) from this recipe to `day` (`day_default`): the air, the sun, the grade and the cloud cover
    /// blend to the day's; the city's glow on the clouds, the moon and the stars fade out. The air changes, so the
    /// atmosphere is rebuilt (`render.rs` quantises `lift` to `DAY_LIFT_STEP`).
    pub fn day(self, lift: f32, day: Recipe) -> Recipe {
        let t = lift.clamp(0.0, 1.0);
        if t <= 0.0 {
            return self;
        }
        let f = |a: f32, b: f32| a + (b - a) * t;
        let f3 = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| f(a[i], b[i]));
        Recipe {
            rayleigh: f3(self.rayleigh, day.rayleigh),
            rayleigh_height: f(self.rayleigh_height, day.rayleigh_height),
            mie: f(self.mie, day.mie),
            mie_absorb: f3(self.mie_absorb, day.mie_absorb),
            mie_height: f(self.mie_height, day.mie_height),
            mie_g: f(self.mie_g, day.mie_g),
            ozone: f(self.ozone, day.ozone),
            albedo: f3(self.albedo, day.albedo),
            sun: f(self.sun, day.sun),
            sun_size: f(self.sun_size, day.sun_size),
            exposure: f(self.exposure, day.exposure),
            tint: f3(self.tint, day.tint),
            cloud_cover: f(self.cloud_cover, day.cloud_cover),
            cirrus_cover: f(self.cirrus_cover, day.cirrus_cover),
            city_glow: self.city_glow.map(|c| c * (1.0 - t)),
            moon_gain: self.moon_gain * (1.0 - t),
            star_gain: self.star_gain * (1.0 - t),
            ..self
        }
    }
}

/// #444 phase 8: the table rows RedRock's and RuhrStadt's day skies were built on before the tuned F11 saves were folded
/// into `TABLE` (their saves grade the night: a deep red and a green tint), kept so the day side looks as before.
const DAY_REDROCK: Recipe = Recipe { rayleigh: [5.8, 8.0, 12.0], mie: 40.0, mie_absorb: [2.0, 14.0, 40.0], mie_height: 2.0, mie_g: 0.7, albedo: [0.45, 0.2, 0.12], exposure: -2.0, tint: [1.6, 0.35, 0.22], cloud_cover: 0.4, cirrus_cover: 0.8, ..Recipe::BASE };
const DAY_RUHRSTADT: Recipe = Recipe { mie: 30.0, mie_absorb: [8.0, 6.0, 30.0], sun: 14.0, exposure: -2.8, tint: [0.95, 0.9, 0.4], cloud_cover: 0.6, ..Recipe::BASE };

/// #444 phase 7 stage C [design choice]: the night tracks' skies by day (`Recipe::day`; first guesses, tuned by eye in
/// stage D), index = track number - 1; a day track's is its own recipe (it never gets a day side).
const DAY_TABLE: [Option<Recipe>; 8] = [
    // 1 RedRock: its own red dust is a day sky already, a little less dark
    Some(Recipe { exposure: -1.5, ..DAY_REDROCK }),
    None,
    // 3 NeoCity: a hazy city day, a little smog
    Some(Recipe { mie: 15.0, mie_absorb: [1.0, 3.0, 8.0], mie_height: 1.0, exposure: -0.8, tint: [0.9, 0.95, 1.1], cloud_cover: 0.4, cirrus_cover: 0.3, ..Recipe::BASE }),
    None,
    None,
    None,
    // 7 RuhrStadt: its olive smog, a little lighter
    Some(Recipe { exposure: -2.0, ..DAY_RUHRSTADT }),
    // 8 Goldbridge: a grey overcast day
    Some(Recipe { rayleigh: [4.0, 9.0, 20.0], mie: 25.0, mie_absorb: [3.0, 3.0, 3.0], sun: 12.0, exposure: -1.5, tint: [0.95, 0.95, 0.95], cloud_cover: 0.65, cirrus_cover: 0.0, ..Recipe::BASE }),
];

/// The day sky `track` blends to (`Recipe::day`): the table's for a night track, else the track's own table recipe.
pub fn day_default(track: u32) -> Recipe {
    track.checked_sub(1).and_then(|i| DAY_TABLE.get(i as usize)).copied().flatten().unwrap_or_else(|| track_default(track))
}

/// REMASTER time of day, per-track tuning (#444 phase 8) [design choice, tuned by eye with the user]: what a track needs on
/// top of the global `DAY_*` / `NIGHT_*` tunables. Every field blends in by the night track's day side (`render.rs`
/// `Night::lift`), so a track's own look, a day track and a race without a time are untouched.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TimeTune {
    /// by day, the fog's start and full distance times this (1 = the track's fog)
    pub day_fog_far: f32,
    /// by day, the fog's brightness times this (1 = the track's)
    pub day_fog_bright: f32,
    /// by day, the fog's density (the haze that washes out the distance) times this (1 = the track's)
    pub day_fog_density: f32,
    /// by day, how much of the baked light's hue (the 1998 night's, white balanced over the whole world by
    /// `render.rs` `tint_balance`) is taken out of the scenery: 0 = kept, 1 = grey (shader `day_neutral`)
    pub day_neutral: f32,
}

impl TimeTune {
    pub const NONE: TimeTune = TimeTune { day_fog_far: 1.0, day_fog_bright: 1.0, day_fog_density: 1.0, day_neutral: 0.0 };
}

/// index = track number - 1
const TIME_TUNE: [TimeTune; 8] = [
    // 1 RedRock by day: its red night light turned teal by the white balance (road 54 / 61 / 57 at noon); a thinner dust
    TimeTune { day_fog_far: 1.5, day_fog_bright: 0.85, day_fog_density: 0.5, day_neutral: 0.8 },
    TimeTune::NONE,
    // 3 NeoCity by day: its night fog (dense from 100 m, lifted 1.5) turned the day into a white-blue mist, and its road
    // kept the night's blue (the road is bluer than the world's mean, so the white balance left it lavender)
    TimeTune { day_fog_far: 2.5, day_fog_bright: 0.67, day_fog_density: 0.25, day_neutral: 0.8 },
    TimeTune::NONE,
    TimeTune::NONE,
    TimeTune::NONE,
    // 7 RuhrStadt by day: its green smog stays (the track's character), a little further out
    TimeTune { day_fog_far: 1.5, day_fog_bright: 1.0, day_fog_density: 0.7, day_neutral: 0.8 },
    // 8 Goldbridge by day: the road turned purple (38 / 32 / 35 at noon); a clearer overcast
    TimeTune { day_fog_far: 2.0, day_fog_bright: 0.85, day_fog_density: 0.6, day_neutral: 0.8 },
];

/// The per-track time-of-day tuning of `track` (`TimeTune::NONE` for an unknown track).
pub fn time_tune(track: u32) -> TimeTune {
    track.checked_sub(1).and_then(|i| TIME_TUNE.get(i as usize)).copied().unwrap_or(TimeTune::NONE)
}

/// `sun_dir` inverted: [azimuth 0..360, elevation] in degrees of a direction.
pub fn sun_place(dir: [f32; 3]) -> [f32; 2] {
    let d = glam::Vec3::from(dir).normalize_or(glam::Vec3::Y);
    [d.x.atan2(-d.z).to_degrees().rem_euclid(360.0), d.y.clamp(-1.0, 1.0).asin().to_degrees()]
}

motor_tune::tunable! {
    /// Time of day: the sun's declination (degrees; + = northern summer): how high the noon sun stands and how deep the
    /// midnight sun sinks.
    /// range: -23.5..23.5
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_DECLINATION: f32 = 15.0;
    /// Time of day: how far noon stands at least above the track's own sun (degrees).
    /// range: 0..30
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_NOON_MARGIN: f32 = 5.0;
}

/// REMASTER time of day [design choice]: where a track is, the coordinates of the place its loading screen names
/// (`Location`, docs/track-locations.md; the game's data holds only the name) and that place's time zone.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// degrees north
    pub latitude: f32,
    /// degrees east
    pub longitude: f32,
    /// the clock's standard time, hours ahead of Greenwich
    pub zone: f32,
}

impl Place {
    /// An unknown track: 45 degrees north, noon at 12.
    pub const DEFAULT: Place = Place { latitude: 45.0, longitude: 0.0, zone: 0.0 };

    /// The clock's hour at solar noon, from how far the place lies from its zone's meridian (standard time all year; no
    /// summer time and no equation of time, APPROX).
    pub fn noon(&self) -> f32 {
        12.0 + self.zone - self.longitude / 15.0
    }
}

/// index = track number - 1
const PLACES: [Place; 8] = [
    // 1 RedRock: Arizona, USA
    Place { latitude: 34.29, longitude: -111.66, zone: -7.0 },
    // 2 NolbyHills: Sundsvall, Sweden
    Place { latitude: 62.39, longitude: 17.31, zone: 1.0 },
    // 3 NeoCity: California, USA
    Place { latitude: 37.17, longitude: -119.45, zone: -8.0 },
    // 4 Atlantika: Bretagne, France
    Place { latitude: 48.20, longitude: -2.93, zone: 1.0 },
    // 5 OkkunSpeedway: Texas, USA
    Place { latitude: 31.25, longitude: -99.25, zone: -6.0 },
    // 6 Olympos: Crete, Greece
    Place { latitude: 35.24, longitude: 24.81, zone: 2.0 },
    // 7 RuhrStadt: Hessen, Germany
    Place { latitude: 50.65, longitude: 9.16, zone: 1.0 },
    // 8 Goldbridge: Minnesota, USA
    Place { latitude: 46.28, longitude: -94.31, zone: -6.0 },
];

/// Where `track` is (`Place::DEFAULT` for an unknown track).
pub fn place(track: u32) -> Place {
    track.checked_sub(1).and_then(|i| PLACES.get(i as usize)).copied().unwrap_or(Place::DEFAULT)
}

/// REMASTER time of day (#444 phase 7) [design choice]: a track's day, the sun's path through the sky at the track's place
/// (`Place`), turned to pass through the track's own (MYW) sun: the sun is a star of declination `declination` seen from
/// `latitude` with north at azimuth `north` (the stars' frame, `stars::world_from_equatorial`), highest at the clock hour
/// `noon`, and the track's own sun is where it stands at `own_hour` (on the afternoon side). So the time `own_hour` is the
/// track as it is drawn today. The coordinates say nothing about which way the track faces: `north` comes from the own
/// sun. Where that sun stands higher than the sun ever would at the place, `latitude` is lowered until noon clears it
/// (`DAY_NOON_MARGIN`). A night track's arc passes its own azimuth at the twilight whose night is the track's darkness
/// (#444 phase 7 stage C, `render.rs` `day_anchor`), so its own hour is an evening and the hours before it are daylight.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DayArc {
    pub latitude: f32,
    pub declination: f32,
    pub north: f32,
    pub noon: f32,
    pub own_hour: f32,
}

/// [north, east, up] of a star at declination `dec` and hour angle `h` (degrees) seen from latitude `lat` (`stars.rs`).
fn arc_local(lat: f32, dec: f32, h: f32) -> [f32; 3] {
    let (l, d, h) = (lat.to_radians(), dec.to_radians(), h.to_radians());
    [l.cos() * d.sin() - l.sin() * d.cos() * h.cos(), -d.cos() * h.sin(), l.sin() * d.sin() + l.cos() * d.cos() * h.cos()]
}

impl DayArc {
    /// The arc at `place` through the day's anchor `own` ([azimuth, elevation], `sun_place`; `render.rs` `day_anchor`) at
    /// the F11 `DAY_*` values.
    pub fn of(own: [f32; 2], place: Place) -> DayArc {
        DayArc::fit(own, place, DAY_DECLINATION.get(), DAY_NOON_MARGIN.get())
    }

    pub fn fit(own: [f32; 2], place: Place, declination: f32, margin: f32) -> DayArc {
        let dec = declination.clamp(-23.5, 23.5);
        // noon stands at 90 - lat + dec: low enough a latitude to clear the track's own sun by the margin
        let lat = place.latitude.min(90.0 + dec - own[1] - margin.max(0.0)).clamp(0.0, 89.0);
        let (l, d) = (lat.to_radians(), dec.to_radians());
        let c = ((own[1].to_radians().sin() - l.sin() * d.sin()) / (l.cos() * d.cos()).max(1e-6)).clamp(-1.0, 1.0);
        let h = c.acos().to_degrees();
        let [n, e, _] = arc_local(lat, dec, h);
        let north = (own[0] - e.atan2(n).to_degrees()).rem_euclid(360.0);
        let noon = place.noon();
        DayArc { latitude: lat, declination: dec, north, noon, own_hour: (noon + h / 15.0).rem_euclid(24.0) }
    }

    /// The sun's [azimuth, elevation] (degrees, `sun_dir`'s convention) at `hour` (0..24, any value wraps).
    pub fn sun(&self, hour: f32) -> [f32; 2] {
        let [n, e, u] = arc_local(self.latitude, self.declination, (hour - self.noon) * 15.0);
        let el = u.clamp(-1.0, 1.0).asin().to_degrees();
        [(self.north + e.atan2(n).to_degrees()).rem_euclid(360.0), el]
    }

    /// The stars' sidereal turn at `hour`: the recipe's turn at the track's own hour, 15 degrees an hour.
    pub fn star_turn(&self, turn: f32, hour: f32) -> f32 {
        (turn + (hour - self.own_hour) * 15.0).rem_euclid(360.0)
    }

    /// `sun` inverted for the height: the hour (0..24) the sun stands at elevation `el` (degrees), in the morning or the
    /// evening; None when the sun never reaches that height on this arc (or never sinks to it).
    pub fn hour_at(&self, el: f32, morning: bool) -> Option<f32> {
        let (l, d) = (self.latitude.to_radians(), self.declination.to_radians());
        let c = (el.to_radians().sin() - l.sin() * d.sin()) / (l.cos() * d.cos()).max(1e-6);
        if !(-1.0..=1.0).contains(&c) {
            return None;
        }
        let h = c.acos().to_degrees() / 15.0;
        Some((if morning { self.noon - h } else { self.noon + h }).rem_euclid(24.0))
    }
}

motor_tune::tunable! {
    /// Time of day presets: how high the morning sun stands at Dawn (degrees).
    /// range: -6..20
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_DAWN_EL: f32 = 5.0;
    /// Time of day presets: how high the evening sun stands at Dusk (degrees; below 0 = after sunset, the twilight). The
    /// user's pick of 2026-11-29: just before sunset (at -2 the night had set in, Atlantika and OkkunSpeedway nearly black).
    /// range: -12..20
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_DUSK_EL: f32 = 2.0;
    /// Time of day presets: how deep the evening sun stands at Night (degrees; the solar midnight where it never sinks
    /// that far).
    /// range: -40..-6
    /// unit: degrees
    /// area: Graphics/Time of day
    DAY_NIGHT_EL: f32 = -18.0;
}

/// REMASTER time of day presets (#444 phase 8) [design choice, the user's 2026-11-29]: a time picked by the sun's height
/// on the track's own day (`DayArc`), so every track's Dawn is the same kind of light whatever its place and clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DayPreset {
    /// the morning sun `DAY_DAWN_EL` up
    Dawn,
    /// solar noon
    Noon,
    /// the evening sun at `DAY_DUSK_EL` (just before sunset)
    Dusk,
    /// the evening sun at `DAY_NIGHT_EL`, else the solar midnight
    Night,
}

impl DayPreset {
    pub const ALL: [DayPreset; 4] = [DayPreset::Dawn, DayPreset::Noon, DayPreset::Dusk, DayPreset::Night];
    const NAMES: [&'static str; 4] = ["dawn", "noon", "dusk", "night"];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    pub fn parse(s: &str) -> Option<DayPreset> {
        Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| Self::ALL[i])
    }

    /// The clock hour (0..24) of this preset on `arc`. A height the sun never reaches falls back to noon - 6 h (Dawn),
    /// noon + 6 h (Dusk) or the solar midnight (Night).
    pub fn hour(self, arc: &DayArc) -> f32 {
        match self {
            DayPreset::Dawn => arc.hour_at(DAY_DAWN_EL.get(), true).unwrap_or(arc.noon - 6.0),
            DayPreset::Noon => arc.noon,
            DayPreset::Dusk => arc.hour_at(DAY_DUSK_EL.get(), false).unwrap_or(arc.noon + 6.0),
            DayPreset::Night => arc.hour_at(DAY_NIGHT_EL.get(), false).unwrap_or(arc.noon + 12.0),
        }
        .rem_euclid(24.0)
    }
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe::BASE
    }
}

/// #630 phase 3 [design choice]: the night tracks' stars (NeoCity, Goldbridge): a city sky (to magnitude 4.5) seen from 50
/// degrees north, turned so Orion rises just left of NeoCity's moon in the start's chase view (Betelgeuse at az 6, el 21;
/// Rigel at az 25, el 15; the moon walks the ecliptic, which passes Orion). Goldbridge's dark overcast (#439 phase 4) shows
/// only a few faint ones in its gaps (the shader fades stars by the sky's brightness).
const NIGHT_STARS: Recipe = Recipe { star_gain: 6.0, star_north: 262.0, star_turn: 23.0, ..Recipe::BASE };

/// The code defaults per track (index = track number - 1), tuned in #439 phase 4 [design choice] against the Classic bands
/// (`reference_materials/classic-sky-domes.png`: their colour at the top and just above the horizon) from aimed shots at
/// `--sky-time 60`. Each track's sun stays where the track has it, so a mood the band paints with a low sun (Okkun's sunset)
/// is a dark sky over a gold haze. Exposure darkens the drawn sky and the fog, not the cars' ambient light.
const TABLE: [Recipe; 8] = [
    // 1 RedRock: red dust: a thick low haze that drinks the blue, a strong red grade, streaks of cirrus
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track01.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { sun_place: Some([280.0, 13.0]), rayleigh: [5.8, 8.0, 12.0], mie: 40.0, mie_absorb: [2.0, 14.0, 40.0], mie_height: 2.0, mie_g: 0.7, ozone: 0.0, albedo: [0.45, 0.20000006, 0.11999999], sun: 25.0, exposure: -2.0, tint: [0.33355352, 0.034691464, 0.034691464], cloud_cover: 0.58, cloud_base: 500.0, wind_speed: 23.0, cirrus_cover: 0.8, ..Recipe::BASE },
    // 2 NolbyHills: the clear day (the car-look reference)
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track02.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { sun_place: Some([300.0, 68.0]), albedo: [0.20679092, 0.20679092, 0.20679092], tint: [0.7066547, 0.53216964, 0.37214807], wind_speed: 25.0, ..Recipe::BASE },
    // 3 NeoCity: night (the track's sun sits on the horizon): a navy sky, no disc, cloud bases lit violet by the city's
    // signs, a gibbous moon above the start straight (#630: the chase camera at the start looks along az 32 and sees sky
    // up to about 25 degrees; the bright limb faces the track's sun, az 159 on the horizon). The moon and the stars keep
    // their #630 brightness (they were tuned at exposure -1)
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track03.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { rayleigh: [7.0, 8.0, 10.0], rayleigh_height: 20.0, mie_g: 0.95, ozone: 0.4, albedo: [0.079338044, 0.079338044, 0.079338044], sun: 0.0, sun_size: 0.0, tint: [0.0, 0.0147375595, 0.07673986], cloud_cover: 0.4, cloud_thickness: 2300.0, cloud_density: 0.5, cirrus_cover: 0.2, city_glow: [0.03, 0.03, 0.03], moon_size: 9.0, moon_elevation: 19.0, moon_limb: 60.0, moon_gain: 3.0, star_gain: 3.0, star_north: 262.0, star_turn: 23.0, ..Recipe::BASE },
    // 4 Atlantika: deep blue above a warm low haze
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track04.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { rayleigh: [3.0, 15.0, 76.0], rayleigh_height: 1.5, mie: 0.0, mie_absorb: [0.5, 10.0, 40.0], mie_height: 5.3, mie_g: 0.75, ozone: 4.0, albedo: [1.0, 0.51077515, 0.12286931], exposure: -1.2, tint: [1.0, 0.8701963, 0.8340625], cloud_cover: 0.4, ..Recipe::BASE },
    // 5 OkkunSpeedway: the band's sunset with the track's high sun: a dusky purple-grey sky, dark clouds, a gold haze
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track05.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { sun_place: Some([225.0, 8.0]), rayleigh: [4.0, 7.0, 31.0], mie: 34.0, mie_absorb: [3.0, 5.0, 28.0], mie_height: 0.8, albedo: [0.8011991, 0.7761047, 0.7761047], exposure: -2.5, tint: [1.0, 0.5581276, 0.39582384], cloud_cover: 0.46, cloud_base: 500.0, cloud_thickness: 900.0, cloud_density: 0.9, cirrus_cover: 0.7, ..Recipe::BASE },
    // 6 Olympos: blue above a gold horizon, small clouds
    Recipe { mie: 20.0, mie_absorb: [0.5, 8.0, 30.0], mie_height: 0.7, exposure: -0.5, tint: [1.3, 1.0, 0.7], cloud_cover: 0.25, ..Recipe::BASE },
    // 7 RuhrStadt: a dark olive smog under a broken deck (the green of its fog is the track's fog file, `fog.rs`)
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track07.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { sun_place: Some([41.0, 21.0]), mie: 30.0, mie_absorb: [8.0, 6.0, 30.0], albedo: [0.0052511925, 0.05021894, 0.0022997984], sun: 15.0, sun_size: 0.0, exposure: -2.8, tint: [0.0404512, 0.19067909, 0.037929967], cloud_cover: 0.52, cloud_base: 500.0, cloud_thickness: 3200.0, wind_speed: 25.0, moon_size: 7.0, moon_azimuth: 41.0, moon_elevation: 21.0, moon_limb: 76.0, moon_gain: 13.0, moon_relief: 2.9, ..Recipe::BASE },
    // 8 Goldbridge: a dark charcoal overcast with lighter patches, faintly lit by the city
    // (#444 phase 8: the values are the tuned F11 save, remaster/sky/track08.sky of 2026-11-23; where they differ from the words
    // above, the save is the look)
    Recipe { sun_place: Some([145.0, 22.0]), rayleigh: [2.9, 6.8, 16.6], mie: 30.0, mie_absorb: [4.0, 4.0, 4.0], mie_height: 0.3, mie_g: 0.81, albedo: [0.0, 0.0, 0.0], sun: 13.0, sun_size: 0.0, exposure: -5.0, tint: [1.0, 0.8924108, 0.6157528], cloud_cover: 0.55, cloud_base: 500.0, cloud_thickness: 1600.0, cloud_density: 1.1, wind_speed: 20.0, cirrus_cover: 0.0, city_glow: [0.45, 0.45, 0.42], moon_azimuth: 140.0, moon_elevation: 22.0, moon_limb: 64.0, star_gain: 6.0, star_north: 262.0, star_turn: 23.0, ..Recipe::BASE },
];

/// The table's recipe for `track` (`BASE` for an unknown track).
pub fn track_default(track: u32) -> Recipe {
    track.checked_sub(1).and_then(|i| TABLE.get(i as usize)).copied().unwrap_or_default()
}

pub fn path(root: &Path, track: u32) -> PathBuf {
    root.join(format!("remaster/sky/track{track:02}.sky"))
}

/// The recipe of `track`: the table, then the keys of its file. Problems are reported.
pub fn load(root: &Path, track: u32) -> Recipe {
    let base = track_default(track);
    let p = path(root, track);
    let Ok(text) = std::fs::read_to_string(&p) else { return base };
    let (r, warnings) = from_text(&text, base);
    for w in warnings {
        log::warn!(target: "render", "{}: {w}", p.display());
    }
    r
}

/// `Key value` lines over `base`; `#` starts a comment. `Rayleigh`, `MieAbsorb`, `Albedo`, `Tint` and `CityGlow` take `R G B`,
/// `SunPlace` takes `AZIMUTH ELEVATION` (#635), every other key one number. A file from before the clouds (no `Cloud...` /
/// `Wind...` / `Cirrus...` lines), the moon (`Moon...`) or the stars (`Star...`) keeps the table's; one without `SunPlace` the
/// track's own sun.
pub fn from_text(text: &str, base: Recipe) -> (Recipe, Vec<String>) {
    let (mut r, mut warnings) = (base, Vec::new());
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let key = it.next().unwrap_or("").to_ascii_lowercase();
        let vals: Vec<f32> = it.filter_map(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).collect();
        let three = (vals.len() >= 3).then(|| [vals[0], vals[1], vals[2]]);
        let rgb = match key.as_str() {
            "rayleigh" => Some(&mut r.rayleigh),
            "mieabsorb" => Some(&mut r.mie_absorb),
            "albedo" => Some(&mut r.albedo),
            "tint" => Some(&mut r.tint),
            "cityglow" => Some(&mut r.city_glow),
            _ => None,
        };
        if key == "sunplace" {
            match vals[..] {
                [az, el, ..] => r.sun_place = Some([az, el]),
                _ => warnings.push(format!("line {}: '{line}' needs AZIMUTH ELEVATION", n + 1)),
            }
            continue;
        }
        if let Some(slot) = rgb {
            match three {
                Some(c) => *slot = c,
                None => warnings.push(format!("line {}: '{line}' needs R G B", n + 1)),
            }
            continue;
        }
        let slot = match key.as_str() {
            "rayleighheight" => &mut r.rayleigh_height,
            "mie" => &mut r.mie,
            "mieheight" => &mut r.mie_height,
            "mieg" => &mut r.mie_g,
            "ozone" => &mut r.ozone,
            "sun" => &mut r.sun,
            "sunsize" => &mut r.sun_size,
            "exposure" => &mut r.exposure,
            "cloudcover" => &mut r.cloud_cover,
            "cloudbase" => &mut r.cloud_base,
            "cloudthickness" => &mut r.cloud_thickness,
            "clouddensity" => &mut r.cloud_density,
            "windheading" => &mut r.wind_heading,
            "windspeed" => &mut r.wind_speed,
            "cirruscover" => &mut r.cirrus_cover,
            "cirrusheight" => &mut r.cirrus_height,
            "moonsize" => &mut r.moon_size,
            "moonazimuth" => &mut r.moon_azimuth,
            "moonelevation" => &mut r.moon_elevation,
            "moonphase" => &mut r.moon_phase,
            "moonlimb" => &mut r.moon_limb,
            "moongain" => &mut r.moon_gain,
            "moonrelief" => &mut r.moon_relief,
            "stargain" => &mut r.star_gain,
            "starlimit" => &mut r.star_limit,
            "startwinkle" => &mut r.star_twinkle,
            "startwinklespeed" => &mut r.star_twinkle_speed,
            "starmoondim" => &mut r.star_moon_dim,
            "starmoonreach" => &mut r.star_moon_reach,
            "starnorth" => &mut r.star_north,
            "starturn" => &mut r.star_turn,
            "starlatitude" => &mut r.star_latitude,
            _ => {
                warnings.push(format!("line {}: unknown key {key}", n + 1));
                continue;
            }
        };
        match vals.first() {
            Some(&v) => *slot = v,
            None => warnings.push(format!("line {}: '{line}' needs a number", n + 1)),
        }
    }
    (r, warnings)
}

pub fn to_text(r: &Recipe) -> String {
    let c = |c: [f32; 3]| format!("{} {} {}", c[0], c[1], c[2]);
    format!(
        "# Motorhead sky v1 (#439; scattering per Mm, heights in km; clouds in m, m/s, degrees; moon and stars in degrees)\nRayleigh {}\nRayleighHeight {}\nMie {}\nMieAbsorb {}\nMieHeight {}\nMieG {}\nOzone {}\nAlbedo {}\nSun {}\nSunSize {}\nExposure {}\nTint {}\nCloudCover {}\nCloudBase {}\nCloudThickness {}\nCloudDensity {}\nWindHeading {}\nWindSpeed {}\nCirrusCover {}\nCirrusHeight {}\nCityGlow {}\nMoonSize {}\nMoonAzimuth {}\nMoonElevation {}\nMoonPhase {}\nMoonLimb {}\nMoonGain {}\nMoonRelief {}\nStarGain {}\nStarLimit {}\nStarTwinkle {}\nStarTwinkleSpeed {}\nStarMoonDim {}\nStarMoonReach {}\nStarNorth {}\nStarTurn {}\nStarLatitude {}\n",
        c(r.rayleigh),
        r.rayleigh_height,
        r.mie,
        c(r.mie_absorb),
        r.mie_height,
        r.mie_g,
        r.ozone,
        c(r.albedo),
        r.sun,
        r.sun_size,
        r.exposure,
        c(r.tint),
        r.cloud_cover,
        r.cloud_base,
        r.cloud_thickness,
        r.cloud_density,
        r.wind_heading,
        r.wind_speed,
        r.cirrus_cover,
        r.cirrus_height,
        c(r.city_glow),
        r.moon_size,
        r.moon_azimuth,
        r.moon_elevation,
        r.moon_phase,
        r.moon_limb,
        r.moon_gain,
        r.moon_relief,
        r.star_gain,
        r.star_limit,
        r.star_twinkle,
        r.star_twinkle_speed,
        r.star_moon_dim,
        r.star_moon_reach,
        r.star_north,
        r.star_turn,
        r.star_latitude
    ) + &r.sun_place.map(|[az, el]| format!("SunPlace {az} {el}\n")).unwrap_or_default()
}

pub fn save(root: &Path, track: u32, r: &Recipe) -> std::io::Result<PathBuf> {
    let p = path(root, track);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, to_text(r))?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #444 phase 7: the sun's place is not part of the atmosphere's key (the build at the track's own sun keeps it)
    #[test]
    fn air_ignores_the_placed_sun() {
        let r = track_default(2);
        assert_eq!(Recipe { sun_place: Some([120.0, 30.0]), ..r }.air(), r.air());
    }

    /// #444 phase 7: the day arc passes through the track's own sun at its own hour (afternoon), noon is its highest,
    /// midnight is full night (under `render.rs` `NIGHT_SUN_FULL`), and a night track's twilight anchor has a day before it
    #[test]
    fn day_arc_passes_the_track_sun() {
        let close = |a: [f32; 2], b: [f32; 2]| {
            let daz = (a[0] - b[0] + 540.0).rem_euclid(360.0) - 180.0;
            daz.abs() < 0.05 && (a[1] - b[1]).abs() < 0.05
        };
        for own in [[305.0, 16.0], [40.0, 8.0], [180.0, 13.0], [250.0, 21.0], [10.0, 22.0], [90.0, 68.0], [159.0, 0.0], [300.0, 45.0]] {
            let arc = DayArc::fit(own, Place::DEFAULT, 15.0, 5.0);
            assert!(close(arc.sun(arc.own_hour), own), "{own:?}: {:?} at {}", arc.sun(arc.own_hour), arc.own_hour);
            assert!((12.0..24.0).contains(&arc.own_hour), "{own:?} {}", arc.own_hour);
            let noon = arc.sun(12.0)[1];
            assert!(noon >= own[1] + 5.0 - 1e-3, "{own:?} noon {noon}");
            for h in 0..24 {
                assert!(arc.sun(h as f32)[1] <= noon + 1e-3);
            }
            assert!(arc.sun(0.0)[1] <= -9.0, "{own:?} midnight {}", arc.sun(0.0)[1]);
            // the morning rises, the evening sets
            assert!(arc.sun(9.0)[1] > arc.sun(7.0)[1] && arc.sun(17.0)[1] > arc.sun(19.0)[1]);
        }
        // #444 phase 7 stage C: a night track's anchor is a twilight under the horizon: its own hour is an evening and its
        // noon a real day
        for own in [[159.0, -7.0], [17.0, -2.7], [300.0, -1.9]] {
            let arc = DayArc::fit(own, Place::DEFAULT, 15.0, 5.0);
            assert!(close(arc.sun(arc.own_hour), own), "{own:?}");
            assert!((18.0..23.0).contains(&arc.own_hour), "{own:?} {}", arc.own_hour);
            assert!(arc.sun(12.0)[1] >= 55.0, "{own:?} noon {}", arc.sun(12.0)[1]);
        }
        // the stars turn 15 degrees an hour from the recipe's turn at the own hour
        let arc = DayArc::fit([305.0, 16.0], Place::DEFAULT, 15.0, 5.0);
        assert!((arc.star_turn(23.0, arc.own_hour) - 23.0).abs() < 1e-3);
        assert!((arc.star_turn(23.0, arc.own_hour + 2.0) - 53.0).abs() < 1e-3);
    }

    /// each track's day is its place's: its latitude, noon by its longitude and zone, full night at the solar midnight,
    /// and the own sun still on the arc; a sun higher than the place's noon lowers the latitude
    #[test]
    fn day_arc_at_the_tracks_place() {
        let noons = [12.444, 11.846, 11.963, 13.195, 12.617, 12.346, 12.389, 12.287];
        // the tracks' MYW suns; the night tracks' (1, 3, 7, 8) at their twilight
        let owns = [[223.2, -2.0], [305.0, 16.0], [159.1, -7.0], [144.6, 37.0], [225.0, 35.0], [305.0, 16.0], [109.9, -3.0], [135.0, -3.0]];
        for (track, (own, noon)) in (1..).zip(owns.into_iter().zip(noons)) {
            let p = place(track);
            let arc = DayArc::fit(own, p, 15.0, 5.0);
            assert!((arc.noon - noon).abs() < 1e-3, "track {track}: noon {}", arc.noon);
            assert_eq!(arc.latitude, p.latitude, "track {track}");
            let top = arc.sun(arc.noon)[1];
            assert!((top - (90.0 - p.latitude + 15.0)).abs() < 0.05, "track {track}: noon height {top}");
            assert!(arc.sun(arc.noon - 1.0)[1] < top && arc.sun(arc.noon + 1.0)[1] < top);
            assert!(arc.sun(arc.noon + 12.0)[1] <= -9.0, "track {track}: midnight {}", arc.sun(arc.noon + 12.0)[1]);
            let at = arc.sun(arc.own_hour);
            assert!((at[0] - own[0]).abs() < 0.05 && (at[1] - own[1]).abs() < 0.05, "track {track}: {at:?}");
        }
        // NolbyHills with a sun placed at 68 degrees: above anything at 62 north
        let arc = DayArc::fit([300.0, 68.0], place(2), 15.0, 5.0);
        assert!((arc.latitude - 32.0).abs() < 1e-3 && (arc.noon - 11.846).abs() < 1e-3, "{arc:?}");
        assert_eq!(place(0), Place::DEFAULT);
        assert_eq!(place(99).noon(), 12.0);
    }

    /// #444 phase 8: the per-track time-of-day tuning: only the tuned tracks differ from `NONE` (whose values change nothing:
    /// the fog's distances and brightness times 1, no hue taken out)
    #[test]
    fn time_tune_only_where_tuned() {
        assert_eq!(TimeTune::NONE, TimeTune { day_fog_far: 1.0, day_fog_bright: 1.0, day_fog_density: 1.0, day_neutral: 0.0 });
        let tuned: Vec<u32> = (1..=8).filter(|&t| time_tune(t) != TimeTune::NONE).collect();
        assert_eq!(tuned, [1, 3, 7, 8]);
        assert_eq!(time_tune(0), TimeTune::NONE);
        assert_eq!(time_tune(99), TimeTune::NONE);
        let neo = time_tune(3);
        assert!(neo.day_fog_far > 1.0 && neo.day_fog_bright < 1.0 && neo.day_fog_density < 1.0 && (0.0..=1.0).contains(&neo.day_neutral));
    }

    /// #444 phase 8: the presets stand at their sun heights on every track's day (the tracks' own suns as in
    /// `day_arc_at_the_tracks_place`, the night tracks' at their twilight, NolbyHills also with its `SunPlace` 68), in the
    /// order of the day, and Night is full night (under `render.rs` `NIGHT_SUN_FULL` -9 and the night tracks' six degrees
    /// below their own twilight, `NIGHT_SIDE_MIN`)
    #[test]
    fn presets_stand_at_their_sun_heights() {
        let owns = [[223.2, -2.0], [305.0, 16.0], [159.1, -7.0], [144.6, 37.0], [225.0, 35.0], [305.0, 16.0], [109.9, -3.0], [135.0, -3.0]];
        let arcs = (1..=8).zip(owns).map(|(t, own)| (t, own, DayArc::fit(own, place(t), 15.0, 5.0))).chain([(2, [300.0, 68.0], DayArc::fit([300.0, 68.0], place(2), 15.0, 5.0))]);
        let after = |a: f32, b: f32| (b - a).rem_euclid(24.0);
        for (track, own, arc) in arcs {
            for (el, morning) in [(5.0, true), (-2.0, false), (-18.0, false), (30.0, true), (30.0, false)] {
                // NolbyHills at its own 62 north: the summer sun sinks to -12.6 only (Night is then the solar midnight)
                let Some(h) = arc.hour_at(el, morning) else {
                    assert!(el == -18.0 && arc.sun(arc.noon + 12.0)[1] > -18.0, "track {track}: no hour at {el}");
                    continue;
                };
                assert!((arc.sun(h)[1] - el).abs() < 0.01, "track {track}: {el} at {h} is {}", arc.sun(h)[1]);
                assert_eq!(h < arc.noon, morning, "track {track}: {el} at {h}");
            }
            assert_eq!(arc.hour_at(arc.sun(arc.noon)[1] + 1.0, true), None);
            let [dawn, noon, dusk, night] = DayPreset::ALL.map(|p| p.hour(&arc));
            assert_eq!(noon, arc.noon.rem_euclid(24.0));
            assert!(after(dawn, noon) < 12.0 && after(noon, dusk) < 12.0 && after(dusk, night) < 12.0, "track {track}: {dawn} {noon} {dusk} {night}");
            let deep = arc.sun(night)[1];
            assert!(deep <= -9.0 && deep <= own[1].min(0.0) - 6.0, "track {track}: night at {deep}");
        }
        // a sun that never sinks to -18 (62 north, its summer) falls back to the solar midnight
        let arc = DayArc::fit([305.0, 16.0], Place { latitude: 70.0, ..place(2) }, 15.0, 5.0);
        assert_eq!(arc.hour_at(-18.0, false), None);
        assert!((DayPreset::Night.hour(&arc) - (arc.noon + 12.0).rem_euclid(24.0)).abs() < 1e-4);
        assert_eq!(DayPreset::parse("Dusk"), Some(DayPreset::Dusk));
        assert!(DayPreset::ALL.iter().all(|&p| DayPreset::parse(p.name()) == Some(p)));
        assert_eq!(DayPreset::parse("noonish"), None);
    }

    /// #444 phase 5 stage B: a night version adds a moon and stars where a track has none, fading in, at a brightness as
    /// drawn that does not depend on the track's exposure; a track with its own keeps them
    #[test]
    fn night_adds_moon_and_stars() {
        let n = NightSky { moon_size: 6.0, moon_gain: 3.0, star_gain: 3.0 };
        let day = track_default(2);
        assert_eq!(day.night(0.0, n), day);
        let full = day.night(1.0, n);
        assert_eq!((full.moon_size, full.moon_gain, full.star_gain), (6.0, 3.0, 3.0));
        assert_eq!(full.air(), day.air());
        let dusk = track_default(6).night(0.5, n);
        assert!((dusk.moon_gain * dusk.exposure.exp2() - 1.5).abs() < 1e-5 && (dusk.star_gain * dusk.exposure.exp2() - 1.5).abs() < 1e-5);
        let neo = track_default(3);
        let r = neo.night(1.0, n);
        assert_eq!((r.moon_size, r.moon_gain, r.star_gain), (neo.moon_size, neo.moon_gain, neo.star_gain));
    }

    /// #444 phase 7 stage C: a night track by day blends its air to the day's and fades the city glow, moon and stars; at
    /// lift 0 it is its own recipe, and a day track's day is its own
    #[test]
    fn day_blends_to_the_day_recipe() {
        let neo = track_default(3);
        let day = day_default(3);
        assert_eq!(neo.day(0.0, day), neo);
        let full = neo.day(1.0, day);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(full.sun, day.sun) && near(full.exposure, day.exposure) && near(full.mie, day.mie) && (0..3).all(|i| near(full.tint[i], day.tint[i]) && near(full.rayleigh[i], day.rayleigh[i])));
        assert_eq!((full.moon_gain, full.star_gain, full.city_glow), (0.0, 0.0, [0.0; 3]));
        assert_eq!(full.moon_size, neo.moon_size);
        let half = neo.day(0.5, day);
        assert!((half.sun - (neo.sun + day.sun) / 2.0).abs() < 1e-5 && (half.star_gain - neo.star_gain / 2.0).abs() < 1e-5);
        assert_eq!(day_default(2), track_default(2));
    }

    #[test]
    fn round_trip() {
        let r = Recipe {
            sun_place: Some([212.5, 17.25]),
            rayleigh: [1.5, 2.25, 3.0],
            rayleigh_height: 7.5,
            mie: 12.0,
            mie_absorb: [0.5, 1.0, 2.0],
            mie_height: 1.5,
            mie_g: 0.7,
            ozone: 0.5,
            albedo: [0.4, 0.3, 0.2],
            sun: 18.0,
            sun_size: 1.25,
            exposure: -0.5,
            tint: [1.1, 0.9, 0.8],
            cloud_cover: 0.7,
            cloud_base: 1200.0,
            cloud_thickness: 1800.0,
            cloud_density: 1.5,
            wind_heading: 135.0,
            wind_speed: 7.5,
            cirrus_cover: 0.6,
            cirrus_height: 9500.0,
            city_glow: [0.25, 0.125, 0.5],
            moon_size: 4.5,
            moon_azimuth: 120.0,
            moon_elevation: 20.0,
            moon_phase: 0.3,
            moon_limb: 45.0,
            moon_gain: 3.5,
            moon_relief: 1.5,
            star_gain: 3.0,
            star_limit: 5.5,
            star_twinkle: 0.25,
            star_twinkle_speed: 3.0,
            star_moon_dim: 1.5,
            star_moon_reach: 12.0,
            star_north: 90.0,
            star_turn: 200.0,
            star_latitude: -33.0,
        };
        let (s, w) = from_text(&to_text(&r), Recipe::BASE);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(r, s);
        for track in 1..=8 {
            let t = track_default(track);
            assert_eq!(from_text(&to_text(&t), Recipe::BASE).0, t, "track {track}");
        }
    }

    #[test]
    fn sun_place_round_trip() {
        for place in [[0.0, 45.0], [90.0, 10.0], [212.5, -5.0], [359.0, 80.0]] {
            let back = sun_place(sun_dir(place));
            assert!((back[0] - place[0]).abs() < 1e-3 && (back[1] - place[1]).abs() < 1e-3, "{place:?} -> {back:?}");
        }
        // azimuth 0 is the game's +z, the renderer's -z
        let d = sun_dir([0.0, 0.0]);
        assert!(d[2] < -0.999, "{d:?}");
        let (r, w) = from_text("SunPlace 120\n", Recipe::BASE);
        assert_eq!((r.sun_place, w.len()), (None, 1));
        assert!(!to_text(&Recipe::BASE).contains("SunPlace"));
    }

    #[test]
    fn partial_file_keeps_table() {
        let (r, w) = from_text("Mie 9 # thicker\nBogus 1\nTint 1\nSunSize 0\n", track_default(1));
        assert_eq!(r.mie, 9.0);
        assert_eq!(r.sun_size, 0.0);
        assert_eq!(r.tint, track_default(1).tint);
        assert_eq!(r.mie_absorb, track_default(1).mie_absorb);
        assert_eq!(w.len(), 2, "{w:?}");
        assert_eq!(track_default(99), Recipe::BASE);
    }

    #[test]
    fn clouds_load_and_stay_out_of_the_air() {
        // a phase 1 file has no cloud lines: the track's table keeps them
        let (r, w) = from_text("Mie 9\nSun 12\n", track_default(8));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((r.cloud_cover, r.wind_speed), (track_default(8).cloud_cover, track_default(8).wind_speed));
        let (r, w) = from_text("CloudCover 0.2\nCloudBase 900\nWindHeading 270\nCirrusCover 0.1\nCirrusHeight 7000\nCityGlow 0.5 0.25 0.125\n", Recipe::BASE);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((r.cloud_cover, r.cloud_base, r.wind_heading), (0.2, 900.0, 270.0));
        assert_eq!((r.cirrus_cover, r.cirrus_height, r.city_glow), (0.1, 7000.0, [0.5, 0.25, 0.125]));
        // the clouds are not part of the atmosphere's key
        assert_eq!(r.air(), Recipe::BASE);
        assert_ne!(Recipe { mie: 9.0, ..r }.air(), Recipe::BASE);
    }

    #[test]
    fn moon_loads_and_stays_out_of_the_air() {
        // only NeoCity and RuhrStadt (its tuned save, #444 phase 8) have a moon; a file without `Moon...` lines keeps the table's
        assert!(track_default(3).moon_size > 0.0 && track_default(7).moon_size > 0.0);
        assert!((1..=8).filter(|&t| t != 3 && t != 7).all(|t| track_default(t).moon_size == 0.0));
        let (r, w) = from_text("Mie 9\n", track_default(3));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(r.moon_size, track_default(3).moon_size);
        assert_eq!(r.moon_relief, track_default(3).moon_relief);
        let (r, w) = from_text("MoonSize 8\nMoonPhase 0.5\nMoonLimb 90\nMoonRelief 0\n", Recipe::BASE);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((r.moon_size, r.moon_phase, r.moon_limb, r.moon_relief), (8.0, 0.5, 90.0, 0.0));
        // the moon is not part of the atmosphere's key
        assert_eq!(r.air(), Recipe::BASE);
    }

    #[test]
    fn stars_load_and_stay_out_of_the_air() {
        // NeoCity and Goldbridge have stars; a file without `Star...` lines keeps the table's
        assert!(track_default(3).star_gain > 0.0 && track_default(8).star_gain > 0.0);
        assert!((1..=7).filter(|&t| t != 3).all(|t| track_default(t).star_gain == 0.0));
        let (r, w) = from_text("Mie 9\n", track_default(3));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((r.star_gain, r.star_turn), (track_default(3).star_gain, track_default(3).star_turn));
        let (r, w) = from_text("StarGain 2\nStarTwinkle 0.1\nStarTwinkleSpeed 4\nStarMoonDim 0\nStarLatitude 10\n", Recipe::BASE);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((r.star_gain, r.star_twinkle, r.star_twinkle_speed, r.star_moon_dim, r.star_latitude), (2.0, 0.1, 4.0, 0.0, 10.0));
        // the stars are not part of the atmosphere's key
        assert_eq!(r.air(), Recipe::BASE);
    }
}
