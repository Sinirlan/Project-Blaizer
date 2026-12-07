//! The graphics keys of `settings.cfg` [design choice]: the game (front.rs) and motorview read them
//! through the same parser, so a track calibrated in motorview (fog, sky, light) looks the same in
//! the game. Display keys (Monitor, Fullscreen, ScreenRatio, Resolution, VSync, FrameLimit) are
//! the game window's own and are not handled here.

use crate::render::{parse_aa_strength, CarDetail, CarShading, CloudQuality, FogStyle, GlassLevel, GrassLevel, LightShadows, PostAaKind, RemasterView, RenderAa, RenderAaKind, RenderMode, ShadowQuality, SkySource, Tonemap, View};
use crate::revmeter::RevMeterTune;
use std::path::PathBuf;
use std::str::SplitWhitespace;

/// REMASTER halo style (`RemasterView::smooth_halos`): the original sprites or the analytic shape
pub const HALO_STYLES: [&str; 2] = ["Classic", "Smooth"];
pub const SHADOW_STYLES: [&str; 2] = ["Classic", "Real"];
/// REMASTER race HUD (`RemasterView::modern_hud`): the bitmaps scaled up or the modern HUD (9.21)
pub const HUD_STYLES: [&str; 2] = ["Classic", "Modern"];
/// REMASTER MotionBlur (`RemasterView::velocity_blur`): the original's frame blend or the
/// velocity blur
pub const BLUR_STYLES: [&str; 2] = ["Classic", "Velocity"];
/// REMASTER skid marks (`RemasterView::skids_detailed`): the original's flat strips or the
/// tread-textured ones
pub const SKID_STYLES: [&str; 2] = ["Classic", "Detailed"];
/// REMASTER car models (`RemasterView::generated_cars`, 09-remaster 9.20)
pub const CAR_MODELS: [&str; 2] = ["Original", "Generated"];
/// REMASTER car water (`RemasterView::car_water`, #770 phase 5): still beads only, or with the running drops
pub const CAR_WATER: [&str; 2] = ["Simple", "Full"];
/// REMASTER rain (`RemasterView::rain_full`, #774 phase 4): the near drops only, or with the distant rain, the wet air and
/// the splashes
pub const RAIN_DETAIL: [&str; 2] = ["Simple", "Full"];

/// `Off` / `Nx` back to a level; bare numbers too (0 = off).
pub fn parse_level(v: &str) -> Option<u32> {
    if v.eq_ignore_ascii_case("off") {
        return Some(1);
    }
    v.trim_end_matches(['x', 'X']).parse::<u32>().ok().map(|n| n.max(1))
}

pub fn pick(v: &str, names: &[&str]) -> Option<usize> {
    names.iter().position(|n| n.eq_ignore_ascii_case(v))
}

/// A key written as a word, `On` / `Off` (`RayTracing`; 1 / 0 are taken too); anything else keeps `cur`.
pub fn on_off(v: &str, cur: bool) -> bool {
    pick(v, &["Off", "On"]).map(|i| i == 1).or_else(|| v.parse::<i64>().ok().map(|x| x != 0)).unwrap_or(cur)
}

