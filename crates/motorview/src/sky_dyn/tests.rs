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
        sun_tint: [1.2, 1.0, 0.75],
        sun_hue: 0.6,
        cloud_cover: 0.7,
        cloud_base: 1200.0,
        cloud_thickness: 1800.0,
        cloud_density: 1.5,
        wind_heading: 135.0,
        wind_speed: 7.5,
        cirrus_cover: 0.6,
        cirrus_height: 9500.0,
        god_rays: 2.5,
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

/// #836 phase 4: the tracks' own god rays: none on the night and on the decks without gaps (RedRock, Goldbridge), some on the
/// rest; NolbyHills (a high sun out of the picture) fainter than Atlantika, RuhrStadt's dense deck the strongest
#[test]
fn god_rays_per_track() {
    let g = |t: u32| track_default(t).god_rays;
    for t in [1, 3, 8] {
        assert_eq!(g(t), 0.0, "track {t}");
    }
    for t in [2, 4, 5, 6, 7] {
        assert!(g(t) > 0.0, "track {t}");
    }
    assert!(g(2) < g(4), "NolbyHills fainter than Atlantika");
    assert!(g(7) > g(4), "RuhrStadt's dense deck needs more gain");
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
    let (r, w) = from_text("CloudCover 0.2\nCloudBase 900\nWindHeading 270\nCirrusCover 0.1\nCirrusHeight 7000\nCityGlow 0.5 0.25 0.125\nGodRays 0.4\n", Recipe::BASE);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((r.cloud_cover, r.cloud_base, r.wind_heading), (0.2, 900.0, 270.0));
    assert_eq!((r.cirrus_cover, r.cirrus_height, r.city_glow), (0.1, 7000.0, [0.5, 0.25, 0.125]));
    // #836: the god rays are the clouds' too
    assert_eq!(r.god_rays, 0.4);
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

/// #856: `SunTint` is a colour key kept by a file that lacks it; only Olympos' table row is warm (red over blue), and the
/// atmosphere key (`air`) ignores it, so a change rebuilds nothing
#[test]
fn sun_tint_key() {
    let (r, w) = from_text("SunTint 1.2 1 0.8\n", track_default(2));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(r.sun_tint, [1.2, 1.0, 0.8]);
    assert_eq!(from_text("Mie 5\n", track_default(6)).0.sun_tint, track_default(6).sun_tint);
    assert_eq!(from_text("SunTint 1 1\n", Recipe::BASE).1.len(), 1);
    for t in [1, 2, 3, 4, 5, 7, 8] {
        assert_eq!(track_default(t).sun_tint, [1.0; 3], "track {t}");
    }
    let o = track_default(6).sun_tint;
    assert!(o[0] > o[1] && o[1] > o[2]);
    assert_eq!(track_default(6).air(), Recipe { sun_tint: [1.0; 3], ..track_default(6) }.air());
}

/// #856: `SunHue` is a number key kept by a file that lacks it; only Olympos' table row uses it, and the atmosphere key (`air`)
/// ignores it
#[test]
fn sun_hue_key() {
    let (r, w) = from_text("SunHue 0.4\n", track_default(2));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(r.sun_hue, 0.4);
    assert_eq!(from_text("Mie 5\n", track_default(6)).0.sun_hue, track_default(6).sun_hue);
    for t in [1, 2, 3, 4, 5, 7, 8] {
        assert_eq!(track_default(t).sun_hue, 0.0, "track {t}");
    }
    assert!(track_default(6).sun_hue > 0.0);
    assert_eq!(track_default(6).air(), Recipe { sun_hue: 0.0, ..track_default(6) }.air());
}