/// Apply one `Key value` line if it is a graphics key of the `View`; false = not one of ours
/// (`rest` is the line after the value). Unknown values keep the current setting, ranges are clamped.
pub fn apply<'a>(view: &mut View, k: &str, v: &'a str, rest: &mut SplitWhitespace<'a>) -> bool {
    let n = v.parse::<i64>().ok();
    let u = |max: i64| n.map(|x| x.clamp(0, max) as u32);
    let on = n.map(|x| x != 0);
    let r = &mut view.remaster;
    match k.to_ascii_lowercase().as_str() {
        "shadows" => view.shadows = on.unwrap_or(view.shadows),
        "halos" => view.halos = on.unwrap_or(view.halos),
        "fog" => view.fog = on.unwrap_or(view.fog),
        // Enhanced was a car shading before it moved to the Remaster options
        "carshading" if v.eq_ignore_ascii_case("enhanced") => (view.car_shading, r.enhanced_paint) = (CarShading::Reflection, true),
        "carshading" => view.car_shading = CarShading::parse(v).unwrap_or(view.car_shading),
        "cardetail" => view.car_detail = CarDetail::parse(v).unwrap_or(view.car_detail),
        // older settings files
        "reflections" => view.car_shading = if on.unwrap_or(true) { CarShading::Reflection } else { CarShading::Gouraud },
        "viewdistance" => view.distance = n.map_or(view.distance, |x| x.clamp(30, (View::MAX_DISTANCE * 100.0) as i64) as f32 / 100.0),
        // Brightness R G B in percent, capped at 200 (0x418120); one value here
        "brightness" => view.brightness = n.map_or(view.brightness, |x| x.clamp(50, 200) as f32 / 100.0),
        "skyimage" => view.sky_image = on.unwrap_or(view.sky_image),
        "motionblur" => view.motion_blur = on.unwrap_or(view.motion_blur),
        "lensflares" => view.lens_flares = on.unwrap_or(view.lens_flares),
        "sparks" => view.sparks = on.unwrap_or(view.sparks),
        "smoke" => view.smoke = on.unwrap_or(view.smoke),
        "graphicsmode" => view.mode = RenderMode::parse(v).unwrap_or(view.mode),
        "remastercarpaint" => r.enhanced_paint = on.unwrap_or(r.enhanced_paint),
        // DynamicLights: older settings files
        "remasterdynamiclights" | "dynamiclights" => r.dynamic_lights = on.unwrap_or(r.dynamic_lights),
        // "Off" / "Nx"; a bare 0 / 1 is the first version's on/off switch (1 = on)
        // (older files: RemasterMSAA, the sample count; RenderAA replaces it)
        "remastermsaa" => {
            let d = RemasterView::default().msaa();
            let x = parse_level(v).map(|x| if v == "1" { d } else { x });
            if let Some(x) = x.filter(|x| RemasterView::MSAA_LEVELS.contains(x)) {
                r.render_aa = RenderAa::msaa(x);
            }
        }
        "remasterrenderaa" => r.render_aa.kind = RenderAaKind::parse(v).unwrap_or(r.render_aa.kind),
        "remasterrenderaastrength" => r.render_aa.strength = parse_aa_strength(v).unwrap_or(r.render_aa.strength),
        "remasterpostaa" => r.post_aa.kind = PostAaKind::parse(v).unwrap_or(r.post_aa.kind),
        "remasterpostaastrength" => r.post_aa.strength = parse_aa_strength(v).unwrap_or(r.post_aa.strength),
        "remasteranisotropy" => {
            let x = parse_level(v);
            r.anisotropy = x.and_then(|x| RemasterView::ANISOTROPY_LEVELS.into_iter().find(|&l| l as u32 == x)).unwrap_or(r.anisotropy);
        }
        "remasterpixellight" => r.pixel_light = on.unwrap_or(r.pixel_light),
        "remastersky" => r.sky = SkySource::parse(v).unwrap_or(r.sky),
        "remastercloudquality" => r.cloud_quality = CloudQuality::parse(v).unwrap_or(r.cloud_quality),
        // older files (before #439): the HDRI on or off
        "remasterskyhdri" => r.sky = on.map_or(r.sky, |on| if on { SkySource::Hdri } else { SkySource::Classic }),
        "remasterfogstyle" => r.fog_style = FogStyle::parse(v).unwrap_or(r.fog_style),
        "remasterpixelfog" => r.pixel_fog = on.unwrap_or(r.pixel_fog),
        "remastersigns" => r.retro_signs = on.unwrap_or(r.retro_signs),
        "remastercameradrops" => r.camera_drops = on.unwrap_or(r.camera_drops),
        "remastercarwater" => r.car_water = pick(v, &CAR_WATER).map_or(r.car_water, |i| i == 1),
        "remasterrain" => r.rain_full = pick(v, &RAIN_DETAIL).map_or(r.rain_full, |i| i == 1),
        "remasterworldfill" => r.world_fill = on.unwrap_or(r.world_fill),
        "remasterwater" => r.water = on.unwrap_or(r.water),
        "remasterwaterreflections" => r.water_ssr = on.unwrap_or(r.water_ssr),
        "remasterrt" => r.rt = on.unwrap_or(r.rt),
        "remasterrtreflections" => r.rt_reflections = on.unwrap_or(r.rt_reflections),
        // (#760 phase 2: the sun's alone; files without the two keys after it copy it into them, `migrate_rt`)
        "remasterrtshadows" => r.rt_sun_shadows = on.unwrap_or(r.rt_sun_shadows),
        "remasterrtlampshadows" => r.rt_lamp_shadows = on.unwrap_or(r.rt_lamp_shadows),
        "remasterrtfogbeams" => r.rt_fog_beams = on.unwrap_or(r.rt_fog_beams),
        "remasterrtao" => r.rt_ao = on.unwrap_or(r.rt_ao),
        "remasterrtglare" => r.rt_glare = on.unwrap_or(r.rt_glare),
        "remasterrtcarglare" => r.rt_car_glare = on.unwrap_or(r.rt_car_glare),
        "remasterrtemissive" => r.rt_emissive = on.unwrap_or(r.rt_emissive),
        "remasterrtsoftness" => {
            let (lo, hi) = RemasterView::RT_SOFTNESS;
            r.rt_softness = n.map_or(r.rt_softness, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remasterrtrefldistance" => {
            let (lo, hi) = RemasterView::RT_REFL_DISTANCE;
            r.rt_refl_distance = n.map_or(r.rt_refl_distance, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remasterrtaoreach" => {
            let (lo, hi) = RemasterView::RT_AO_REACH;
            r.rt_ao_reach = n.map_or(r.rt_ao_reach, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        // (#626 phase 3: off / reflective / ssr; the 0 / 1 of phases 1 and 2 are Off / Ssr)
        "remasterglass" => r.glass = GlassLevel::parse(v).or(on.map(|o| if o { GlassLevel::Ssr } else { GlassLevel::Off })).unwrap_or(r.glass),
        "remasterlocallight" => r.local_light = on.unwrap_or(r.local_light),
        "remastertexturepack" => r.texture_pack = on.unwrap_or(r.texture_pack),
        "remastergrass" => r.grass = GrassLevel::parse(v).unwrap_or(r.grass),
        "remastercarloddistance" => {
            let (lo, hi) = RemasterView::CAR_LOD_DISTANCE;
            r.car_lod_distance = n.map_or(r.car_lod_distance, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remastergrassrange" => {
            let (lo, hi) = RemasterView::GRASS_RANGE;
            r.grass_range = n.map_or(r.grass_range, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remasterfogstrength" => {
            let (lo, hi) = RemasterView::FOG_STRENGTH;
            r.fog_strength = n.map_or(r.fog_strength, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remastergodrays" => {
            let (lo, hi) = RemasterView::GOD_RAYS;
            r.god_rays = n.map_or(r.god_rays, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remastersunbeams" => {
            let (lo, hi) = RemasterView::SUN_BEAMS;
            r.sun_beams = n.map_or(r.sun_beams, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remasterclearcoat" => r.clear_coat = on.unwrap_or(r.clear_coat),
        "remastercolourgrade" => r.grade = u(100).unwrap_or(r.grade),
        "remastervignette" => r.vignette = u(100).unwrap_or(r.vignette),
        "remastergrain" => r.grain = u(100).unwrap_or(r.grain),
        "remasterhdr" => r.hdr = on.unwrap_or(r.hdr),
        "remastertonemap" => r.tonemap = Tonemap::parse(v).unwrap_or(r.tonemap),
        "remasterexposure" => {
            let (lo, hi) = RemasterView::EXPOSURE_RANGE;
            r.exposure = n.map_or(r.exposure, |x| x.clamp(lo as i64, hi as i64) as u32);
        }
        "remasterbloom" => r.bloom = u(100).unwrap_or(r.bloom),
        "remasterssao" => r.ssao = u(100).unwrap_or(r.ssao),
        "remasterflares" => r.smooth_flares = pick(v, &HALO_STYLES).map_or(r.smooth_flares, |i| i == 1),
        "remastershadows" => r.car_shadows = pick(v, &SHADOW_STYLES).map_or(r.car_shadows, |i| i == 1),
        "remasterhalos" => r.smooth_halos = pick(v, &HALO_STYLES).map_or(r.smooth_halos, |i| i == 1),
        "remastermotionblur" => r.velocity_blur = pick(v, &BLUR_STYLES).map_or(r.velocity_blur, |i| i == 1),
        "remasterskidmarks" => r.skids_detailed = pick(v, &SKID_STYLES).map_or(r.skids_detailed, |i| i == 1),
        "remasterlightshadows" => r.light_shadows = LightShadows::parse(v).unwrap_or(r.light_shadows),
        "remastershadowquality" => r.shadow_quality = ShadowQuality::parse(v).unwrap_or(r.shadow_quality),
        // the map size of older settings files (before the quality option)
        "remasterlightshadowsize" => r.shadow_quality = n.map_or(r.shadow_quality, |x| ShadowQuality::from_size(x.max(0) as u32)),
        "remastercarmodels" => r.generated_cars = pick(v, &CAR_MODELS).map_or(r.generated_cars, |i| i == 1),
        // a saved "Sharp" (9.12, superseded) loads as Modern
        "remastermenu" => r.modern_menu = pick(v, &HUD_STYLES).map_or(r.modern_menu, |i| i == 1),
        "remasterhud" => r.modern_hud = if v.eq_ignore_ascii_case("sharp") { true } else { pick(v, &HUD_STYLES).map_or(r.modern_hud, |i| i == 1) },
        // glow, inner glow, glass alpha, spec, bloom, thickness, depth, roundness (revmeter.rs)
        "remasterrevmeter" => {
            let vals: Vec<u32> = std::iter::once(v).chain(rest.by_ref()).filter_map(|x| x.parse().ok()).collect();
            if let Ok(a) = <[u32; RevMeterTune::FIELDS]>::try_from(vals.as_slice()) {
                r.rev_meter = RevMeterTune::from_array(a);
            }
        }
        _ => return false,
    }
    true
}

/// REMASTER ray tracing (#760): the game's fresh settings turn the master and all its effects on (`RemasterView::default`
/// keeps them off, so headless shots, motorview without settings and tests stay untraced).
pub fn rt_fresh(r: &mut RemasterView) {
    (r.rt, r.rt_reflections, r.rt_sun_shadows, r.rt_lamp_shadows, r.rt_fog_beams, r.rt_ao, r.rt_glare) = (true, true, true, true, true, true, true);
    (r.rt_car_glare, r.rt_emissive) = (true, true);
}

/// REMASTER ray tracing (#760): older settings files. Called after the file's lines are applied.
/// - Phase 2: a file without `RemasterRtLampShadows` / `RemasterRtFogBeams` had one shadow switch, `RemasterRtShadows`, for
///   the sun, the lamps and the fog beams: each missing key takes its value.
/// - #798 phase 2: a file without `RemasterRtGlare` takes the reflections' value (the glass glare is the sun mirrored).
/// - #800 phase 2: a file without `RemasterRtCarGlare` takes the glass glare's value (as just settled).
/// - #842 phase 5: a file without `RemasterRtEmissive` takes the lamp shadows' value (both are night lights).
/// - Phase 1: a file written before the master switch (no `RemasterRt` line) holds the effects only, nearly always at 0.
///   Any effect on: the master is on and they stay as saved. All off: the master is off and the effects come up on, so one
///   flip of the master gives everything and the picture does not change on update.
pub fn migrate_rt(r: &mut RemasterView, text: &str) {
    let has = |key: &str| text.lines().any(|l| l.split_whitespace().next().is_some_and(|k| k.eq_ignore_ascii_case(key)));
    if !has("remasterrtlampshadows") {
        r.rt_lamp_shadows = r.rt_sun_shadows;
    }
    if !has("remasterrtfogbeams") {
        r.rt_fog_beams = r.rt_sun_shadows;
    }
    if !has("remasterrtglare") {
        r.rt_glare = r.rt_reflections;
    }
    if !has("remasterrtcarglare") {
        r.rt_car_glare = r.rt_glare;
    }
    if !has("remasterrtemissive") {
        r.rt_emissive = r.rt_lamp_shadows;
    }
    if has("remasterrt") {
        return;
    }
    r.rt = r.rt_reflections || r.rt_sun_shadows || r.rt_ao;
    if !r.rt {
        (r.rt_reflections, r.rt_sun_shadows, r.rt_lamp_shadows, r.rt_fog_beams, r.rt_ao, r.rt_glare, r.rt_car_glare, r.rt_emissive) = (true, true, true, true, true, true, true, true);
    }
}

/// The game's sound settings the viewer's own sound follows (#495): the three volumes in percent (the game's defaults
/// until `settings.cfg` says otherwise), the Remaster engine sound and the song-to-track table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundPrefs {
    pub vol_sfx: u32,
    pub vol_music: u32,
    pub vol_ambient: u32,
    pub engine_sound: crate::race_audio::EngineSound,
    /// `RemasterAcoustics`: the reverb of the space round the camera (#752; Remaster only)
    pub acoustics: bool,
    /// `TrackCDTrack N M`: the CD track the player gave race track N
    pub track_cd: std::collections::HashMap<u32, u32>,
}

impl Default for SoundPrefs {
    fn default() -> Self {
        SoundPrefs { vol_sfx: 80, vol_music: 70, vol_ambient: 80, engine_sound: Default::default(), acoustics: true, track_cd: Default::default() }
    }
}

impl SoundPrefs {
    /// One `settings.cfg` line (`k v rest`); false when it is not a sound key.
    fn apply<'a>(&mut self, k: &str, v: &'a str, rest: &mut SplitWhitespace<'a>) -> bool {
        let pct = |v: &str| v.parse::<i64>().ok().map(|x| x.clamp(0, 100) as u32);
        match k.to_ascii_lowercase().as_str() {
            "sfxvolume" => self.vol_sfx = pct(v).unwrap_or(self.vol_sfx),
            "musicvolume" => self.vol_music = pct(v).unwrap_or(self.vol_music),
            "ambientvolume" => self.vol_ambient = pct(v).unwrap_or(self.vol_ambient),
            "enginesound" => self.engine_sound = crate::race_audio::EngineSound::parse(v).unwrap_or(self.engine_sound),
            "remasteracoustics" => self.acoustics = v.parse::<i64>().map_or(self.acoustics, |x| x != 0),
            "trackcdtrack" => {
                if let (Ok(t), Some(c)) = (v.parse::<i64>(), rest.next().and_then(|x| x.parse::<i64>().ok())) {
                    self.track_cd.insert(t.clamp(1, 99) as u32, c.clamp(2, 99) as u32);
                }
            }
            _ => return false,
        }
        true
    }
}

/// What motorview takes from `settings.cfg` besides the `View`.
pub struct Loaded {
    pub path: PathBuf,
    /// `SkidMarks` (a pass of the race, not part of the `View`)
    pub skid_marks: bool,
    /// `SoundDevice` (the output the game plays on; None = the system default), for the Cine editor's live sound (#349)
    pub sound_device: Option<String>,
    /// the volumes, engine sound and song table the viewer's Sound / Music switches follow (#495)
    pub sound: SoundPrefs,
    /// `RayTracing On|Off` (#625): may the GPU device be asked for REMASTER ray tracing (`crate::device`)
    pub ray_tracing: bool,
}

/// The game's `settings.cfg` over `view`; `None` when there is none (the view is untouched).
pub fn load(view: &mut View) -> Option<Loaded> {
    let path = crate::ghost::config_dir()?.join("settings.cfg");
    let text = std::fs::read_to_string(&path).ok()?;
    Some(parse(view, path, &text))
}

fn parse(view: &mut View, path: PathBuf, text: &str) -> Loaded {
    let mut skid_marks = true;
    let mut sound_device = None;
    let mut sound = SoundPrefs::default();
    let mut ray_tracing = true;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
        if k.eq_ignore_ascii_case("skidmarks") {
            skid_marks = v != "0";
        } else if k.eq_ignore_ascii_case("sounddevice") {
            sound_device = Some(v.to_string()).filter(|d| d != "default");
        } else if k.eq_ignore_ascii_case("raytracing") {
            ray_tracing = on_off(v, ray_tracing);
        } else if !sound.apply(k, v, &mut it) {
            apply(view, k, v, &mut it);
        }
    }
    migrate_rt(&mut view.remaster, text);
    Loaded { path, skid_marks, sound_device, sound, ray_tracing }
}

/// The viewer's own switches (#495), `motorview.cfg` beside `settings.cfg`: the speaker button's Sound and Music, and
/// the engine sound picked there. Sound and Music are off until the user turns them on; `engine` None follows the game's
/// `EngineSound` setting. The game's `settings.cfg` is never written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    pub sound: bool,
    pub music: bool,
    pub engine: Option<crate::race_audio::EngineSound>,
}

impl Switches {
    fn path() -> Option<PathBuf> {
        Some(crate::ghost::config_dir()?.join("motorview.cfg"))
    }

    fn parse(text: &str) -> Switches {
        let mut s = Switches::default();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
            if k.eq_ignore_ascii_case("sound") {
                s.sound = v != "0";
            } else if k.eq_ignore_ascii_case("music") {
                s.music = v != "0";
            } else if k.eq_ignore_ascii_case("engine") {
                s.engine = crate::race_audio::EngineSound::parse(v);
            }
        }
        s
    }

    fn text(self) -> String {
        let engine = self.engine.map_or(String::new(), |e| format!("Engine {}\n", e.key()));
        format!("Sound {}\nMusic {}\n{engine}", u8::from(self.sound), u8::from(self.music))
    }

    /// The saved switches (both off without a file).
    pub fn load() -> Switches {
        Self::path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    /// Keep the switches; a failed write only costs the memory, so it is ignored.
    pub fn save(self) {
        if let Some(p) = Self::path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
            let _ = std::fs::write(p, self.text());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        View { brightness: 1.0, fog: true, show_line: false, shadows: true, halos: true, car_shading: CarShading::Reflection, car_detail: CarDetail::High, distance: 1.0, fov_x: crate::render::FOV_X.get(), sky_image: true, motion_blur: false, lens_flares: true, smoke: true, sparks: true, mode: RenderMode::Classic, remaster: RemasterView::default(), debug: Default::default() }
    }

    #[test]
    fn graphics_keys_only() {
        let mut v = view();
        let text = "GraphicsMode Remaster\nRemasterFogStyle Volumetric\nViewDistance 250\nRemasterExposure 120\nRemasterRevMeter 100 90 80 70 60 50 41 210\nResolution 2560x1440\nFullscreen 1\nLaps 9\n";
        let mut taken = Vec::new();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (k, val) = (it.next().unwrap(), it.next().unwrap());
            if apply(&mut v, k, val, &mut it) {
                taken.push(k);
            }
        }
        assert_eq!(taken, ["GraphicsMode", "RemasterFogStyle", "ViewDistance", "RemasterExposure", "RemasterRevMeter"]);
        assert_eq!((v.mode, v.remaster.fog_style, v.distance, v.remaster.exposure), (RenderMode::Remaster, FogStyle::Volumetric, 2.5, 120));
        assert_eq!(v.remaster.rev_meter.to_array(), [100, 90, 80, 70, 60, 50, 41, 210]);
    }

    #[test]
    fn car_water_is_simple_or_full() {
        let water = |line: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), line);
            v.remaster.car_water
        };
        assert!(water(""), "Full is the default");
        assert!(!water("RemasterCarWater Simple\n"));
        assert!(water("RemasterCarWater full\n"));
        assert!(!water("RemasterCarWater Full\nRemasterCarWater simple\n"));
        assert!(water("RemasterCarWater maybe\n"), "an unknown word keeps the value");
    }

    #[test]
    fn rain_is_simple_or_full() {
        let rain = |line: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), line);
            v.remaster.rain_full
        };
        assert!(rain(""), "Full is the default");
        assert!(!rain("RemasterRain Simple\n"));
        assert!(rain("RemasterRain full\n"));
        assert!(rain("RemasterRain maybe\n"), "an unknown word keeps the value");
    }

    /// #836: the god rays' percent, 100 for a file without the key, clamped to 0-200
    #[test]
    fn god_rays_percent() {
        let rays = |line: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), line);
            v.remaster.god_rays
        };
        assert_eq!(rays(""), 100, "an old file gets 100 %");
        assert_eq!(rays("RemasterGodRays 0\n"), 0);
        assert_eq!(rays("RemasterGodRays 150\n"), 150);
        assert_eq!(rays("RemasterGodRays 900\n"), 200);
        assert_eq!(rays("RemasterGodRays lots\n"), 100, "a non-number keeps the value");
    }

    /// #839: the sun beams' percent, 100 for a file without the key, clamped to 0-200
    #[test]
    fn sun_beams_percent() {
        let beams = |line: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), line);
            v.remaster.sun_beams
        };
        assert_eq!(beams(""), 100, "an old file gets 100 %");
        assert_eq!(beams("RemasterSunBeams 0\n"), 0);
        assert_eq!(beams("RemasterSunBeams 150\n"), 150);
        assert_eq!(beams("RemasterSunBeams 900\n"), 200);
        assert_eq!(beams("RemasterSunBeams lots\n"), 100, "a non-number keeps the value");
    }

    #[test]
    fn sky_source_and_the_old_hdri_key() {
        let sky = |text: &str| {
            let mut v = view();
            for line in text.lines() {
                let mut it = line.split_whitespace();
                let (k, val) = (it.next().unwrap(), it.next().unwrap());
                assert!(apply(&mut v, k, val, &mut it), "{line}");
            }
            v.remaster.sky
        };
        assert_eq!(view().remaster.sky, SkySource::Dynamic);
        assert_eq!(sky("RemasterSky Dynamic"), SkySource::Dynamic);
        assert_eq!(sky("RemasterSky classic"), SkySource::Classic);
        // older files (before #439)
        assert_eq!(sky("RemasterSkyHDRI 0"), SkySource::Classic);
        assert_eq!(sky("RemasterSkyHDRI 1"), SkySource::Hdri);
        assert_eq!(sky("RemasterSky Bogus"), SkySource::Dynamic);
    }

    #[test]
    fn glass_levels_and_the_old_switch() {
        let glass = |line: &str| {
            let mut v = view();
            let mut it = line.split_whitespace();
            let (k, val) = (it.next().unwrap(), it.next().unwrap());
            assert!(apply(&mut v, k, val, &mut it), "{line}");
            v.remaster.glass
        };
        assert_eq!(view().remaster.glass, GlassLevel::Ssr);
        assert_eq!(glass("RemasterGlass off"), GlassLevel::Off);
        assert_eq!(glass("RemasterGlass reflective"), GlassLevel::Reflective);
        assert_eq!(glass("RemasterGlass SSR"), GlassLevel::Ssr);
        // phases 1 and 2 (#626) wrote a switch
        assert_eq!(glass("RemasterGlass 0"), GlassLevel::Off);
        assert_eq!(glass("RemasterGlass 1"), GlassLevel::Ssr);
        assert_eq!(glass("RemasterGlass bogus"), GlassLevel::Ssr);
        for l in GlassLevel::ALL {
            assert_eq!(GlassLevel::parse(l.key()), Some(l));
        }
    }

    #[test]
    fn sound_keys_follow_the_game() {
        let mut v = view();
        let l = parse(&mut v, PathBuf::new(), "SfxVolume 55\nMusicVolume 120\nAmbientVolume 10\nEngineSound Enhanced\nTrackCDTrack 2 7\nViewDistance 250\nSoundDevice default\n");
        assert_eq!((l.sound.vol_sfx, l.sound.vol_music, l.sound.vol_ambient), (55, 100, 10));
        assert_eq!(l.sound.engine_sound, crate::race_audio::EngineSound::Enhanced);
        assert_eq!(l.sound.track_cd.get(&2), Some(&7));
        assert!(l.sound.acoustics, "on without the key");
        assert!(!parse(&mut view(), PathBuf::new(), "RemasterAcoustics 0\n").sound.acoustics);
        assert_eq!(v.distance, 2.5);
        assert_eq!(parse(&mut view(), PathBuf::new(), "").sound, SoundPrefs::default());
    }

    #[test]
    fn rt_master_and_the_old_files() {
        // (master, reflections, sun, lamps, fog beams, ao)
        let rt = |text: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), text);
            let r = v.remaster;
            (r.rt, r.rt_reflections, r.rt_sun_shadows, r.rt_lamp_shadows, r.rt_fog_beams, r.rt_ao)
        };
        // before the master: all three at 0 (nearly every file) = master off, all five effects on
        assert_eq!(rt("RemasterRtReflections 0\nRemasterRtShadows 0\nRemasterRtAo 0\n"), (false, true, true, true, true, true));
        // no RT lines at all
        assert_eq!(rt("ViewDistance 100\n"), (false, true, true, true, true, true));
        // one on: the master on, the effects as saved; the one shadow switch drove the lamps and the fog beams too
        assert_eq!(rt("RemasterRtReflections 0\nRemasterRtShadows 1\nRemasterRtAo 0\n"), (true, false, true, true, true, false));
        assert_eq!(rt("RemasterRtReflections 1\nRemasterRtShadows 0\nRemasterRtAo 0\n"), (true, true, false, false, false, false));
        // a phase 1 file (the master, no split): the lamps and the fog beams follow its shadow switch
        assert_eq!(rt("RemasterRt 0\nRemasterRtReflections 1\nRemasterRtShadows 0\nRemasterRtAo 1\n"), (false, true, false, false, false, true));
        assert_eq!(rt("RemasterRt 1\nRemasterRtReflections 0\nRemasterRtShadows 1\nRemasterRtAo 0\n"), (true, false, true, true, true, false));
        // a phase 2 file keeps each switch as saved
        assert_eq!(rt("RemasterRt 1\nRemasterRtReflections 0\nRemasterRtShadows 1\nRemasterRtLampShadows 0\nRemasterRtFogBeams 1\nRemasterRtAo 0\n"), (true, false, true, false, true, false));
        // #798 phase 2: the glass glare as saved, else as the reflections
        let glare = |text: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), text);
            v.remaster.rt_glare
        };
        assert!(glare("RemasterRt 1\nRemasterRtReflections 1\n") && !glare("RemasterRt 1\nRemasterRtReflections 0\n"));
        assert!(!glare("RemasterRt 1\nRemasterRtReflections 1\nRemasterRtGlare 0\n") && glare("RemasterRt 1\nRemasterRtReflections 0\nRemasterRtGlare 1\n"));
        // #800 phase 2: the car window glare as saved, else as the glass glare
        let car = |text: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), text);
            v.remaster.rt_car_glare
        };
        assert!(car("RemasterRt 1\nRemasterRtGlare 1\n") && !car("RemasterRt 1\nRemasterRtReflections 1\nRemasterRtGlare 0\n"));
        assert!(!car("RemasterRt 1\nRemasterRtGlare 1\nRemasterRtCarGlare 0\n") && car("RemasterRt 1\nRemasterRtGlare 0\nRemasterRtCarGlare 1\n"));
        // #842 phase 5: the sign and window light as saved, else as the lamp shadows
        let emissive = |text: &str| {
            let mut v = view();
            parse(&mut v, PathBuf::new(), text);
            v.remaster.rt_emissive
        };
        assert!(emissive("RemasterRt 1\nRemasterRtShadows 1\n") && !emissive("RemasterRt 1\nRemasterRtShadows 0\n"));
        assert!(!emissive("RemasterRt 1\nRemasterRtShadows 1\nRemasterRtEmissive 0\n") && emissive("RemasterRt 1\nRemasterRtShadows 0\nRemasterRtEmissive 1\n"));
        // the values, clamped to their ranges
        let mut v = view();
        parse(&mut v, PathBuf::new(), "RemasterRtSoftness 250\nRemasterRtReflDistance 650\nRemasterRtAoReach 20\n");
        assert_eq!((v.remaster.rt_softness, v.remaster.rt_refl_distance, v.remaster.rt_ao_reach), (200, 650, 50));
        // the accessors: master and effect
        let mut r = RemasterView::default();
        assert_eq!((r.rt_softness, r.rt_refl_distance, r.rt_ao_reach), (100, 400, 150), "the values the shaders had before the sliders");
        assert!(!r.traced_sun_shadows() && !r.traced_lamp_shadows() && !r.traced_fog_beams() && !r.traced_reflections() && !r.traced_ao());
        rt_fresh(&mut r);
        assert!(r.traced_sun_shadows() && r.traced_lamp_shadows() && r.traced_fog_beams() && r.traced_reflections() && r.traced_ao() && r.traced_glare());
        r.rt = false;
        assert!(!r.traced_sun_shadows() && !r.traced_lamp_shadows() && !r.traced_fog_beams() && !r.traced_reflections() && !r.traced_ao());
        assert!(r.rt_sun_shadows && r.rt_lamp_shadows && r.rt_fog_beams && r.rt_reflections && r.rt_ao, "the master leaves the effects as they are");
    }

    #[test]
    fn switches_round_trip() {
        assert_eq!(Switches::parse(""), Switches::default());
        let s = Switches { sound: true, music: false, engine: None };
        assert_eq!(Switches::parse(&s.text()), s);
        let e = Switches { sound: false, music: true, engine: Some(crate::race_audio::EngineSound::Enhanced) };
        assert_eq!(Switches::parse(&e.text()), e);
    }
}
